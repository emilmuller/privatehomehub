//! What happened to conversations, by whom and why, so that nobody has to guess.
//!
//! Whoever changes conversations says who does it. What it was is found out by looking at them before and after, so that
//! nothing is written down that made no difference.

use hub_protocol::{
    ai::AiChoice,
    mail::{Author, Change, Deed, Did, FolderRole, MailActivity, MailDeed, Rule},
};
use jiff::Timestamp;
use jiff_sqlx::Timestamp as SqlTimestamp;
use sqlx::{FromRow, PgConnection, types::Json};
use uuid::Uuid;

use crate::{
    Answered, Mail, Reader, Result,
    store::{Store, from_word},
};

/// Nobody reads more than that.
const MOST: i64 = 200;
/// How much of all that happened comes at once.
const PAGE: i64 = 60;

/// Who does something, why, and which model was asked for it.
#[derive(Debug, Clone)]
pub struct By {
    author: Author,
    why: Option<String>,
    asked: Option<(AiChoice, Uuid)>,
}

impl By {
    pub fn new(author: Author) -> Self {
        Self { author, why: None, asked: None }
    }

    pub fn rule(rule: &Rule) -> Self {
        Self::new(Author::Rule { id: rule.id, fits: Box::new(rule.details.fits.clone()) })
    }

    /// A model reads a conversation because somebody pressed a button for it.
    pub fn sorter_for(reader: Reader) -> Self {
        Self::new(Author::Sorter).because(match reader.is_assistant {
            true => "The assistant asked for it",
            false => "You asked for it",
        })
    }

    pub fn because(self, why: impl Into<String>) -> Self {
        Self { why: Some(why.into()).filter(|why: &String| !why.is_empty()), ..self }
    }

    pub fn asked(self, answered: &Answered) -> Self {
        Self { asked: Some((answered.by.clone(), answered.request)), ..self }
    }

    pub fn is_rule(&self) -> bool {
        matches!(self.author, Author::Rule { .. })
    }

    pub fn is_assistant(&self) -> bool {
        self.author == Author::Assistant
    }

    pub fn did(&self, did: Vec<Did>) -> Deed {
        let (model, request) = self.asked.clone().unzip();
        Deed { at: Timestamp::now(), by: self.author.clone(), did, why: self.why.clone(), model, request }
    }
}

impl From<Reader> for By {
    fn from(reader: Reader) -> Self {
        Self::new(if reader.is_assistant { Author::Assistant } else { Author::Person })
    }
}

/// What people would notice about a conversation.
#[derive(Debug, Clone, PartialEq, FromRow)]
pub struct State {
    pub id: Uuid,
    unread: bool,
    flagged: bool,
    kind: String,
    to_answer: bool,
    is_done: bool,
    is_dropped: bool,
    muted: bool,
    snoozed_until: Option<SqlTimestamp>,
    remind_at: Option<SqlTimestamp>,
    is_vouched: bool,
    labels: Vec<String>,
    /// Where most people would say that it is. There is no folder while the hub looks for where another program put it.
    role: Option<String>,
    folder: Option<String>,
    /// It is only in a folder that is a label, so the rest is still on its way here.
    is_label: bool,
}

impl State {
    fn place(&self) -> Option<Did> {
        let role = self.role.as_deref().and_then(from_word::<FolderRole>);
        self.folder.clone().filter(|_| !self.is_label).map(|name| Did::Moved { role, name })
    }

    /// Where it is, if it was elsewhere before.
    fn moved(&self, before: &Self) -> Option<Did> {
        self.place().filter(|place| !before.is_label && before.place().as_ref() != Some(place))
    }

    fn labeled(&self, before: &Self) -> Option<Did> {
        let new = self.labels.iter().find(|name| !before.labels.contains(name));
        let gone = before.labels.iter().find(|name| !self.labels.contains(name));
        let label = |name: &String, on| Did::Labeled { name: name.clone(), on };
        new.map(|name| label(name, true)).or(gone.map(|name| label(name, false)))
    }

