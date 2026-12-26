//! Invitations to something in a calendar (RFC 5546 and 6047), as Google Calendar, Outlook and others send them by mail.
//!
//! The hub understands the file in the mail by itself and asks no AI. When one comes, it finds out whether somebody waits
//! for an answer, and brings what the person has agreed to up to date in their calendar if it was moved or called off
//! ([`Mail::go_through_invitations`]). What comes from somebody else than before only changes the calendar once the
//! person says so.
//!
//! The answer is a mail like every other one, which the person can still stop for a moment. Only once it is out is the
//! event in their own calendar, or gone from it ([`Mail::has_answered`]).

use std::collections::{HashMap, HashSet};

use hub_calendar::{
    Viewer,
    invited::{Invited, Kept, Method, each, invited},
};
use hub_protocol::{
    calendar::{EventDetails, EventStatus, When},
    mail::{
        Answer, AnswerInvitation, Did, DraftContent, DraftState, Invitation, InvitationState, MAIL, MailAccess, Party,
        SendDraft, Told,
    },
};
use jiff::{
    Timestamp,
    civil::{DateTime, Time},
    tz::TimeZone,
};
use jiff_sqlx::{Timestamp as SqlTimestamp, ToSqlx};
use sqlx::{FromRow, PgConnection, types::Json};
use uuid::Uuid;

use crate::{
    Mail, MailError, Reader, Result,
    content::Invite,
    history::By,
    invalid,
    store::{FINDABLE, MailboxRow, Store, from_word, word},
};

/// How many new ones the hub looks at together.
const TOGETHER: i64 = 50;
/// More events than this in one file are a calendar of their own.
const MOST_EVENTS: usize = 50;

/// An invitation, with what counts about its mail.
#[derive(Clone, FromRow)]
pub struct InvitationRow {
    mail: Uuid,
    mailbox: Uuid,
    uid: String,
    occurrence: String,
    method: String,
    sequence: i32,
    stamped_at: Option<SqlTimestamp>,
    organizer: Option<String>,
    file: String,
    at: SqlTimestamp,
    sender: Json<Party>,
    receivers: Json<Vec<Party>>,
    is_mine: bool,
    /// Whether nothing speaks against that it comes from whom it says.
    is_trusted: bool,
}

/// Whether whoever invites the person waits to hear from them. An answer that is on its way is one.
macro_rules! waits {
    () => {
        "i.waits and not i.is_set_aside and (i.ends_at is null or i.ends_at > now()) and not exists (
             select from drafts d where d.answers = i.mail and d.answer is not null and d.gone_at is null
                 and d.state in ('waiting', 'sending'))"
    };
}
pub(crate) use waits;

const INVITATION: &str = "i.mail, i.mailbox, i.uid, i.occurrence, i.method, i.sequence, i.stamped_at, i.organizer, i.file, \
                          m.at, m.sender, m.receivers, m.is_mine, \
                          (m.is_vouched or m.doubts = '[]' and m.is_proven is not false) as is_trusted";

impl InvitationRow {
    fn is_cancelled(&self) -> bool {
        self.method == "cancel"
    }

    /// Which of two is newer. What came later counts if they do not say.
    fn age(&self) -> (i32, Option<Timestamp>, Timestamp) {
        (self.sequence, self.stamped_at.map(|at| at.to_jiff()), self.at.to_jiff())
    }

    /// Whether it can change what another mail has said. Anybody can write what they want into a file, so it has to come from
    /// whoever invites them, or from where the other one came from.
    fn follows(&self, sender: &str, organizer: Option<&str>) -> bool {
        let own = self.sender.address.to_lowercase();
        let is_by_organizer = self.organizer.as_deref() == Some(own.as_str());
        self.is_trusted && self.organizer.as_deref() == organizer && (is_by_organizer || own == sender.to_lowercase())
    }

    fn follows_mail(&self, other: &Self) -> bool {
        self.mail == other.mail || self.follows(&other.sender.address, other.organizer.as_deref())
    }

    fn says(&self, zone: &TimeZone) -> Option<Invited> {
        read(&self.file, zone)
    }
}

fn read(file: &str, zone: &TimeZone) -> Option<Invited> {
    invited(file, zone.iana_name().unwrap_or("UTC")).ok().flatten()
}

/// What the person has said.
#[derive(Clone, FromRow)]
struct AnswerRow {
    mailbox: Uuid,
    uid: String,
    occurrence: String,
    answer: String,
    /// The mail that they answered, or that has changed it since, and its file, which is in the calendar.
    mail: Uuid,
    file: String,
    /// Who sent that.
    sender: String,
    asks_again: bool,
}

impl AnswerRow {
    fn answer(&self) -> Option<Answer> {
        from_word(&self.answer)
    }
}

/// Everything that came about some events, and what the person has said about them.
struct About {
    rows: Vec<InvitationRow>,
    answers: Vec<AnswerRow>,
}

