//! What happens with mail that comes in, before anybody sees it: the rules, conversations that are muted, automatic replies,
//! and what comes back after it was snoozed.
//!
//! A rule is checked by the hub, so it does exactly the same each time, and costs nothing. Only what somebody has said in
//! plain words is up to a model ([`crate::sort`]), and that can say no more than whether a mail fits.

use std::collections::{BTreeSet, HashMap};

use hub_changes::who_deletes;
use hub_postgres::trash::{self, By as Deletes, Unwanted};
use hub_protocol::{
    changes::CHANGES,
    mail::{Author, Change, Did, Fits, FolderRole, MAIL, NewRule, Party, Rule, RuleDetails, TriedRule},
};
use hub_search::Folded;
use jiff::Timestamp;
use jiff_sqlx::Timestamp as SqlTimestamp;
use mail_builder::MessageBuilder;
use serde_json::Value;
use sqlx::{FromRow, types::Json};
use uuid::Uuid;

use crate::{
    Mail, MailError, Reader, Result,
    awaiting::come_due,
    content::bare_subject,
    deleted::RULE,
    history::{By, note},
    invalid, is_address,
    store::{MAIL as MAIL_COLUMNS, MailRow, MailboxRow, Store, change_all},
    write::new_id,
};

/// How much of the inbox a new rule also counts for, in mails.
const OLD: i64 = 5000;
/// How many conversations a new rule in plain words has the model look at.
const OLD_TO_JUDGE: usize = 200;
/// How many show what a rule would do.
const EXAMPLES: usize = 5;
/// Nobody hears twice in so many days that somebody is away.
const DAYS_BETWEEN: i32 = 4;

#[derive(FromRow)]
pub struct RuleRow {
    id: Uuid,
    mailbox: Option<Uuid>,
    fits: Json<Fits>,
    changes: Json<Vec<Change>>,
    is_on: bool,
    task: Option<Uuid>,
    by_ai: bool,
    times: i32,
    last_at: Option<SqlTimestamp>,
}

impl RuleRow {
    fn show(self) -> Rule {
        Rule {
            id: self.id,
            details: RuleDetails {
                mailbox: self.mailbox,
                fits: self.fits.0,
                changes: self.changes.0,
                is_on: self.is_on,
            },
            by_ai: self.by_ai,
            task: self.task,
            is_paused: false,
            times: self.times as u32,
            last_at: self.last_at.map(|at| at.to_jiff()),
        }
    }
}

/// Whether somebody is one of those in a list.
fn is_one_of(party: &Party, wanted: &[String]) -> bool {
    let address = party.address.to_lowercase();
    wanted.iter().any(|wanted| {
        let wanted = wanted.trim().to_lowercase();
        match wanted.split_once('@') {
            Some(("", domain)) => {
                let theirs = address.rsplit('@').next().unwrap_or_default();
                theirs == domain || theirs.strip_suffix(domain).is_some_and(|rest| rest.ends_with('.'))
            }
            Some(_) => address == wanted,
            None => {
                let wanted = Folded::new(&wanted).text;
                !wanted.is_empty() && (address.contains(&wanted) || Folded::new(&party.name).text.contains(&wanted))
            }
        }
    })
}

fn says(text: &str, wanted: &[String]) -> bool {
    let text = Folded::new(text).text;
    wanted.iter().map(|wanted| Folded::new(wanted.trim()).text).any(|wanted| {
        !wanted.is_empty()
            && text.match_indices(&wanted).any(|(at, _)| {
                // The beginning of a word is enough, and the middle of one means something else.
                !text[..at].ends_with(char::is_alphanumeric)
            })
    })
}

/// Whether a mail is one of those that a rule is for, apart from what only the AI can judge.
fn fits(fits: &Fits, mail: &MailRow, is_known: bool) -> bool {
    let mut receivers = mail.receivers.iter().chain(mail.copied.iter());
    (fits.from.is_empty() || is_one_of(&mail.sender, &fits.from))
        && (fits.to.is_empty() || receivers.any(|party| is_one_of(party, &fits.to)))
        && (fits.subject.is_empty() || says(&mail.subject, &fits.subject))
        && (fits.words.is_empty() || says(&mail.subject, &fits.words) || says(&mail.body, &fits.words))
        && fits.has_files.is_none_or(|has| has != mail.files.is_empty())
        && fits.from_stranger.is_none_or(|is| is != is_known)
}