    /// What this change did, if anything.
    fn after(&self, before: &Self, change: Change) -> Option<Did> {
        let differs = |is_other: bool, did: Did| is_other.then_some(did);
        match change {
            Change::Read(on) => differs(self.unread != before.unread, Did::MarkedRead(on)),
            Change::Flag(on) => differs(self.flagged != before.flagged, Did::Flagged(on)),
            Change::Move(_) | Change::MoveTo(_) => self.moved(before),
            Change::Sort(kind) => differs(self.kind != before.kind, Did::Sorted(kind)),
            Change::ToAnswer(on) => differs(self.to_answer != before.to_answer, Did::NeedsReply(on)),
            Change::Done(on) => differs(self.is_done != before.is_done, Did::Done(on)),
            Change::NoToDo(on) => differs(self.is_dropped != before.is_dropped, Did::NoToDo(on)),
            Change::Snooze(until) => differs(self.snoozed_until != before.snoozed_until, Did::Snoozed(until)),
            Change::Remind(at) => differs(self.remind_at != before.remind_at, Did::Reminds(at)),
            Change::Label { .. } => self.labeled(before),
            // A new mail in a silent conversation goes where the others are.
            Change::Mute(on) if self.muted == before.muted => self.moved(before).filter(|_| on),
            Change::Mute(on) => Some(Did::Muted(on)),
            Change::Vouch(on) => differs(self.is_vouched != before.is_vouched, Did::Vouched(on)),
        }
    }
}

/// How these conversations are now.
pub async fn states(tx: &mut PgConnection, threads: &[Uuid]) -> Result<Vec<State>> {
    Ok(sqlx::query_as(
        "select t.id, t.unread, t.flagged, t.kind, t.to_answer, t.done_at is not null as is_done, t.dropped is not null as is_dropped,
             t.muted, t.snoozed_until, t.remind_at,
             exists (select from mails where thread = t.id and is_vouched) as is_vouched,
             array(select name from labels where id = any(t.labels) order by name) as labels,
             p.role, p.name as folder, coalesce(p.is_label, false) as is_label
         from threads t left join lateral (
             select f.role, f.name, f.role is null and f.label is not null as is_label
             from copies c join mails m on m.id = c.mail join folders f on f.id = c.folder
             where m.thread = t.id
             order by case when f.role is null and f.label is null then 2 when f.role is null then 9
                 else array_position('{inbox,_,archive,spam,trash,sent,drafts}', f.role) end, f.name
             limit 1
         ) p on true
         where t.id = any($1)",
    )
    .bind(threads)
    .fetch_all(tx)
    .await?)
}

async fn write_down(tx: &mut PgConnection, deeds: Vec<(Uuid, Deed)>) -> Result<()> {
    if deeds.is_empty() {
        return Ok(());
    }
    let (threads, deeds): (Vec<Uuid>, Vec<Json<Deed>>) =
        deeds.into_iter().map(|(thread, deed)| (thread, Json(deed))).unzip();
    // One that was just deleted has no history.
    sqlx::query(
        "insert into deeds (thread, entry) select thread, entry from unnest($1::uuid[], $2::jsonb[]) as d (thread, entry)
         where exists (select from threads where id = thread)",
    )
    .bind(threads)
    .bind(deeds)
    .execute(tx)
    .await?;
    Ok(())
}

/// Writes down that something was done to these conversations, whatever it looks like.
pub async fn note(tx: &mut PgConnection, threads: &[Uuid], deed: &Deed) -> Result<()> {
    write_down(tx, threads.iter().map(|thread| (*thread, deed.clone())).collect()).await
}

/// Writes down which of these changes made a difference since `before`.
pub async fn note_changes(tx: &mut PgConnection, before: &[State], changes: &[Change], by: &By) -> Result<()> {
    compare(tx, before, by, |before, after| {
        let mut did: Vec<Did> = vec![];
        for change in changes {
            // Whoever opens a mail knows that.
            let is_plain = matches!(change, Change::Read(_)) && by.author == Author::Person;
            let new = after.after(before, *change).filter(|new| !is_plain && !did.contains(new));
            did.extend(new);
        }
        did
    })
    .await
}

/// Writes down what somebody did in another program since `before`.
pub async fn note_elsewhere(tx: &mut PgConnection, before: &[State]) -> Result<()> {
    compare(tx, before, &By::new(Author::Elsewhere), |before, after| {
        let flagged = after.after(before, Change::Flag(after.flagged));
        after.moved(before).into_iter().chain(flagged).collect()
    })
    .await
}

