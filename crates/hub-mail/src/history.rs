//! What happened to conversations, by whom and why, so that nobody has to guess.
//!
//! Whoever changes conversations says who does it. What it was is found out by looking at them before and after, so that
//! nothing is written down that made no difference. All of it is in Activity as well, see [`activity`](crate::activity).

use hub_home::Doer;
use hub_protocol::{
    ai::AiChoice,
    mail::{Author, Change, Deed, Did, FolderRole, Rule},
};
use jiff::Timestamp;
use jiff_sqlx::Timestamp as SqlTimestamp;
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, PgConnection, types::Json};
use uuid::Uuid;

use crate::{
    Answered, Mail, Reader, Result,
    activity::tells,
    store::{Store, from_word},
};

/// Nobody reads more than that.
const MOST: i64 = 200;

/// Who does something, why, and which model was asked for it.
#[derive(Debug, Clone)]
pub struct By {
    author: Author,
    why: Option<String>,
    asked: Option<(AiChoice, Uuid)>,
    /// The change in Activity that it belongs to, if it is one there.
    change: Option<Uuid>,
    /// What the model was asked for, which has a line in Activity.
    line: Option<&'static str>,
    /// Whatever else comes from the same people stays where it is, and what is not possible any more is left out.
    only_these: bool,
}

/// One step, and the way back.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Turn {
    pub back: Change,
    pub again: Change,
}

/// What was done to a conversation, with everything that Activity has to know about it.
#[derive(Debug, Clone)]
pub struct Done {
    deed: Deed,
    /// For each thing that was done. Not everything can be undone.
    turns: Vec<Vec<Turn>>,
    change: Option<Uuid>,
    line: Option<&'static str>,
}

impl By {
    pub fn new(author: Author) -> Self {
        let change = match author {
            Author::Person => Some(Doer::change()),
            Author::Rule { .. } | Author::Hub | Author::Elsewhere => Some(Uuid::now_v7()),
            // What a model does belongs to what it was asked for. The assistant writes down itself what it did, and what
            // happens in To-do is in Activity from there. What the service did is no news.
            Author::Sorter | Author::Assistant | Author::ToDo | Author::Service => None,
        };
        let only_these = matches!(author, Author::Rule { .. });
        Self { author, why: None, asked: None, change, line: None, only_these }
    }

    pub fn rule(rule: &Rule) -> Self {
        Self::new(Author::Rule { id: rule.id, fits: Box::new(rule.details.fits.clone()) })
    }

    /// Somebody undoes a change in Activity, or does it again. That is no change of its own.
    pub fn undoing(is_assistant: bool, again: bool) -> Self {
        let author = if is_assistant { Author::Assistant } else { Author::Person };
        let why = if again { "Redone in Activity" } else { "Undone in Activity" };
        Self { change: None, only_these: true, ..Self::new(author).because(why) }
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
        let change = self.change.or_else(|| (self.author == Author::Sorter).then(Uuid::now_v7));
        let asked = Some((answered.by.clone(), answered.request));
        Self { asked, change, line: Some(answered.purpose), ..self }
    }

    pub fn means_only_these(&self) -> bool {
        self.only_these
    }

    pub fn is_assistant(&self) -> bool {
        self.author == Author::Assistant
    }

    pub fn did(&self, did: Vec<Did>) -> Done {
        let turns = vec![vec![]; did.len()];
        let (model, request) = self.asked.clone().unzip();
        let deed = Deed { at: Timestamp::now(), by: self.author.clone(), did, why: self.why.clone(), model, request };
        Done { deed, turns, change: self.change, line: self.line }
    }