impl About {
    /// What was said last. Whoever calls off all of it also calls off each time.
    fn newest<'a>(&'a self, row: &'a InvitationRow) -> &'a InvitationRow {
        let same = self.rows.iter().filter(|one| one.mailbox == row.mailbox && one.uid == row.uid);
        let same = same.filter(|one| one.follows_mail(row));
        let gone = same.clone().find(|one| one.is_cancelled() && one.occurrence.is_empty() && one.at > row.at);
        let same = same.filter(|one| one.occurrence == row.occurrence);
        gone.or_else(|| same.max_by_key(|one| one.age())).unwrap_or(row)
    }

    /// The mails that nobody has to answer any more because of this one.
    fn replaced_by(&self, row: &InvitationRow) -> Vec<Uuid> {
        let same = self.rows.iter().filter(|one| one.mailbox == row.mailbox && one.uid == row.uid);
        let is_same = |one: &&InvitationRow| one.occurrence == row.occurrence || row.occurrence.is_empty();
        let replaced = same.filter(is_same).filter(|one| one.mail != row.mail && row.follows_mail(one));
        replaced.map(|one| one.mail).collect()
    }

    /// What was said before.
    fn before(&self, row: &InvitationRow) -> Option<&InvitationRow> {
        let same = self.rows.iter().filter(|one| one.mailbox == row.mailbox && one.uid == row.uid);
        let same = same.filter(|one| one.occurrence == row.occurrence && !one.is_cancelled() && one.age() < row.age());
        let same = same.filter(|one| row.follows_mail(one));
        same.max_by_key(|one| one.age())
    }

    /// Whoever comes to all of it also comes to each time, until they say something else.
    fn answer(&self, row: &InvitationRow) -> Option<&AnswerRow> {
        let to = |occurrence: &str| {
            self.answers.iter().find(|answer| {
                answer.mailbox == row.mailbox && answer.uid == row.uid && answer.occurrence == occurrence
            })
        };
        to(&row.occurrence).or_else(|| to(""))
    }
}

/// Whom they invite. The address can be another one of the same mailbox, and an answer has to come from that one.
fn me(mailbox: &MailboxRow, says: &Invited, row: &InvitationRow) -> Party {
    let is_invited = |address: &str| says.guests.iter().any(|guest| guest.party.address.eq_ignore_ascii_case(address));
    let own = || mailbox.address.to_lowercase();
    let address = if is_invited(&mailbox.address) {
        own()
    } else {
        let mut invited = row.receivers.iter().filter(|party| is_invited(&party.address));
        match (invited.next(), invited.next()) {
            (Some(one), None) => one.address.to_lowercase(),
            _ => own(),
        }
    };
    Party::new(mailbox.name.clone(), address)
}

/// Whether somebody wants to know from the person whether they come.
fn asks(row: &InvitationRow, says: &Invited, me: &Party) -> bool {
    let is_own = says.organizer.as_ref().is_some_and(|from| from.address == me.address);
    says.method == Method::Request && !row.is_mine && !is_own
}

/// Whether the person has invited the others.
fn is_host(row: &InvitationRow, says: &Invited, me: &Party) -> bool {
    row.is_mine && says.organizer.as_ref().is_some_and(|from| from.address == me.address)
}

/// What the file knows about an answer that the person gave somewhere else.
fn said_elsewhere(says: &Invited, me: &Party) -> Option<Answer> {
    says.guests.iter().find(|guest| guest.party.address == me.address)?.answer
}

fn address(party: Option<&Party>) -> Option<String> {
    Some(party?.address.to_lowercase())
}

fn is_moved(says: &Invited, was: &Invited) -> bool {
    (&says.details.when, &says.details.repeat) != (&was.details.when, &was.details.repeat)
}

impl Store {
    async fn invitations_where(&self, what: &str, mails: &[Uuid], most: i64) -> Result<Vec<InvitationRow>> {
        let query = format!(
            "select {INVITATION} from invitations i join mails m on m.id = i.mail
             where {what} and ($1::uuid[] = '{{}}' or i.mail = any($1)) order by m.at limit $2"
        );
        let query = sqlx::query_as(sqlx::AssertSqlSafe(query)).bind(mails).bind(most);
        let mut rows: Vec<InvitationRow> = query.fetch_all(&self.pool).await?;
        rows.retain(|row| self.has(row.mailbox));
        Ok(rows)
    }

    /// The invitations in these mails.
    async fn invitations_in(&self, mails: &[Uuid]) -> Result<Vec<InvitationRow>> {
        if mails.is_empty() {
            return Ok(vec![]);
        }
        self.invitations_where("true", mails, i64::MAX).await
    }

    async fn invitation(&self, mail: Uuid) -> Result<InvitationRow> {
        self.invitations_in(&[mail]).await?.pop().ok_or(MailError::NotFound)
    }