async fn compare(
    tx: &mut PgConnection,
    before: &[State],
    by: &By,
    what: impl Fn(&State, &State) -> Vec<Did>,
) -> Result<()> {
    let ids: Vec<Uuid> = before.iter().map(|state| state.id).collect();
    let after = states(tx, &ids).await?;
    let deeds = after.iter().filter_map(|after| {
        let before = before.iter().find(|before| before.id == after.id)?;
        let did = what(before, after);
        (!did.is_empty()).then(|| (after.id, by.did(did)))
    });
    write_down(tx, deeds.collect()).await
}

impl Store {
    pub async fn note(&self, threads: &[Uuid], deed: &Deed) -> Result<()> {
        note(&mut *self.pool.acquire().await?, threads, deed).await
    }

    /// Everything that happened to a conversation since the hub writes it down, the newest first.
    pub async fn history(&self, thread: Uuid) -> Result<Vec<Deed>> {
        let deeds: Vec<Json<Deed>> =
            sqlx::query_scalar("select entry from deeds where thread = $1 order by id desc limit $2")
                .bind(thread)
                .bind(MOST)
                .fetch_all(&self.pool)
                .await?;
        Ok(deeds.into_iter().map(|deed| deed.0).collect())
    }

    /// What others than the person did to all the mail, or what was before `before`.
    pub async fn activity(&self, before: Option<i64>) -> Result<MailActivity> {
        let rows: Vec<(i64, Uuid, Uuid, String, Json<Deed>)> = sqlx::query_as(
            "select d.id, t.id, t.mailbox, t.subject, d.entry from deeds d join threads t on t.id = d.thread
             where ($1::bigint is null or d.id < $1) and d.entry -> 'by' ->> 'who' <> 'person'
                 and ($2::uuid[] is null or t.mailbox = any($2))
             order by d.id desc limit $3",
        )
        .bind(before)
        .bind(&self.only)
        .bind(PAGE)
        .fetch_all(&self.pool)
        .await?;
        let next = rows.last().map(|(id, ..)| *id).filter(|_| rows.len() as i64 == PAGE);
        let deed = |(_, thread, mailbox, subject, deed): (_, _, _, _, Json<Deed>)| MailDeed {
            thread,
            mailbox,
            subject,
            deed: deed.0,
        };
        Ok(MailActivity { deeds: rows.into_iter().map(deed).collect(), next })
    }

    /// What put a conversation where it is, and the last time that a model read it by itself.
    pub async fn last_deeds(&self, thread: Uuid) -> Result<(Option<Deed>, Option<Deed>)> {
        let history = self.history(thread).await?;
        let place = {
            let mut connection = self.pool.acquire().await?;
            states(&mut connection, &[thread]).await?.first().and_then(State::place)
        };
        // Moving it back to where it was is not worth a word any more.
        let moved = history.iter().find(|deed| deed.moved_to().is_some());
        let moved = moved.filter(|deed| place.is_some_and(|place| deed.did.contains(&place))).cloned();
        let read = history.into_iter().find(|deed| deed.by == Author::Sorter && deed.model.is_some());
        Ok((moved, read))
    }

    /// The assistant had a look at a conversation. It often does so more than once for the same question.
    pub async fn note_opened(&self, thread: Uuid) -> Result<()> {
        let is_known: bool = sqlx::query_scalar(
            "select exists (select from deeds where thread = $1 and entry -> 'did' @> $2
                 and (entry ->> 'at')::timestamptz > now() - interval '1 hour')",
        )
        .bind(thread)
        .bind(Json([Did::Opened]))
        .fetch_one(&self.pool)
        .await?;
        if is_known {
            return Ok(());
        }
        self.note(&[thread], &By::new(Author::Assistant).did(vec![Did::Opened])).await
    }
}

impl Mail {
    /// What happened to a conversation, the newest first.
    pub async fn history(&self, reader: Reader, thread: Uuid) -> Result<Vec<Deed>> {
        let store = self.open(reader).await?;
        // Nobody learns more about a conversation than they can open.
        let id = store.thread(thread).await?.line.id;
        store.history(id).await
    }

    /// What the AI, the rules, the hub and other programs did to all the mail of a person.
    pub async fn activity(&self, reader: Reader, before: Option<i64>) -> Result<MailActivity> {
        if !self.is_used_by(reader.user) {
            return Ok(MailActivity::default());
        }
        self.open(reader).await?.activity(before).await
    }
}