    /// The same for what can be undone.
    fn turned(&self, did: Vec<(Did, Vec<Turn>)>) -> Done {
        let (did, turns): (Vec<Did>, Vec<Vec<Turn>>) = did.into_iter().unzip();
        Done { turns, ..self.did(did) }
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
    label_ids: Vec<Uuid>,
    /// Where most people would say that it is. There is no folder while the hub looks for where another program put it.
    role: Option<String>,
    folder: Option<String>,
    folder_id: Option<Uuid>,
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

    /// How to get from here back to `before`, after this change made a difference.
    fn turns(&self, before: &Self, change: Change) -> Vec<Turn> {
        let turn = |back: Change| vec![Turn { back, again: change }];
        let place = || before.folder_id.zip(self.folder_id).filter(|(was, is)| was != is);
        let place = || place().map(|(was, is)| Turn { back: Change::MoveTo(was), again: Change::MoveTo(is) });
        match change {
            Change::Read(on) => turn(Change::Read(!on)),
            Change::Flag(on) => turn(Change::Flag(!on)),
            Change::Move(_) | Change::MoveTo(_) => place().into_iter().collect(),
            Change::Sort(_) => from_word(&before.kind).map(|kind| turn(Change::Sort(kind))).unwrap_or_default(),
            Change::ToAnswer(on) => turn(Change::ToAnswer(!on)),
            Change::Done(on) => turn(Change::Done(!on)),
            Change::NoToDo(on) => turn(Change::NoToDo(!on)),
            Change::Snooze(_) => turn(Change::Snooze(before.snoozed_until.map(|at| at.to_jiff()))),
            Change::Remind(_) => turn(Change::Remind(before.remind_at.map(|at| at.to_jiff()))),
            Change::Label { label, on } => turn(Change::Label { label, on: !on }),
            Change::Mute(on) => {
                let muted = (self.muted != before.muted).then_some(Turn { back: Change::Mute(!on), again: change });
                muted.into_iter().chain(place()).collect()
            }
            Change::Vouch(on) => turn(Change::Vouch(!on)),
        }
    }

    /// Whether it is as this change left it.
    pub fn is_as(&self, change: Change) -> bool {
        // The database knows no more than microseconds.
        let same = |at: Option<SqlTimestamp>, other: Option<Timestamp>| {
            at.map(|at| at.to_jiff().as_microsecond()) == other.map(|at| at.as_microsecond())
        };
        match change {
            Change::Read(on) => self.unread != on,
            Change::Flag(on) => self.flagged == on,
            Change::Move(role) => self.role.as_deref().and_then(from_word) == Some(role),
            Change::MoveTo(folder) => self.folder_id == Some(folder),
            Change::Sort(kind) => from_word(&self.kind) == Some(kind),
            Change::ToAnswer(on) => self.to_answer == on,
            Change::Done(on) => self.is_done == on,
            Change::NoToDo(on) => self.is_dropped == on,
            Change::Snooze(until) => same(self.snoozed_until, until),
            Change::Remind(at) => same(self.remind_at, at),
            Change::Label { label, on } => self.label_ids.contains(&label) == on,
            Change::Mute(on) => self.muted == on,
            Change::Vouch(on) => self.is_vouched == on,
        }
    }
}

/// How these conversations are now.
pub async fn states(tx: &mut PgConnection, threads: &[Uuid]) -> Result<Vec<State>> {
    Ok(sqlx::query_as(
        "select t.id, t.unread, t.flagged, t.kind, t.to_answer, t.done_at is not null as is_done, t.dropped is not null as is_dropped,
             t.muted, t.snoozed_until, t.remind_at,
             exists (select from mails where thread = t.id and is_vouched) as is_vouched,
             array(select name from labels where id = any(t.labels) order by name) as labels, t.labels as label_ids,
             p.role, p.name as folder, p.id as folder_id, coalesce(p.is_label, false) as is_label
         from threads t left join lateral (
             select f.id, f.role, f.name, f.role is null and f.label is not null as is_label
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

async fn write_down(tx: &mut PgConnection, done: Vec<(Uuid, Done)>) -> Result<()> {
    for (thread, Done { deed, turns, change, line }) in done {
        // What a model was asked for is there in any case, and says how many it was about.
        let change = change.filter(|_| deed.by == Author::Sorter || deed.did.iter().any(tells));
        // One that was just deleted has no history.
        sqlx::query(
            "insert into deeds (thread, entry, change, turns, line, is_new)
             select $1, $2, $3, $4, $5, $3 is not null where exists (select from threads where id = $1)",
        )
        .bind(thread)
        .bind(Json(deed))
        .bind(change)
        .bind(change.map(|_| Json(turns)))
        .bind(line)
        .execute(&mut *tx)
        .await?;
    }
    Ok(())
}

/// Writes down that something was done to these conversations, whatever it looks like.
pub async fn note(tx: &mut PgConnection, threads: &[Uuid], done: &Done) -> Result<()> {
    write_down(tx, threads.iter().map(|thread| (*thread, done.clone())).collect()).await
}

/// Writes down which of these changes made a difference since `before`.
pub async fn note_changes(tx: &mut PgConnection, before: &[State], changes: &[Change], by: &By) -> Result<()> {
    compare(tx, before, by, |before, after| {
        let mut did: Vec<(Did, Vec<Turn>)> = vec![];
        for change in changes {
            // Whoever opens a mail knows that.
            let is_plain = matches!(change, Change::Read(_)) && by.author == Author::Person;
            let is_known = |new: &Did| did.iter().any(|(known, _)| known == new);
            let new = after.after(before, *change).filter(|new| !is_plain && !is_known(new));
            did.extend(new.map(|new| (new, after.turns(before, *change))));
        }
        did
    })
    .await
}

/// Writes down what was done to conversations since `before`, each with the change that does the same, if there is one.
pub async fn note_since(
    tx: &mut PgConnection,
    before: &[State],
    did: Vec<(Did, Option<Change>)>,
    by: &By,
) -> Result<()> {
    compare(tx, before, by, |before, after| {
        let turns = |change: Change| after.after(before, change).map(|_| after.turns(before, change));
        did.iter().map(|(did, change)| (did.clone(), change.and_then(turns).unwrap_or_default())).collect()
    })
    .await
}

/// Writes down what somebody did in another program since `before`.
pub async fn note_elsewhere(tx: &mut PgConnection, before: &[State]) -> Result<()> {
    compare(tx, before, &By::new(Author::Elsewhere), |before, after| {
        let changes = after.folder_id.map(Change::MoveTo).into_iter().chain([Change::Flag(after.flagged)]);
        changes.filter_map(|change| Some((after.after(before, change)?, after.turns(before, change)))).collect()
    })
    .await
}

async fn compare(
    tx: &mut PgConnection,
    before: &[State],
    by: &By,
    what: impl Fn(&State, &State) -> Vec<(Did, Vec<Turn>)>,
) -> Result<()> {
    let ids: Vec<Uuid> = before.iter().map(|state| state.id).collect();
    let after = states(tx, &ids).await?;
    let deeds = after.iter().filter_map(|after| {
        let before = before.iter().find(|before| before.id == after.id)?;
        let did = what(before, after);
        (!did.is_empty()).then(|| (after.id, by.turned(did)))
    });
    write_down(tx, deeds.collect()).await
}

impl Store {
    pub async fn note(&self, threads: &[Uuid], done: &Done) -> Result<()> {
        note(&mut *self.pool.acquire().await?, threads, done).await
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
}