    /// Everything about the same events as these.
    async fn about(&self, rows: &[InvitationRow]) -> Result<About> {
        let uids: Vec<&str> = rows.iter().map(|row| row.uid.as_str()).collect();
        // Nobody listens to spam.
        let query = format!(
            "select {INVITATION} from invitations i join mails m on m.id = i.mail
             where i.uid = any($1) and not exists (
                 select from copies c join folders f on f.id = c.folder where c.mail = m.id and f.role = 'spam')"
        );
        let mut rows: Vec<InvitationRow> =
            sqlx::query_as(sqlx::AssertSqlSafe(query)).bind(&uids).fetch_all(&self.pool).await?;
        rows.retain(|row| self.has(row.mailbox));
        let answers = sqlx::query_as(
            "select mailbox, uid, occurrence, answer, mail, file, sender, asks_again from answers where uid = any($1)",
        );
        Ok(About { rows, answers: answers.bind(&uids).fetch_all(&self.pool).await? })
    }

    /// The answers that are on their way, by the mail that they answer: the draft and what it says.
    async fn answers_on_their_way(&self, mails: &[Uuid]) -> Result<HashMap<Uuid, (Uuid, Answer)>> {
        let rows: Vec<(Uuid, Uuid, String)> = sqlx::query_as(
            "select answers, id, answer from drafts
             where answers = any($1) and answer is not null and gone_at is null and state in ('waiting', 'sending')
             order by changed_at",
        )
        .bind(mails)
        .fetch_all(&self.pool)
        .await?;
        let rows = rows.into_iter().filter_map(|(mail, draft, answer)| Some((mail, (draft, from_word(&answer)?))));
        Ok(rows.collect())
    }

    /// Those that the hub has not looked at yet, the oldest first.
    async fn new_invitations(&self) -> Result<Vec<InvitationRow>> {
        self.invitations_where(&format!("i.is_new and {FINDABLE}"), &[], TOGETHER).await
    }