impl Store {
    pub async fn rules(&self) -> Result<Vec<Rule>> {
        let rows: Vec<RuleRow> = sqlx::query_as(
            "select id, mailbox, fits, changes, is_on, task, by_ai, times, last_at from rules
             where lost_at is null and ($1::uuid[] is null or mailbox is null or mailbox = any($1)) order by made_at",
        )
        .bind(&self.only)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.into_iter().map(RuleRow::show).collect())
    }

    async fn rule(&self, id: Uuid) -> Result<Rule> {
        self.rules().await?.into_iter().find(|rule| rule.id == id).ok_or(MailError::NotFound)
    }

    async fn add_rule(&self, details: &RuleDetails, by_ai: bool, task: Option<Uuid>) -> Result<Uuid> {
        Ok(sqlx::query_scalar(
            "insert into rules (mailbox, fits, changes, is_on, by_ai, task) values ($1, $2, $3, $4, $5, $6) returning id",
        )
        .bind(details.mailbox)
        .bind(Json(&details.fits))
        .bind(Json(&details.changes))
        .bind(details.is_on)
        .bind(by_ai)
        .bind(task)
        .fetch_one(&self.pool)
        .await?)
    }

    async fn change_rule(&self, id: Uuid, details: &RuleDetails, by_ai: bool) -> Result<()> {
        sqlx::query(
            "update rules set mailbox = $2, fits = $3, changes = $4, is_on = $5, by_ai = by_ai and $6,
                 task = case when $6 then task end
             where id = $1",
        )
        .bind(id)
        .bind(details.mailbox)
        .bind(Json(&details.fits))
        .bind(Json(&details.changes))
        .bind(details.is_on)
        .bind(by_ai)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Into the trash if somebody deletes it, and otherwise for good.
    async fn remove_rule(&self, rule: &Rule, by: Option<Deletes>) -> Result<()> {
        let Some(by) = by else {
            sqlx::query("delete from rules where id = $1").bind(rule.id).execute(&self.pool).await?;
            return Ok(());
        };
        let name = format!("Email {}", rule.details.fits.in_words());
        let unwanted = Unwanted { table: Some("rules"), id: rule.id, kind: RULE, name: &name, about: &Value::Null };
        let mut tx = self.pool.begin().await?;
        if !trash::throw_away(&mut tx, by, unwanted).await? {
            return Err(MailError::NotFound);
        }
        Ok(tx.commit().await?)
    }

    async fn let_go_of_task(&self, task: Uuid) -> Result<()> {
        sqlx::query("update rules set task = null where task = $1").bind(task).execute(&self.pool).await?;
        Ok(())
    }

    /// The tasks that rules belong to, and whether they were gone the last time.
    async fn tasks_of_rules(&self) -> Result<Vec<(Uuid, bool)>> {
        let query = "select task, bool_or(lost_at is not null) from rules where task is not null group by task";
        Ok(sqlx::query_as(query).fetch_all(&self.pool).await?)
    }

    /// The rules of a task go and come back with it.
    async fn have_lost(&self, task: Uuid, is_lost: bool) -> Result<()> {
        let query = "update rules set lost_at = case when $2 then coalesce(lost_at, now()) end where task = $1";
        sqlx::query(query).bind(task).bind(is_lost).execute(&self.pool).await?;
        Ok(())
    }

    /// Nobody can restore their tasks any more, nor what is in the trash for as long.
    async fn forget_deleted(&self) -> Result<()> {
        let query = "delete from rules where lost_at < now() - make_interval(days => $1)";
        sqlx::query(query).bind(trash::KEPT).execute(&self.pool).await?;
        trash::forget(&self.pool).await?;
        Ok(())
    }

    /// Mails that came in and did not go through the rules yet, the oldest first.
    async fn fresh(&self) -> Result<Vec<MailRow>> {
        let query = format!("select {MAIL_COLUMNS} from mails m where m.is_fresh order by m.at limit 50");
        Ok(sqlx::query_as(sqlx::AssertSqlSafe(query)).fetch_all(&self.pool).await?)
    }

    async fn is_through(&self, mails: &[Uuid]) -> Result<()> {
        sqlx::query("update mails set is_fresh = false where id = any($1)").bind(mails).execute(&self.pool).await?;
        Ok(())
    }

    /// The newest mail of others in each conversation of the inbox, or of everywhere but spam and the trash.
    async fn newest(&self, only_inbox: bool) -> Result<Vec<MailRow>> {
        let query = format!(
            "select {MAIL_COLUMNS} from threads t
             join lateral (select * from mails where thread = t.id and not is_mine order by at desc limit 1) m on true
             where not t.is_gone and (not $1 or t.roles @> '{{inbox}}') and ($2::uuid[] is null or t.mailbox = any($2))
             order by t.at desc limit $3"
        );
        Ok(sqlx::query_as(sqlx::AssertSqlSafe(query))
            .bind(only_inbox)
            .bind(&self.only)
            .bind(OLD)
            .fetch_all(&self.pool)
            .await?)
    }

    /// Whether the person has ever written to somebody from this mailbox.
    async fn knows(&self, mailbox: Uuid, address: &str) -> Result<bool> {
        Ok(sqlx::query_scalar(
            "select exists (select from acquaintances where mailbox = $1 and address = $2 and written > 0)",
        )
        .bind(mailbox)
        .bind(address)
        .fetch_one(&self.pool)
        .await?)
    }

    async fn is_muted(&self, thread: Uuid) -> Result<bool> {
        let muted: Option<bool> = sqlx::query_scalar("select muted from threads where id = $1")
            .bind(thread)
            .fetch_optional(&self.pool)
            .await?;
        Ok(muted.unwrap_or(false))
    }

    /// Does what a rule says to conversations, and writes down that it did. `by` says which model decided that it fits, if one
    /// did.
    pub(crate) async fn apply(&self, rule: &Rule, threads: &[Uuid], by: &By) -> Result<()> {
        if threads.is_empty() {
            return Ok(());
        }
        let mut tx = self.pool.begin().await?;
        change_all(&mut tx, threads, &rule.details.changes, by).await?;
        sqlx::query("update rules set times = times + $2, last_at = now() where id = $1")
            .bind(rule.id)
            .bind(threads.len() as i32)
            .execute(&mut *tx)
            .await?;
        sqlx::query("update threads set rule = $2 where id = any($1)")
            .bind(threads)
            .bind(rule.id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    async fn have_judged(&self, rule: Uuid, threads: &[Uuid]) -> Result<()> {
        sqlx::query("insert into to_judge (thread, rule) select unnest($1::uuid[]), $2 on conflict do nothing")
            .bind(threads)
            .bind(rule)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Conversations that a model has to look at because of a rule, with those rules.
    pub(crate) async fn to_judge(&self, most: i64) -> Result<HashMap<Uuid, Vec<Uuid>>> {
        let rows: Vec<(Uuid, Vec<Uuid>)> = sqlx::query_as(
            "select j.thread, array_agg(j.rule) from to_judge j join threads t on t.id = j.thread
             group by j.thread, t.at order by t.at desc limit $1",
        )
        .bind(most)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.into_iter().collect())
    }

    pub(crate) async fn is_judged(&self, threads: &[Uuid]) -> Result<()> {
        sqlx::query("delete from to_judge where thread = any($1)").bind(threads).execute(&self.pool).await?;
        Ok(())
    }

    /// Whether somebody should hear that the person is away, which counts as told from now on.
    async fn tell_away(&self, mailbox: Uuid, address: &str) -> Result<bool> {
        let told = sqlx::query(
            "insert into told_away (mailbox, address) values ($1, $2) on conflict (mailbox, address)
             do update set at = now() where told_away.at < now() - make_interval(days => $3)",
        )
        .bind(mailbox)
        .bind(address)
        .bind(DAYS_BETWEEN)
        .execute(&self.pool)
        .await?;
        Ok(told.rows_affected() > 0)
    }

    /// Brings back what was snoozed until now, and what nobody has answered in time. Answers whether there was anything, and when the next one comes.
    pub(crate) async fn bring_back(&self) -> Result<(bool, Option<Timestamp>)> {
        let mut tx = self.pool.begin().await?;
        let back: Vec<Uuid> = sqlx::query_scalar(
            "update threads set snoozed_until = null, back_at = now() where snoozed_until <= now() returning id",
        )
        .fetch_all(&mut *tx)
        .await?;
        note(&mut tx, &back, &By::new(Author::Hub).did(vec![Did::CameBack])).await?;
        // After that, because what comes back may still wait for an answer.
        let (has_overdue, reminder) = come_due(&mut tx).await?;
        let snoozed: Option<SqlTimestamp> =
            sqlx::query_scalar("select min(snoozed_until) from threads").fetch_one(&mut *tx).await?;
        tx.commit().await?;
        let next = snoozed.map(|next| next.to_jiff()).into_iter().chain(reminder).min();
        Ok((!back.is_empty() || has_overdue, next))
    }
}

impl Mail {
    pub async fn rules(&self, reader: Reader) -> Result<Vec<Rule>> {
        let store = self.open(reader).await?;
        self.rules_in(reader.user, &store).await
    }

    /// Fails if a rule makes no sense, or if the assistant may not have it.
    pub(crate) async fn check(&self, reader: Reader, store: &Store, details: &RuleDetails) -> Result<()> {
        if details.fits.is_empty() {
            return invalid("Add at least one condition");
        }
        if details.changes.is_empty() {
            return invalid("Add at least one action");
        }
        if details.changes.iter().any(|change| matches!(change, Change::Snooze(_))) {
            return invalid("A rule can't snooze emails");
        }
        if details.changes.iter().any(|change| matches!(change, Change::Remind(_))) {
            return invalid("A rule can't set reminders");
        }
        if details.changes.iter().any(|change| matches!(change, Change::Done(_) | Change::NoToDo(_))) {
            return invalid("A rule can't mark emails as done");
        }
        if details.changes.iter().any(|change| matches!(change, Change::Vouch(_))) {
            return invalid("A rule can't say that emails are safe");
        }
        let labels = store.labels().await?;
        for change in &details.changes {
            if let Change::Label { label, .. } = change
                && !labels.iter().any(|known| known.id == *label)
            {
                return Err(MailError::NotFound);
            }
        }
        let mut mailboxes = store.mailboxes().await?;
        if let Some(only) = details.mailbox {
            mailboxes.retain(|mailbox| mailbox.id == only);
            if mailboxes.is_empty() {
                return Err(MailError::NotFound);
            }
        }
        if reader.is_assistant || !details.fits.about.trim().is_empty() {
            // One is enough. In the others it does nothing.
            mailboxes.iter().max_by_key(|mailbox| mailbox.assistant).ok_or(MailError::NotFound)?.allow()?;
        }
        Ok(())
    }

    /// The rules, each as its task is by now.
    pub(crate) async fn rules_in(&self, user: Uuid, store: &Store) -> Result<Vec<Rule>> {
        let mut paused = BTreeSet::new();
        for (id, was_lost) in store.tasks_of_rules().await? {
            let task = match (self.0.setup.tasks)(user, id).await {
                Ok(task) => task,
                // Whether somebody still wants them is not known right now.
                Err(error) => {
                    tracing::warn!("The rules of a task have to wait: {error:#}");
                    paused.insert(id);
                    continue;
                }
            };
            if task.is_none() != was_lost {
                store.have_lost(id, task.is_none()).await?;
            }
            match task {
                // There was nothing left to do but what the rules do. If nobody has written down that they want this, there
                // is nothing that the rules could go away with, so they stand on their own from now on.
                Some(task) if task.is_over() && task.instruction.is_none() => store.let_go_of_task(id).await?,
                Some(task) if !task.enabled && task.is_ready && !task.is_over() => {
                    paused.insert(id);
                }
                Some(_) | None => {}
            }
        }
        store.forget_deleted().await?;
        let mut rules = store.rules().await?;
        for rule in &mut rules {
            rule.is_paused = rule.task.is_some_and(|task| paused.contains(&task));
        }
        Ok(rules)
    }

    pub async fn add_rule(&self, reader: Reader, new: &NewRule) -> Result<Rule> {
        let store = self.open(reader).await?;
        self.check(reader, &store, &new.details).await?;
        let task = new.task.filter(|_| reader.is_assistant);
        let id = store.add_rule(&new.details, reader.is_assistant, task).await?;
        let rule = store.rule(id).await?;
        if new.also_old {
            let fitting = self.fitting(&store, &rule.details, rule.by_ai, true).await?;
            let threads: Vec<Uuid> = fitting.iter().map(|mail| mail.thread).collect();
            if rule.details.fits.about.trim().is_empty() {
                store.apply(&rule, &threads, &By::rule(&rule)).await?;
            } else {
                store.have_judged(id, &threads[..threads.len().min(OLD_TO_JUDGE)]).await?;
                self.sort_soon(reader.user);
            }
            self.wake(&store.mailboxes_of(&threads).await?);
        }
        self.tell(reader.user, MAIL);
        store.rule(id).await
    }

    pub async fn change_rule(&self, reader: Reader, id: Uuid, details: &RuleDetails) -> Result<Rule> {
        let store = self.open(reader).await?;
        store.rule(id).await?;
        self.check(reader, &store, details).await?;
        store.change_rule(id, details, reader.is_assistant).await?;
        self.tell(reader.user, MAIL);
        store.rule(id).await
    }

    /// Returns the change that restores it.
    pub async fn remove_rule(&self, reader: Reader, id: Uuid) -> Result<Uuid> {
        let store = self.open(reader).await?;
        let rule = store.rule(id).await?;
        self.allow_somewhere(reader, &store).await?;
        let by = who_deletes(reader.person);
        // The assistant writes down for itself how to undo what it does with rules.
        store.remove_rule(&rule, (!reader.is_assistant).then_some(by)).await?;
        self.tell(reader.user, MAIL);
        self.tell(reader.user, CHANGES);
        Ok(by.deed)
    }

    /// Shows what a rule would do, without doing it.
    pub async fn try_rule(&self, reader: Reader, details: &RuleDetails) -> Result<TriedRule> {
        let store = self.open(reader).await?;
        let in_inbox = self.fitting(&store, details, reader.is_assistant, true).await?.len() as u32;
        let anywhere = self.fitting(&store, details, reader.is_assistant, false).await?;
        let mut newest = vec![];
        for mail in anywhere.iter().take(EXAMPLES) {
            newest.push(store.thread(mail.thread).await?.line);
        }
        Ok(TriedRule { in_inbox, newest })
    }

    /// The mails that a rule is for among those that are here, one of each conversation.
    async fn fitting(
        &self,
        store: &Store,
        details: &RuleDetails,
        by_ai: bool,
        only_inbox: bool,
    ) -> Result<Vec<MailRow>> {
        let mailboxes = store.mailboxes().await?;
        let mut fitting = vec![];
        for mail in store.newest(only_inbox).await? {
            let Some(mailbox) = mailboxes.iter().find(|mailbox| mailbox.id == mail.mailbox) else { continue };
            if counts_in(details, by_ai, mailbox) && self.is_for(store, &details.fits, &mail).await? {
                fitting.push(mail);
            }
        }
        Ok(fitting)
    }

    async fn is_for(&self, store: &Store, wanted: &Fits, mail: &MailRow) -> Result<bool> {
        let is_known = wanted.from_stranger.is_some() && store.knows(mail.mailbox, &mail.sender.address).await?;
        Ok(fits(wanted, mail, is_known))
    }

    /// Everything that has come in goes through the rules once.
    pub(crate) async fn go_through(&self, user: Uuid) -> Result<()> {
        let store = self.store(user).await?;
        let contacts = self.who_for(user).await.contacts();
        loop {
            let fresh = store.fresh().await?;
            let has_changed = store.look_closely(&contacts).await?;
            if fresh.is_empty() {
                if has_changed {
                    self.tell(user, MAIL);
                }
                return Ok(());
            }
            let mut rules = self.rules_in(user, &store).await?;
            rules.retain(|rule| rule.details.is_on && !rule.is_paused);
            let mailboxes = store.mailboxes().await?;
            let mut touched = vec![];
            for mail in &fresh {
                let Some(mailbox) = mailboxes.iter().find(|mailbox| mailbox.id == mail.mailbox) else { continue };
                let mut is_gone = false;
                for rule in &rules {
                    let is_for = counts_in(&rule.details, rule.by_ai, mailbox)
                        && self.is_for(&store, &rule.details.fits, mail).await?;
                    if !is_for {
                        continue;
                    }
                    if !rule.details.fits.about.trim().is_empty() {
                        store.have_judged(rule.id, &[mail.thread]).await?;
                        continue;
                    }
                    store.apply(rule, &[mail.thread], &By::rule(rule)).await?;
                    let goes = |change: &Change| matches!(change, Change::Move(FolderRole::Spam | FolderRole::Trash));
                    is_gone |= rule.details.changes.iter().any(goes);
                    touched.push(mailbox.id);
                }
                if !is_gone && store.is_muted(mail.thread).await? {
                    let by = By::new(Author::Hub).because("The conversation is muted");
                    store.change(&[mail.thread], &[Change::Mute(true)], &by).await?;
                    touched.push(mailbox.id);
                }
                if !is_gone && let Err(error) = self.say_away(user, &store, mailbox, mail).await {
                    tracing::warn!("An automatic reply could not be sent: {error}");
                }
            }
            store.is_through(&fresh.iter().map(|mail| mail.id).collect::<Vec<_>>()).await?;
            self.wake(&touched);
            // From here on it is news.
            self.tell(user, MAIL);
        }
    }

    /// Answers whoever wrote that the person is away, if they want that (RFC 3834).
    async fn say_away(&self, user: Uuid, store: &Store, mailbox: &MailboxRow, mail: &MailRow) -> Result<()> {
        let now = Timestamp::now();
        let Some(away) = mailbox.away.as_ref().filter(|away| away.is_on(now) && !away.text.trim().is_empty()) else {
            return Ok(());
        };
        let to = mail.reply_to.first().unwrap_or(&mail.sender);
        let mut receivers = mail.receivers.iter().chain(mail.copied.iter());
        let is_to_them = receivers.any(|party| party.address.eq_ignore_ascii_case(&mailbox.address));
        let is_own = to.address.eq_ignore_ascii_case(&mailbox.address);
        // What came before they left is no reason to say it.
        let is_older = mail.at.to_jiff() < away.from;
        if mail.is_automatic || !is_to_them || is_own || is_older || !is_address(&to.address) {
            return Ok(());
        }
        if away.only_known && !store.knows(mailbox.id, &to.address.to_lowercase()).await? {
            return Ok(());
        }
        if !store.tell_away(mailbox.id, &to.address.to_lowercase()).await? {
            return Ok(());
        }
        let raw = MessageBuilder::new()
            .message_id(new_id(mailbox))
            .from((mailbox.name.clone(), mailbox.address.clone()))
            .to(to.address.clone())
            .subject(format!("Re: {}", bare_subject(&mail.subject)))
            .date(now.as_second())
            .in_reply_to(mail.message_id.clone())
            .references(vec![mail.message_id.clone()])
            .header("Auto-Submitted", mail_builder::headers::raw::Raw::new("auto-replied"))
            .text_body(hub_format::to_plain(away.text.trim()))
            .html_body(format!("<!doctype html><html><body>{}</body></html>", hub_format::to_page(&away.text)))
            .write_to_vec();
        let raw = raw.map_err(|_| MailError::Invalid("This can't be sent".into()))?;
        let account = self.accounts().get(user, mailbox.id)?;
        if let Err(error) = self.give(user, mailbox, &[to.address.clone()], &raw).await {
            self.has_replied_away(&account, &to.address, Some(&error.to_string()));
            return Err(error.into());
        }
        self.has_replied_away(&account, &to.address, None);
        store.note(&[mail.thread], &By::new(Author::Hub).did(vec![Did::RepliedAway(to.address.clone())])).await
    }

    /// Brings back what was snoozed and what nobody has answered, now and later.
    pub(crate) async fn bring_back(&self, user: Uuid) {
        let next = async {
            let (has_changed, next) = self.store(user).await?.bring_back().await?;
            if has_changed {
                self.tell(user, MAIL);
                self.notices_changed(user);
            }
            Ok::<_, MailError>(next)
        };
        match next.await {
            Ok(Some(next)) => self.wake_at(user, next),
            Ok(None) => {}
            Err(error) => tracing::error!("Snoozed mail can't come back: {error}"),
        }
    }
}

/// The assistant's own rules, and those in plain words, only count where it gets to see the mail.
fn counts_in(details: &RuleDetails, by_ai: bool, mailbox: &MailboxRow) -> bool {
    let needs_ai = by_ai || !details.fits.about.trim().is_empty();
    details.mailbox.is_none_or(|only| only == mailbox.id) && (!needs_ai || mailbox.assistant)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn party(name: &str, address: &str) -> Party {
        Party::new(name, address)
    }

    fn mail(from: Party, subject: &str, body: &str) -> MailRow {
        MailRow {
            id: Uuid::nil(),
            mailbox: Uuid::nil(),
            message_id: "1@x".into(),
            refs: vec![],
            sender: Json(from),
            receivers: Json(vec![party("", "bob+shop@bergs.example")]),
            copied: Json(vec![]),
            reply_to: Json(vec![]),
            subject: subject.into(),
            at: jiff_sqlx::ToSqlx::to_sqlx(Timestamp::UNIX_EPOCH),
            body: body.into(),
            quoted: String::new(),
            files: Json(vec![]),
            has_page: false,
            is_designed: false,
            unsubscribe: None,
            is_automatic: false,
            is_mine: false,
            seen: false,
            flagged: false,
            thread: Uuid::nil(),
            doubts: Json(vec![]),
            is_vouched: false,
            is_proven: None,
        }
    }

    fn list(all: &[&str]) -> Vec<String> {
        all.iter().map(|one| (*one).to_owned()).collect()
    }

    #[test]
    fn senders_are_known_by_address_domain_or_name() {
        let from = |wanted: &str| is_one_of(&party("Élise Berg", "elise@mail.shop.example"), &list(&[wanted]));
        assert!(from("elise@mail.shop.example") && from("ELISE@mail.shop.example"));
        assert!(from("@shop.example") && from("@mail.shop.example") && from("elise berg") && from("shop"));
        assert!(!from("lise@mail.shop.example") && !from("@op.example") && !from("kari") && !from(""));
    }

    #[test]
    fn everything_that_is_said_has_to_be_true() {
        let shop = mail(party("Shop", "news@shop.example"), "Your invoice 12", "Thanks for the order. Pay by Friday.");
        let is = |wanted: Fits| fits(&wanted, &shop, false);
        assert!(is(Fits { subject: list(&["invoice", "receipt"]), ..Fits::default() }));
        assert!(is(Fits { words: list(&["pay by"]), from: list(&["@shop.example"]), ..Fits::default() }));
        assert!(is(Fits { to: list(&["bob+shop@bergs.example"]), has_files: Some(false), ..Fits::default() }));
        assert!(is(Fits { from_stranger: Some(true), ..Fits::default() }));
        assert!(!is(Fits { subject: list(&["invoice"]), from: list(&["@bank.example"]), ..Fits::default() }));
        assert!(!is(Fits { from_stranger: Some(false), ..Fits::default() }));
        assert!(!is(Fits { has_files: Some(true), ..Fits::default() }));
        // A word that only ends like this is another one.
        assert!(!is(Fits { subject: list(&["voice"]), ..Fits::default() }));
    }
}
