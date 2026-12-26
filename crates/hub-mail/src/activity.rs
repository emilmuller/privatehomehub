//! What was done to email, as a part of Activity: one line a day for what the person did, one for what their rules did, and
//! so on. Each conversation is a change there that somebody can undo.
//!
//! The database writes it down together with what was done, see [`history`](crate::history), so that nothing is forgotten.
//! What the assistant does is in Activity with everything else that it did.

use std::collections::{BTreeMap, HashMap, HashSet};

use futures::future::BoxFuture;
use hub_changes::{Asked, Elsewhere, Turned, Viewer};
use hub_home::{Doer, Entry};
use hub_protocol::{
    Audience,
    changes::{CHANGES, Change as Changed, ChangedThing, Field, How, Said, UndoneBy},
    mail::{Author, Change, Deed, Did, FolderRole, MAIL},
};
use jiff::{Timestamp, tz::TimeZone};
use jiff_sqlx::Timestamp as SqlTimestamp;
use sqlx::{FromRow, types::Json};
use uuid::Uuid;

use crate::{
    Mail, Reader, Result,
    history::{By, Turn, states},
    journal::key_of,
    line_of,
    store::{Store, from_word},
};

/// What was done to a conversation, and is not in Activity yet.
#[derive(FromRow)]
struct New {
    id: i64,
    thread: Uuid,
    mailbox: Uuid,
    address: String,
    change: Uuid,
    line: Option<String>,
    entry: Json<Deed>,
}

impl New {
    /// The line that it belongs to. Everything on the same day is in the same one.
    fn line(&self, person: Uuid) -> Entry {
        let part = |entry: Entry| Entry { is_part: true, ..entry };
        match &self.entry.by {
            Author::Rule { .. } => {
                Entry::hub("mail-rules", "Applied rules to new email").because("You have rules for new email in Mail")
            }
            Author::Person => {
                let doer = Doer { deed: self.change, person: Some(person), is_assistant: false, home: None };
                Entry::hub("mail-organized", "Organized email").by(Some(&doer))
            }
            // The model that was asked has begun this line.
            Author::Sorter => {
                let line = self.line.as_deref().unwrap_or("Read email");
                part(Entry::assistant(line_of(line), line))
            }
            Author::Elsewhere => part(Entry::hub(key_of(self.mailbox), format!("Synced email for {}", self.address))),
            _ => Entry::hub("mail-by-itself", "Organized email automatically"),
        }
    }
}

/// One conversation in a change.
#[derive(FromRow)]
struct Row {
    id: i64,
    change: Uuid,
    thread: Uuid,
    subject: String,
    entry: Json<Deed>,
    turns: Json<Vec<Vec<Turn>>>,
    undone_at: Option<SqlTimestamp>,
}

/// What folders and labels are called.
struct Names {
    folders: HashMap<Uuid, String>,
    labels: HashMap<Uuid, String>,
    zone: TimeZone,
}

impl Names {
    fn field(&self, Turn { back, again }: &Turn) -> Field {
        let yes = |on: bool| Some(Said::from(if on { "Yes" } else { "No" }));
        let time = |at: Option<Timestamp>| at.map(|at| Said::Time(self.zone.to_datetime(at)));
        let folder = |change: &Change| match change {
            Change::MoveTo(id) => Some(self.folders.get(id).map_or("a deleted folder", String::as_str).into()),
            Change::Move(role) => Some(role.name().into()),
            _ => None,
        };
        let (name, was, became) = match (*back, *again) {
            (Change::Read(was), Change::Read(is)) => ("Read", yes(was), yes(is)),
            (Change::Flag(was), Change::Flag(is)) => ("Flagged", yes(was), yes(is)),
            (Change::Sort(was), Change::Sort(is)) => ("Category", Some(was.name().into()), Some(is.name().into())),
            (Change::ToAnswer(was), Change::ToAnswer(is)) => ("Needs reply", yes(was), yes(is)),
            (Change::Done(was), Change::Done(is)) => ("Done", yes(was), yes(is)),
            (Change::NoToDo(was), Change::NoToDo(is)) => ("To-do", yes(!was), yes(!is)),
            (Change::Snooze(was), Change::Snooze(is)) => ("Snoozed until", time(was), time(is)),
            (Change::Remind(was), Change::Remind(is)) => ("Reminder", time(was), time(is)),
            (Change::Mute(was), Change::Mute(is)) => ("Muted", yes(was), yes(is)),
            (Change::Vouch(was), Change::Vouch(is)) => ("Marked as safe", yes(was), yes(is)),
            (_, Change::Label { label, on }) => {
                let label = Said::from(self.labels.get(&label).map_or("a deleted label", String::as_str));
                let (was, became) = if on { (None, Some(label)) } else { (Some(label), None) };
                ("Label", was, became)
            }
            (was, is) => ("Folder", folder(&was), folder(&is)),
        };
        Field { name: name.into(), was, became }
    }