    /// The hub knows now what this one means. Whoever has asked before no longer waits for an answer to that.
    async fn is_understood(&self, row: &InvitationRow, ends_at: Option<Timestamp>, waits: bool) -> Result<()> {
        sqlx::query("update invitations set is_new = false, waits = $2, ends_at = $3 where mail = $1")
            .bind(row.mail)
            .bind(waits)
            .bind(ends_at.map(|at| at.to_sqlx()))
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Nobody waits any more for an answer to these.
    async fn stop_waiting(&self, mails: &[Uuid]) -> Result<()> {
        sqlx::query("update invitations set waits = false where mail = any($1)")
            .bind(mails)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    async fn keep_answer(&self, row: &InvitationRow, answer: Answer, asks_again: bool) -> Result<()> {
        sqlx::query(
            "insert into answers (mailbox, uid, occurrence, answer, mail, file, sender, asks_again)
             values ($1, $2, $3, $4, $5, $6, $7, $8)
             on conflict (mailbox, uid, occurrence) do update set answer = excluded.answer, mail = excluded.mail,
                 file = excluded.file, sender = excluded.sender, asks_again = excluded.asks_again, at = now()",
        )
        .bind(row.mailbox)
        .bind(&row.uid)
        .bind(&row.occurrence)
        .bind(word(answer))
        .bind(row.mail)
        .bind(&row.file)
        .bind(row.sender.address.to_lowercase())
        .bind(asks_again)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn forget_answer(&self, row: &InvitationRow) -> Result<()> {
        sqlx::query("delete from answers where mailbox = $1 and uid = $2 and occurrence = $3")
            .bind(row.mailbox)
            .bind(&row.uid)
            .bind(&row.occurrence)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Those of these conversations with an invitation that waits for an answer, and the mail that has it.
    async fn invited_in(&self, threads: &[Uuid]) -> Result<HashMap<Uuid, Uuid>> {
        let rows: Vec<(Uuid, Uuid)> = sqlx::query_as(concat!(
            "select m.thread, m.id from mails m join invitations i on i.mail = m.id where m.thread = any($1) and ",
            waits!(),
            " order by m.at"
        ))
        .bind(threads)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.into_iter().collect())
    }

    /// What was moved or called off lately after the person had agreed to it, and they have not read it yet. Without what the
    /// assistant may not see, because it reads the overview of their day as well.
    async fn changed_lately(&self) -> Result<Vec<(Uuid, Uuid)>> {
        let rows: Vec<(Uuid, Uuid, Uuid)> = sqlx::query_as(concat!(
            "select m.thread, m.id, m.mailbox from mails m join invitations i on i.mail = m.id join mailboxes b on b.id = m.mailbox
             where b.access <> 'off' and not m.seen and not m.is_mine and not i.is_new and not i.is_set_aside and m.at > now() - interval '3 days'
                 and (i.ends_at is null or i.ends_at > now()) and exists (
                     select from answers a where a.mailbox = i.mailbox and a.uid = i.uid and a.answer <> 'no')
                 and not (",
            waits!(),
            ") order by m.at"
        ))
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .into_iter()
            .filter(|(.., mailbox)| self.has(*mailbox))
            .map(|(thread, mail, _)| (thread, mail))
            .collect())
    }

    /// Those of these conversations whose newest mail has something for the calendar.
    pub async fn with_invitations(&self, threads: &[Uuid]) -> Result<HashSet<Uuid>> {
        let found: Vec<Uuid> = sqlx::query_scalar(
            "select t from unnest($1::uuid[]) as t where exists (select from invitations where mail =
                 (select id from mails where thread = t and not is_mine order by at desc limit 1))",
        )
        .bind(threads)
        .fetch_all(&self.pool)
        .await?;
        Ok(found.into_iter().collect())
    }
}

/// Keeps what a mail invites to. Nothing lets go of what it had before.
pub async fn keep_invite(tx: &mut PgConnection, mailbox: Uuid, mail: Uuid, invite: Option<&Invite>) -> Result<()> {
    let Some(Invite { file, says }) = invite else {
        sqlx::query("delete from invitations where mail = $1").bind(mail).execute(tx).await?;
        return Ok(());
    };
    let (sequence, stamped_at) = says.age();
    let method = match says.method {
        Method::Request => "request",
        Method::Cancel => "cancel",
        Method::Publish => "publish",
    };
    sqlx::query(
        "insert into invitations (mail, mailbox, uid, occurrence, method, sequence, stamped_at, organizer, file)
         values ($1, $2, $3, $4, $5, $6, $7, $8, $9) on conflict (mail) do nothing",
    )
    .bind(mail)
    .bind(mailbox)
    .bind(&says.uid)
    .bind(says.occurrence.as_deref().unwrap_or_default())
    .bind(method)
    .bind(sequence)
    .bind(stamped_at.map(|at| at.to_sqlx()))
    .bind(says.organizer.as_ref().map(|from| from.address.to_lowercase()))
    .bind(file)
    .execute(tx)
    .await?;
    Ok(())
}

/// The person does not want to answer the invitations in these conversations, or wants to after all.
pub async fn set_aside(tx: &mut PgConnection, threads: &[Uuid], on: bool) -> Result<()> {
    sqlx::query("update invitations set is_set_aside = $2 where mail in (select id from mails where thread = any($1))")
        .bind(threads)
        .bind(on)
        .execute(tx)
        .await?;
    Ok(())
}

impl Mail {
    /// What came in new mails about events: some ask the person, and some change what they have agreed to.
    pub(crate) async fn go_through_invitations(&self, user: Uuid) -> anyhow::Result<()> {
        let store = self.store(user).await?;
        let viewer = Viewer { user, person: (self.0.setup.person)(user).await? };
        loop {
            let new = store.new_invitations().await?;
            if new.is_empty() {
                break;
            }
            for row in new {
                self.go_through_one(viewer, &store, &row).await?;
            }
            self.tell(user, MAIL);
            self.notices_changed(user);
        }
        while self.go_through_answers(viewer, &store).await? {
            self.tell(user, MAIL);
        }
        Ok(())
    }

    async fn go_through_one(&self, viewer: Viewer, store: &Store, row: &InvitationRow) -> anyhow::Result<()> {
        let (now, zone) = (Timestamp::now(), self.zone().await);
        let Some(says) = row.says(&zone) else { return Ok(store.is_understood(row, None, false).await?) };
        let ends_at = says.ends_at(now, &zone);
        let about = store.about(std::slice::from_ref(row)).await?;
        if about.newest(row).mail != row.mail || ends_at.is_some_and(|at| at <= now) {
            return Ok(store.is_understood(row, ends_at, false).await?);
        }
        store.stop_waiting(&about.replaced_by(row)).await?;
        let me = me(&store.mailbox(row.mailbox).await?, &says, row);
        let is_asked = asks(row, &says, &me);
        let before = about.answer(row).and_then(|before| Some((before, before.answer()?, read(&before.file, &zone)?)));
        let waits = match before {
            Some((before, answer, was)) if row.follows(&before.sender, address(was.organizer.as_ref()).as_deref()) => {
                if answer != Answer::No {
                    self.follow(viewer, row, &says, before, answer).await?;
                }
                // Whoever comes to all of it has not said anything about this one time.
                let waits = is_asked && (is_moved(&says, &was) || before.occurrence != row.occurrence);
                if !row.is_cancelled() {
                    store.keep_answer(row, answer, waits).await?;
                }
                waits
            }
            Some(_) => is_asked,
            None => is_asked && said_elsewhere(&says, &me).is_none(),
        };
        Ok(store.is_understood(row, ends_at, waits).await?)
    }

    /// Whoever invited the person has moved it or called it off. What they took out of their calendar stays out.
    async fn follow(
        &self,
        viewer: Viewer,
        row: &InvitationRow,
        says: &Invited,
        before: &AnswerRow,
        answer: Answer,
    ) -> Result<()> {
        if row.is_cancelled() {
            return self.keep_in_calendar(viewer, &row.file, None, Answer::No).await;
        }
        let kept = self.0.setup.calendars.named(viewer, &[says.name(), says.uid.clone()]).await?;
        if kept.is_empty() {
            return Ok(());
        }
        self.keep_in_calendar(viewer, &row.file, Some(&before.file), answer).await
    }

    /// Puts what is in a file into the calendar or takes it out, as the person says. `was` is the file that they answered
    /// before.
    async fn keep_in_calendar(&self, viewer: Viewer, file: &str, was: Option<&str>, answer: Answer) -> Result<()> {
        let (calendars, zone) = (&self.0.setup.calendars, self.zone().await);
        for file in each(file)?.iter().take(MOST_EVENTS) {
            match answer {
                Answer::Yes => drop(calendars.keep_invited(viewer, file, was, EventStatus::Confirmed, &zone).await?),
                Answer::Maybe => drop(calendars.keep_invited(viewer, file, was, EventStatus::Tentative, &zone).await?),
                Answer::No => drop(calendars.drop_invited(viewer, file, &zone).await?),
            }
        }
        Ok(())
    }

    /// The invitations in these mails, as the person sees them.
    pub(crate) async fn invitations(
        &self,
        reader: Reader,
        store: &Store,
        mails: &[Uuid],
    ) -> Result<HashMap<Uuid, Invitation>> {
        let rows = store.invitations_in(mails).await?;
        if rows.is_empty() {
            return Ok(HashMap::new());
        }
        let (now, zone) = (Timestamp::now(), self.zone().await);
        let (about, on_their_way) = (store.about(&rows).await?, store.answers_on_their_way(mails).await?);
        let mailboxes = store.mailboxes().await?;
        let all: Vec<_> = rows.iter().filter_map(|row| Some((row, row.says(&zone)?))).collect();
        let names: Vec<_> = all.iter().flat_map(|(_, says)| [says.name(), says.uid.clone()]).collect();
        let viewer = Viewer { user: reader.user, person: reader.person };
        let kept = self.0.setup.calendars.named(viewer, &names).await.unwrap_or_else(|error| {
            tracing::warn!("The calendar could not be asked about an invitation: {error}");
            HashMap::new()
        });
        let uids: Vec<&str> = all.iter().map(|(_, says)| says.uid.as_str()).collect();
        let hosted = self.hosted_by_name(store, &uids).await?;
        let mut found: HashMap<Uuid, Invitation> = HashMap::new();
        for (row, says) in all {
            let Some(mailbox) = mailboxes.iter().find(|mailbox| mailbox.id == row.mailbox) else { continue };
            let me = me(mailbox, &says, row);
            let newest = about.newest(row);
            let state = if newest.is_cancelled() {
                InvitationState::Cancelled
            } else if newest.mail != row.mail {
                InvitationState::Outdated
            } else if says.ends_at(now, &zone).is_some_and(|at| at <= now) {
                InvitationState::Over
            } else if asks(row, &says, &me) {
                InvitationState::Asks
            } else if is_host(row, &says, &me) {
                InvitationState::Hosts
            } else {
                InvitationState::Offers
            };
            let its: Option<&Kept> = kept.get(&says.name()).or_else(|| kept.get(&says.uid));
            let is_settled =
                |said: &&AnswerRow| state == InvitationState::Cancelled || said.mail == row.mail && !said.asks_again;
            let (answer, told) = match (on_their_way.get(&row.mail), about.answer(row)) {
                (Some((_, answer)), _) => (Some(*answer), Told::Soon),
                (None, Some(said)) => (Some(said).filter(is_settled).and_then(AnswerRow::answer), Told::Sent),
                (None, None) => (said_elsewhere(&says, &me), Told::Elsewhere),
            };
            let is_told = answer.is_some() && !matches!(state, InvitationState::Offers | InvitationState::Hosts);
            // Whoever invites others knows more than the mail by now.
            let its_name = (says.uid.clone(), says.occurrence.clone().unwrap_or_default());
            let own = hosted.get(&its_name).filter(|_| is_host(row, &says, &me));
            let when = says.next(now, &zone);
            let was = about.before(row).filter(|_| !row.is_cancelled()).and_then(|before| before.says(&zone));
            let was = was.filter(|was| is_moved(&says, was)).map(|was| was.next(now, &zone));
            let guests = says.guests.iter().filter(|guest| {
                guest.party.address != me.address
                    && Some(&guest.party.address) != says.organizer.as_ref().map(|from| &from.address)
            });
            let invitation = Invitation {
                state,
                repeats: says.repeats(),
                from: says.organizer.clone().filter(|from| from.address != me.address),
                guests: own.map_or_else(|| guests.cloned().collect(), |(_, guests)| guests.clone()),
                link: says.link.clone(),
                answer,
                told: is_told.then_some(told),
                event: its.map(|kept| kept.event).or(own.map(|(event, _)| *event)),
                was: was.filter(|was| *was != when),
                when,
                plans: None,
                events: says.events as u32,
                details: EventDetails { calendar: its.map(|kept| kept.calendar).unwrap_or_default(), ..says.details },
            };
            found.insert(row.mail, invitation);
        }
        self.add_plans(reader, &mut found).await;
        Ok(found)
    }

    /// Adds what else the person has on the day of each.
    async fn add_plans(&self, reader: Reader, found: &mut HashMap<Uuid, Invitation>) {
        let is_open = |one: &Invitation| matches!(one.state, InvitationState::Asks | InvitationState::Offers);
        let whens: Vec<When> = found.values().filter(|one| is_open(one)).map(|one| one.when.clone()).collect();
        let plans = match self.plans(reader, &whens).await {
            Ok(Some(plans)) => plans,
            Ok(None) => return,
            Err(error) => return tracing::warn!("The calendar could not be asked about an invitation: {error}"),
        };
        for one in found.values_mut().filter(|one| is_open(one)) {
            one.plans = Some(plans.on_the_day(&one.when, one.event));
        }
    }

    /// The invitations that wait for an answer in these conversations, each with its mail.
    pub(crate) async fn waiting_invitations(
        &self,
        reader: Reader,
        store: &Store,
        threads: &[Uuid],
    ) -> Result<HashMap<Uuid, (Uuid, Invitation)>> {
        let waiting = store.invited_in(threads).await?;
        let mails: Vec<Uuid> = waiting.values().copied().collect();
        let mut invitations = self.invitations(reader, store, &mails).await?;
        let with = |(thread, mail)| Some((thread, (mail, invitations.remove(&mail)?)));
        Ok(waiting.into_iter().filter_map(with).collect())
    }

    /// What the person had agreed to and is not as it was, by the conversation that says so and its mail.
    pub(crate) async fn changed_invitations(&self, reader: Reader) -> Result<HashMap<Uuid, (Uuid, Invitation)>> {
        let store = self.open(reader).await?;
        let changed = store.changed_lately().await?;
        let mails: Vec<Uuid> = changed.iter().map(|(_, mail)| *mail).collect();
        let mut invitations = self.invitations(reader, &store, &mails).await?;
        let changed =
            changed.into_iter().filter_map(|(thread, mail)| Some((thread, (mail, invitations.remove(&mail)?))));
        let is_news = |one: &Invitation| one.state == InvitationState::Cancelled || one.was.is_some();
        Ok(changed.filter(|(_, (_, one))| is_news(one)).collect())
    }

    async fn invitation(&self, reader: Reader, store: &Store, mail: Uuid) -> Result<Invitation> {
        self.invitations(reader, store, &[mail]).await?.remove(&mail).ok_or(MailError::NotFound)
    }

    /// Tells whoever invites the person whether they come, or puts what nobody has asked about into their calendar.
    pub async fn answer_invitation(&self, reader: Reader, mail: Uuid, said: AnswerInvitation) -> Result<Invitation> {
        let store = self.open(reader).await?;
        let row = store.invitation(mail).await?;
        let shown = self.invitation(reader, &store, mail).await?;
        match shown.state {
            InvitationState::Asks => {
                self.allow(reader, &store, &[row.mailbox], MailAccess::Send).await?;
                self.stop_answer(reader, &store, mail).await?;
                let Some(to) = shown.from else { return Err(MailError::NotFound) };
                let content = DraftContent {
                    to: vec![to],
                    subject: subject(said.answer, &shown.details.title),
                    text: said.words.trim().to_owned(),
                    answer: Some(said.answer),
                    ..DraftContent::new(row.mailbox)
                };
                let draft = store.add_draft(&content, Some(mail), None).await?;
                if let Err(error) = self.send(reader, draft, SendDraft::default()).await {
                    // Nobody has to find half an answer among their drafts.
                    store.remove_draft(draft).await?;
                    return Err(error);
                }
            }
            InvitationState::Offers => {
                self.allow(reader, &store, &[row.mailbox], MailAccess::Organize).await?;
                let viewer = Viewer { user: reader.user, person: reader.person };
                self.settle_invitation(viewer, &store, &row, said.answer, &reader.into()).await?;
            }
            InvitationState::Cancelled => return invalid("This event was cancelled"),
            InvitationState::Outdated => return invalid("There's a newer invitation to this event"),
            InvitationState::Over => return invalid("This event is over"),
            InvitationState::Hosts => return invalid("You sent this invitation yourself"),
        }
        self.tell(reader.user, MAIL);
        self.notices_changed(reader.user);
        self.invitation(reader, &store, mail).await
    }

    /// Stops an answer that has not gone out yet. Says whether there was one.
    async fn stop_answer(&self, reader: Reader, store: &Store, mail: Uuid) -> Result<bool> {
        let Some((draft, _)) = store.answers_on_their_way(&[mail]).await?.remove(&mail) else { return Ok(false) };
        if !store.set_draft_state(draft, &["waiting"], &DraftState::Writing).await? {
            return invalid("It's too late to undo. The reply is being sent");
        }
        store.remove_draft(draft).await?;
        self.drafts_changed(reader.user);
        Ok(true)
    }

    /// Takes back an answer that has not gone out yet, or takes out of the calendar what nobody waits for.
    pub async fn take_back_answer(&self, reader: Reader, mail: Uuid) -> Result<Invitation> {
        let store = self.open(reader).await?;
        let row = store.invitation(mail).await?;
        self.allow(reader, &store, &[row.mailbox], MailAccess::Organize).await?;
        if !self.stop_answer(reader, &store, mail).await? {
            if self.invitation(reader, &store, mail).await?.state == InvitationState::Asks {
                return invalid("Your reply was already sent. You can still change your answer");
            }
            let viewer = Viewer { user: reader.user, person: reader.person };
            self.keep_in_calendar(viewer, &row.file, None, Answer::No).await?;
            store.forget_answer(&row).await?;
        }
        self.tell(reader.user, MAIL);
        self.notices_changed(reader.user);
        self.invitation(reader, &store, mail).await
    }

    /// Whoever invited the person knows now what they say. The mail is out, so a problem with the calendar is one of the hub.
    pub(crate) async fn has_answered(&self, viewer: Viewer, store: &Store, mail: Uuid, answer: Answer, by: &By) {
        let done = async {
            let row = store.invitation(mail).await?;
            self.settle_invitation(viewer, store, &row, answer, by).await
        };
        match done.await {
            // The mail that they answered is gone.
            Ok(()) | Err(MailError::NotFound) => {}
            Err(error) => tracing::error!("What somebody was invited to is not in their calendar: {error}"),
        }
    }

    async fn settle_invitation(
        &self,
        viewer: Viewer,
        store: &Store,
        row: &InvitationRow,
        answer: Answer,
        by: &By,
    ) -> Result<()> {
        let about = store.about(std::slice::from_ref(row)).await?;
        let was = about.answer(row).map(|before| before.file.clone());
        store.keep_answer(row, answer, false).await?;
        store.stop_waiting(&[row.mail]).await?;
        store.note(&[store.mail(row.mail).await?.thread], &by.did(vec![Did::Answered(answer)])).await?;
        self.keep_in_calendar(viewer, &row.file, was.as_deref(), answer).await
    }

    /// What an answer says for people, and the file that says it to the calendar of whoever invited them (RFC 6047). Nothing
    /// if the mail with the invitation is gone.
    pub(crate) async fn answer_in_full(
        &self,
        store: &Store,
        mailbox: &MailboxRow,
        mail: Uuid,
        answer: Answer,
        words: &str,
    ) -> Result<Option<(String, String)>> {
        let row = match store.invitation(mail).await {
            Err(MailError::NotFound) => return Ok(None),
            row => row?,
        };
        let (now, zone) = (Timestamp::now(), self.zone().await);
        let Some(says) = row.says(&zone) else { return Ok(None) };
        let me = me(mailbox, &says, &row);
        let file = hub_calendar::invited::answer(&row.file, &me, answer, words, now)?;
        Ok(Some((in_words(&me.name, answer, words, &says, &says.next(now, &zone)), file)))
    }
}

/// As other programs write it, so that people know it.
fn subject(answer: Answer, title: &str) -> String {
    let word = match answer {
        Answer::Yes => "Accepted",
        Answer::Maybe => "Tentative",
        Answer::No => "Declined",
    };
    format!("{word}: {title}")
}

/// When something is, for somebody who can be anywhere.
pub(crate) fn written(when: &When) -> String {
    let day = |at: DateTime| at.strftime("%A, %-d %B %Y").to_string();
    match when {
        When::Days { first, last } if first == last => day(first.to_datetime(Time::midnight())),
        When::Days { first, last } => {
            format!("{} to {}", day(first.to_datetime(Time::midnight())), day(last.to_datetime(Time::midnight())))
        }
        When::Times { start, end, time_zone, .. } => {
            let ends = if start.date() == end.date() { String::new() } else { format!("{}, ", day(*end)) };
            let (from, to) = (start.strftime("%H:%M"), end.strftime("%H:%M"));
            format!("{}, {from} to {ends}{to} ({time_zone})", day(*start))
        }
    }
}

/// What an answer says for whoever reads it without a calendar.
fn in_words(me: &str, answer: Answer, words: &str, says: &Invited, when: &When) -> String {
    let did = match answer {
        Answer::Yes => "accepted",
        Answer::Maybe => "tentatively accepted",
        Answer::No => "declined",
    };
    let who = if me.trim().is_empty() { "I have".to_owned() } else { format!("{} has", me.trim()) };
    let mut time = written(when);
    if let Some(repeats) = says.repeats() {
        time += &format!("\n{repeats}");
    }
    let answer = format!("{who} {did} this invitation.\n\n{}\n{time}", says.details.title);
    if words.is_empty() { answer } else { format!("{words}\n\n{answer}") }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = "BEGIN:VCALENDAR\r\nMETHOD:REQUEST\r\nBEGIN:VEVENT\r\nUID:boat\r\nDTSTAMP:20270102T100000Z\r\n\
        DTSTART:20270121T170000Z\r\nDTEND:20270121T183000Z\r\nSUMMARY:The boat\r\n\
        ORGANIZER:mailto:kari@holm.example\r\nATTENDEE;PARTSTAT=NEEDS-ACTION:mailto:post@bergs.example\r\n\
        ATTENDEE;PARTSTAT=ACCEPTED:mailto:erik@lund.example\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";

    fn party(address: &str) -> Party {
        Party::new("", address)
    }

    fn row(sequence: i32, day: i8, method: &str, occurrence: &str) -> InvitationRow {
        let at = jiff::civil::date(2027, 1, day).at(9, 0, 0, 0).to_zoned_datetime(TimeZone::UTC).unwrap().timestamp();
        InvitationRow {
            mail: Uuid::from_u128(day as u128),
            mailbox: Uuid::nil(),
            uid: "boat".into(),
            occurrence: occurrence.into(),
            method: method.into(),
            sequence,
            stamped_at: None,
            organizer: Some("kari@holm.example".into()),
            file: FILE.into(),
            at: at.to_sqlx(),
            sender: Json(party("kari@holm.example")),
            receivers: Json(vec![party("post@bergs.example")]),
            is_mine: false,
            is_trusted: true,
        }
    }

    fn mailbox() -> MailboxRow {
        MailboxRow {
            id: Uuid::nil(),
            address: "bob@bergs.example".into(),
            name: "Bob Berg".into(),
            signature: String::new(),
            access: "off".into(),
            away: None,
            loads_pictures: false,
            syncs_drafts: false,
            follows_up: false,
        }
    }

    #[test]
    fn the_newest_counts() {
        let rows = vec![
            row(0, 2, "request", ""),
            row(1, 5, "request", ""),
            row(0, 6, "request", ""),
            row(0, 7, "request", "x"),
        ];
        let about = About { rows: rows.clone(), answers: vec![] };
        assert_eq!(about.newest(&rows[0]).mail, rows[1].mail);
        assert_eq!(about.newest(&rows[3]).mail, rows[3].mail);
        assert_eq!(about.before(&rows[1]).unwrap().mail, rows[2].mail);
        // Whoever calls off all of it does not have to say so for each time.
        let gone = row(2, 9, "cancel", "");
        let about = About { rows: [rows.clone(), vec![gone.clone()]].concat(), answers: vec![] };
        assert!(rows.iter().all(|row| about.newest(row).mail == gone.mail));
    }

    #[test]
    fn an_answer_to_all_of_it_is_one_to_each_time() {
        let answer = |occurrence: &str, answer: Answer| AnswerRow {
            mailbox: Uuid::nil(),
            uid: "boat".into(),
            occurrence: occurrence.into(),
            answer: word(answer),
            mail: Uuid::nil(),
            file: FILE.into(),
            sender: "kari@holm.example".into(),
            asks_again: false,
        };
        let about = About { rows: vec![], answers: vec![answer("", Answer::Yes), answer("x", Answer::No)] };
        let said = |occurrence| about.answer(&row(0, 1, "request", occurrence)).unwrap().answer();
        assert_eq!((said(""), said("x"), said("y")), (Some(Answer::Yes), Some(Answer::No), Some(Answer::Yes)));
    }

    #[test]
    fn whoever_is_invited_by_another_address_answers_from_it() {
        let row = row(0, 2, "request", "");
        let says = read(FILE, &TimeZone::UTC).unwrap();
        let me = me(&mailbox(), &says, &row);
        assert_eq!(me, Party::new("Bob Berg", "post@bergs.example"));
        assert!(asks(&row, &says, &me) && said_elsewhere(&says, &me).is_none());
        // Nobody answers themselves.
        let own = MailboxRow { address: "kari@holm.example".into(), ..mailbox() };
        let not_invited = InvitationRow { receivers: Json(vec![]), ..row.clone() };
        assert!(!asks(&row, &says, &super::me(&own, &says, &not_invited)));
        assert_eq!(super::me(&mailbox(), &says, &not_invited).address, "bob@bergs.example");
    }

    #[test]
    fn only_whoever_invited_them_can_change_it() {
        // Some services send it for them, always from the same address.
        let first = InvitationRow { sender: Json(party("calendar@service.example")), ..row(0, 2, "request", "") };
        let from = |address: &str| InvitationRow { sender: Json(party(address)), ..row(1, 3, "request", "") };
        let doubtful = InvitationRow { is_trusted: false, ..from("kari@holm.example") };
        let other = InvitationRow { organizer: Some("mallory@else.example".into()), ..from("mallory@else.example") };
        for (second, can) in [
            (from("Kari@holm.example"), true),
            (from("calendar@service.example"), true),
            (from("mallory@else.example"), false),
            (doubtful, false),
            (other, false),
        ] {
            let about = About { rows: vec![first.clone(), second.clone()], answers: vec![] };
            assert_eq!(about.newest(&first).mail == second.mail, can, "{:?}", second.sender.address);
            assert_eq!(about.replaced_by(&second), if can { vec![first.mail] } else { vec![] });
        }
    }

    #[test]
    fn answers_make_sense_to_people() {
        let zone = TimeZone::get("Europe/Oslo").unwrap();
        let says = read(FILE, &zone).unwrap();
        let when = says.next("2027-01-03T00:00:00Z".parse().unwrap(), &zone);
        assert_eq!(
            in_words("Bob Berg", Answer::Yes, "See you there!", &says, &when),
            "See you there!\n\nBob Berg has accepted this invitation.\n\nThe boat\n\
             Thursday, 21 January 2027, 18:00 to 19:30 (Europe/Oslo)"
        );
        assert_eq!(subject(Answer::No, "The boat"), "Declined: The boat");
    }
}