    /// `None` if there is nothing that people would want to know.
    fn thing(&self, row: &Row) -> Option<ChangedThing> {
        let deed = &row.entry.0;
        let mut thing = ChangedThing::new(How::Changed, "mail", row.thread, &*row.subject);
        for (index, did) in deed.did.iter().enumerate().filter(|(_, did)| tells(did)) {
            match row.turns.get(index).filter(|turns| !turns.is_empty()) {
                Some(turns) => thing.fields.extend(turns.iter().map(|turn| self.field(turn))),
                None => {
                    let words = did.in_words(|at| self.zone.to_datetime(at).strftime("%b %-d, %H:%M").to_string());
                    thing = thing.with("Action", None, Said::from(words));
                }
            }
        }
        if thing.fields.is_empty() {
            return None;
        }
        if let Author::Rule { fits, .. } = &deed.by {
            thing = thing.with("Rule", None, Said::from(format!("Email {}", fits.in_words())));
        }
        Some(thing.with("Reason", None, deed.why.clone().map(Said::from)))
    }
}

/// Whether this belongs in Activity. The person knows what they opened, what was only read changes nothing, and what goes
/// out has a line of its own.
pub(crate) fn tells(did: &Did) -> bool {
    !matches!(
        did,
        Did::Looked | Did::Opened | Did::Drafted | Did::Sent { .. } | Did::ShowedPictures | Did::RepliedAway(_)
    )
}

impl Store {
    async fn new_in_activity(&self) -> Result<Vec<New>> {
        Ok(sqlx::query_as(
            "select d.id, d.thread, t.mailbox, b.address, d.change, d.line, d.entry
             from deeds d join threads t on t.id = d.thread join mailboxes b on b.id = t.mailbox
             where d.is_new order by d.id limit 2000",
        )
        .fetch_all(&self.pool)
        .await?)
    }

    async fn is_in_activity(&self, ids: &[i64]) -> Result<()> {
        sqlx::query("update deeds set is_new = false where id = any($1)").bind(ids).execute(&self.pool).await?;
        Ok(())
    }

    /// Everything that belongs to these changes, the first first.
    async fn changed(&self, changes: &[Uuid]) -> Result<Vec<Row>> {
        Ok(sqlx::query_as(
            "select d.id, d.change, d.thread, t.subject, d.entry, d.turns, d.undone_at
             from deeds d join threads t on t.id = d.thread
             where d.change = any($1) and ($2::uuid[] is null or t.mailbox = any($2)) order by d.id",
        )
        .bind(changes)
        .bind(&self.only)
        .fetch_all(&self.pool)
        .await?)
    }

    async fn names(&self, zone: TimeZone) -> Result<Names> {
        let folders: Vec<(Uuid, String, Option<String>)> =
            sqlx::query_as("select id, name, role from folders").fetch_all(&self.pool).await?;
        let labels: Vec<(Uuid, String)> = sqlx::query_as("select id, name from labels").fetch_all(&self.pool).await?;
        let called = |name: String, role: Option<String>| {
            role.as_deref().and_then(from_word::<FolderRole>).map_or(name, |role| role.name().into())
        };
        let folders = folders.into_iter().map(|(id, name, role)| (id, called(name, role))).collect();
        Ok(Names { folders, labels: labels.into_iter().collect(), zone })
    }

    /// Undoes what was done to one conversation, or does it again, unless something else was done to it since.
    async fn turn(&self, row: &Row, again: bool, by: &By) -> Result<bool> {
        let steps: Vec<(Change, Change)> = row
            .turns
            .iter()
            .flatten()
            .map(|turn| if again { (turn.back, turn.again) } else { (turn.again, turn.back) })
            .collect();
        let is_as_left = {
            let mut connection = self.pool.acquire().await?;
            let now = states(&mut connection, &[row.thread]).await?;
            now.first().is_some_and(|now| steps.iter().all(|(left, _)| now.is_as(*left)))
        };
        if !is_as_left {
            return Ok(false);
        }
        let mut changes: Vec<Change> = steps.into_iter().map(|(_, wanted)| wanted).collect();
        if !again {
            changes.reverse();
        }
        self.change(&[row.thread], &changes, by).await?;
        sqlx::query("update deeds set undone_at = case when $2 then null else now() end where id = $1")
            .bind(row.id)
            .bind(again)
            .execute(&self.pool)
            .await?;
        Ok(true)
    }
}

impl Mail {
    /// Lets Activity know what was done since the last time.
    pub(crate) async fn tell_activity(&self, user: Uuid) -> anyhow::Result<()> {
        let store = self.store(user).await?;
        loop {
            let new = store.new_in_activity().await?;
            if new.is_empty() {
                return Ok(());
            }
            let person = (self.0.setup.person)(user).await?;
            let mut lines: BTreeMap<String, (Entry, HashSet<Uuid>)> = BTreeMap::new();
            for one in &new {
                let line = one.line(person);
                let (entry, threads) = lines.entry(line.key.clone()).or_insert_with(|| (line, HashSet::new()));
                if !entry.deeds.contains(&one.change) {
                    entry.deeds.push(one.change);
                }
                // This line counts what came.
                if one.entry.by != Author::Elsewhere {
                    threads.insert(one.thread);
                }
            }
            for (entry, threads) in lines.into_values() {
                let entry = entry.counting(threads.len() as u64, "email", "emails");
                self.0.setup.journal.write(Some(user), entry).await;
            }
            store.is_in_activity(&new.iter().map(|one| one.id).collect::<Vec<_>>()).await?;
        }
    }

    /// Whoever looks at Activity. The assistant sees no more there than in the mail itself.
    fn viewer(viewer: Viewer) -> Reader {
        let is_assistant = Doer::now().is_some_and(|doer| doer.is_assistant);
        Reader { user: viewer.user, person: viewer.person, is_assistant }
    }

    async fn changed(&self, viewer: Viewer, ids: &[Uuid], most: usize) -> anyhow::Result<Vec<Changed>> {
        if !self.is_used_by(viewer.user) || ids.is_empty() {
            return Ok(vec![]);
        }
        let store = self.open(Self::viewer(viewer)).await?;
        let rows = store.changed(ids).await?;
        if rows.is_empty() {
            return Ok(vec![]);
        }
        let names = store.names(self.zone().await).await?;
        let me = self.0.setup.home.person(viewer.person).await?;
        let mut changes: BTreeMap<Uuid, Vec<Row>> = BTreeMap::new();
        for row in rows {
            changes.entry(row.change).or_default().push(row);
        }
        let change = |(id, rows): (Uuid, Vec<Row>)| {
            let mut things: Vec<ChangedThing> = rows.iter().filter_map(|row| names.thing(row)).collect();
            let more = things.len().saturating_sub(most);
            things.truncate(most);
            let last = rows.last()?;
            let author = &last.entry.by;
            let can_undo = rows.iter().any(|row| row.turns.iter().any(|turns| !turns.is_empty()));
            let undone = rows.iter().filter(|row| row.turns.iter().any(|turns| !turns.is_empty()));
            let undone = undone.map(|row| row.undone_at).min().flatten();
            (!things.is_empty()).then(|| Changed {
                id,
                at: last.entry.at,
                by: me.clone().filter(|_| matches!(author, Author::Person | Author::Sorter)),
                by_assistant: *author == Author::Sorter,
                home: None,
                audience: Audience::Private,
                things,
                more,
                undone: undone.map(|at| UndoneBy { by: me.clone(), at: at.to_jiff() }),
                can_undo,
            })
        };
        let mut changes: Vec<Changed> = changes.into_iter().filter_map(change).collect();
        changes.sort_by_key(|change| std::cmp::Reverse((change.at, change.id)));
        Ok(changes)
    }
}

impl Elsewhere for Mail {
    fn changes<'a>(&'a self, viewer: Viewer, asked: Asked<'a>) -> BoxFuture<'a, anyhow::Result<Vec<Changed>>> {
        Box::pin(async move {
            match asked {
                // All of them belong to a line that says what they were for.
                Asked::Newest { .. } => Ok(vec![]),
                Asked::Among(ids) => self.changed(viewer, ids, asked.things()).await,
                Asked::Whole(id) => self.changed(viewer, &[id], asked.things()).await,
            }
        })
    }

    fn turn_back(&self, viewer: Viewer, id: Uuid, again: bool) -> BoxFuture<'_, anyhow::Result<Option<Turned>>> {
        Box::pin(async move {
            if !self.is_used_by(viewer.user) {
                return Ok(None);
            }
            let reader = Self::viewer(viewer);
            let store = self.open(reader).await?;
            let mut rows = store.changed(&[id]).await?;
            rows.retain(|row| {
                row.undone_at.is_some() == again && row.turns.iter().any(|turns| !turns.is_empty())
            });
            if rows.is_empty() {
                return Ok(None);
            }
            if !again {
                rows.reverse();
            }
            let threads: Vec<Uuid> = rows.iter().map(|row| row.thread).collect();
            let mailboxes = store.mailboxes_of(&threads).await?;
            self.allow(reader, &store, &mailboxes, hub_protocol::mail::MailAccess::Organize).await?;
            let by = By::undoing(reader.is_assistant, again);
            let mut turned = Turned::default();
            for row in rows {
                match store.turn(&row, again, &by).await? {
                    true => turned.went_back += 1,
                    false => turned.stayed += 1,
                }
            }
            self.wake(&mailboxes);
            self.tell(viewer.user, MAIL);
            self.tell(viewer.user, CHANGES);
            self.notices_changed(viewer.user);
            Ok(Some(turned))
        })
    }
}
