//! What the assistant and the hub do, also when nobody asked for it, so that everybody can see what happened, why, and
//! what left the home.
//!
//! Every part of the hub writes it down with one call, [`Journal::write`], and people see it on the page Activity together
//! with what the databases know about [`changes`](crate::changes). It is kept in the database of whoever may see it, and
//! is forgotten just as they are.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use hub_protocol::{
    activity::{Amount, Filter, InputPart, ModelRequest, Sent, State},
    ai::Made,
};
use jiff::{SignedDuration, Timestamp, tz::TimeZone};
use jiff_sqlx::{Timestamp as SqlTimestamp, ToSqlx};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::{Connection, FromRow, PgConnection, types::Json};
use tokio::time::timeout;
use tokio_util::{sync::CancellationToken, task::TaskTracker};
use uuid::Uuid;

use crate::{Doer, Home, PartOf, Preview, PrivateHomes, Result};

/// What says more than that is not read by anybody.
const MOST: usize = 40;
const MOST_DEEDS: usize = 400;
/// What [`Journal::add`] hears within this time is written down together.
const TOGETHER: Duration = Duration::from_secs(10);
/// How long the hub waits for it when it stops. By then a database that does not answer never will.
const PATIENCE: Duration = Duration::from_secs(5);

const TABLES: &str = "
    create table if not exists hub.activity (
        id           uuid primary key,
        key          text not null,
        began        timestamptz not null,
        at           timestamptz not null,
        times        integer not null default 1,
        by_assistant boolean not null,
        is_outside   boolean not null,
        deeds        uuid[] not null default '{}',
        entry        jsonb not null
    );
    create index if not exists activity_at on hub.activity (at);
    create index if not exists activity_key on hub.activity (key, at);
    comment on table hub.activity is
        'What the assistant and the hub did in the last 30 days: title, reason, sources, models, and what was sent outside of the home. What happens again and again has one row for each day. deeds are those in hub.changes that belong to it. People see it on the page Activity. The hub writes it.';
    create table if not exists hub.activity_requests (
        id       bigint generated always as identity primary key,
        activity uuid not null references hub.activity on delete cascade,
        at       timestamptz not null default now(),
        made     jsonb not null,
        input    jsonb not null,
        output   text not null,
        request  uuid
    );
    create index if not exists activity_requests_of on hub.activity_requests (activity);
    create index if not exists activity_request on hub.activity_requests (request);
    comment on table hub.activity_requests is
        'What models were asked outside of the chats with the assistant, and what they answered.';
    create table if not exists hub.taken_back (at timestamptz not null);
    comment on table hub.taken_back is
        'When somebody took something back that these people could see. Nothing in hub.activity_requests began before that and after the thing was there.';
    create table if not exists hub.forgotten (
        seen_by uuid not null default hub.writes(),
        thing   uuid not null,
        at      timestamptz not null default now(),
        primary key (seen_by, thing)
    );
    -- Until 0.4.0 was finished, only those who came first could have a thing in there.
    do $$ begin
        if exists (select from pg_index i join pg_attribute a on a.attrelid = i.indrelid and a.attname = 'seen_by'
            where i.indrelid = 'hub.forgotten'::regclass and i.indisprimary and i.indnkeyatts = 1)
        then
            alter table hub.forgotten drop constraint forgotten_pkey, add primary key (seen_by, thing);
        end if;
    end $$;
    comment on table hub.forgotten is
        'What these people should not see any more, for the last 30 days. Whoever hears that it is gone can look here whether to forget it as well.';
";

/// The clock of whoever makes a thing can be this much ahead of the one here.
const CLOCKS_DIFFER: SignedDuration = SignedDuration::from_hours(24);

/// Putting together what a model gets to read takes less than this.
const GETS_READY: SignedDuration = SignedDuration::from_mins(1);

/// Makes the tables. Whatever was going on when the hub was switched off is over.
pub(crate) async fn prepare(connection: &mut PgConnection) -> Result<()> {
    sqlx::raw_sql(TABLES).execute(&mut *connection).await?;
    sqlx::query(
        "update hub.activity set entry = entry || jsonb_build_object('state', 'failed', 'status', 'Interrupted by a \
         restart of the hub', 'next_at', null) where entry ->> 'state' = 'running'",
    )
    .execute(connection)
    .await?;
    Ok(())
}

/// Something that the assistant or the hub does. Everything but the title is only said if it is known.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    /// What happens again with the same one on the same day is a single line for people, and what it says last counts.
    #[serde(skip)]
    pub key: String,
    #[serde(skip)]
    pub by_assistant: bool,
    /// Who did it, or for whom the assistant did it. Nobody for what happens by itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub person: Option<Uuid>,
    /// What happened, such as `Backed up 214 files`.
    pub title: String,
    /// How many files, photos or whatever else it was about. What happens again on the same day adds up.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub amount: Option<Amount>,
    #[serde(default)]
    pub state: State,
    /// What went wrong, or what it waits for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    /// When it goes on by itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_at: Option<Timestamp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub models: Vec<Made>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sent: Vec<Sent>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation: Option<Uuid>,
    #[serde(skip)]
    pub deeds: Vec<Uuid>,
    #[serde(skip)]
    pub requests: Vec<(Uuid, ModelRequest)>,
    /// Only adds to what has the same key, without being something that happened by itself.
    #[serde(skip)]
    pub is_part: bool,
    /// Only said once a day, as long as it goes as it did before.
    #[serde(skip)]
    pub is_routine: bool,
}

impl Entry {
    /// Something that the hub does. `key` is the same whenever it does this, such as `backup`.
    pub fn hub(key: impl Into<String>, title: impl Into<String>) -> Self {
        Self { key: key.into(), title: title.into(), ..Self::default() }
    }

    pub fn assistant(key: impl Into<String>, title: impl Into<String>) -> Self {
        Self { by_assistant: true, ..Self::hub(key, title) }
    }

    /// Something that a person does and that changes nothing in the databases, such as sharing an album. Without a doer,
    /// the hub did it. Everybody who does the same on one day has a line of their own.
    pub fn by(self, doer: Option<&Doer>) -> Self {
        let Some(Doer { person, is_assistant, .. }) = doer else { return self };
        let who = if *is_assistant { "assistant" } else { "person" };
        let key = format!("{}:{who}:{}", self.key, person.unwrap_or_default());
        Self { key, by_assistant: self.by_assistant || *is_assistant, person: person.or(self.person), ..self }
    }

    /// Why it happened, such as `Every night at 3:00`.
    pub fn because(self, reason: impl Into<String>) -> Self {
        Self { reason: Some(reason.into()), ..self }
    }

    /// How many there were of something, such as `(3, "photo", "photos")`. Nothing is said about none.
    pub fn counting(self, number: u64, one: &str, more: &str) -> Self {
        let amount = Amount { number, one: one.into(), more: more.into() };
        Self { amount: (number > 0).then_some(amount), ..self }
    }

    /// For what the hub does again and again, such as asking for the weather. People see the first time of each day, and
    /// whenever it begins to fail or to work again, or sends something else.
    pub fn routine(self) -> Self {
        Self { is_routine: true, ..self }
    }

    /// It has begun. Write another one with the same key once it is over.
    pub fn running(self) -> Self {
        Self { state: State::Running, ..self }
    }

    pub fn waiting(self, what_for: impl Into<String>) -> Self {
        Self { state: State::Waiting, status: Some(what_for.into()), ..self }
    }

    pub fn failed(self, problem: impl Into<String>) -> Self {
        Self { state: State::Failed, status: Some(problem.into()), ..self }
    }

    /// When it goes on, or tries again.
    pub fn next(self, at: Timestamp) -> Self {
        Self { next_at: Some(at), ..self }
    }

    /// Something it looked at.
    pub fn looked_at(mut self, source: impl Into<String>) -> Self {
        self.sources.push(source.into());
        self
    }

    /// Something that left the home.
    pub fn sent(mut self, to: impl Into<String>, what: impl Into<String>) -> Self {
        self.sent.push(Sent { to: to.into(), what: what.into() });
        self
    }

    /// Adds what a model was asked for it, exactly as it was sent, and under which id people find that.
    pub fn asked(mut self, id: Uuid, request: ModelRequest) -> Self {
        self.models.push(request.made.clone());
        self.requests.push((id, request));
        self
    }

    /// Whether anything of it left the home, also if it only went to a model.
    fn is_outside(&self) -> bool {
        !self.sent.is_empty() || self.models.iter().any(|made| !made.by.at_home)
    }

    /// What people see when this happens after `earlier`.
    fn after(mut self, earlier: Self) -> Self {
        let mut sum: Vec<Made> = Vec::new();
        for made in earlier.models.into_iter().chain(std::mem::take(&mut self.models)) {
            match sum.iter_mut().find(|known| known.by == made.by) {
                None => sum.push(made),
                Some(known) => {
                    known.dollars += made.dollars;
                    known.read += made.read;
                    known.remembered += made.remembered;
                    known.written += made.written;
                    known.milliseconds += made.milliseconds;
                    known.requests = known.requests.zip(made.requests).map(|(known, more)| known + more);
                    known.instead = made.instead.or(known.instead.take());
                }
            }
        }
        let said = if self.is_part {
            Self { is_part: true, title: earlier.title, reason: earlier.reason.or(self.reason), ..self }
        } else {
            Self { reason: self.reason.or(earlier.reason), ..self }
        };
        let (state, status, next_at) = match said.is_part {
            true => (earlier.state, earlier.status, earlier.next_at),
            false => (said.state, said.status, said.next_at),
        };
        let amount = match (earlier.amount, said.amount.clone()) {
            (Some(earlier), Some(new)) if earlier.more == new.more => {
                Some(Amount { number: earlier.number + new.number, ..new })
            }
            (earlier, new) => new.or(earlier),
        };
        Self {
            amount,
            state,
            status,
            next_at,
            models: sum,
            sources: joined(earlier.sources, said.sources, MOST),
            sent: joined(earlier.sent, said.sent, MOST),
            deeds: joined(earlier.deeds, said.deeds, MOST_DEEDS),
            conversation: said.conversation.or(earlier.conversation),
            person: said.person.or(earlier.person),
            ..said
        }
    }
}

/// Each of them once, and the newest if there are too many.
fn joined<T: Clone + Eq + std::hash::Hash>(earlier: Vec<T>, new: Vec<T>, most: usize) -> Vec<T> {
    let mut seen = HashSet::new();
    let mut all: Vec<T> = earlier.into_iter().chain(new).filter(|one| seen.insert(one.clone())).collect();
    all.drain(..all.len().saturating_sub(most));
    all
}

/// An entry as people see it.
#[derive(Debug, Clone)]
pub struct Kept {
    pub id: Uuid,
    /// The first time that day.
    pub began: Timestamp,
    /// The last time.
    pub at: Timestamp,
    pub times: u32,
    pub entry: Entry,
    /// How many requests to a model are kept with it.
    pub requests: u32,
}

type RequestRow = (SqlTimestamp, Json<Made>, Json<Vec<InputPart>>, String);

fn request((at, made, input, output): RequestRow) -> ModelRequest {
    ModelRequest { at: at.to_jiff(), made: made.0, input: input.0, output }
}

#[derive(FromRow)]
struct KeptRow {
    id: Uuid,
    began: SqlTimestamp,
    at: SqlTimestamp,
    times: i32,
    by_assistant: bool,
    deeds: Vec<Uuid>,
    entry: Json<Entry>,
    requests: i64,
}

impl From<KeptRow> for Kept {
    fn from(row: KeptRow) -> Self {
        Self {
            id: row.id,
            began: row.began.to_jiff(),
            at: row.at.to_jiff(),
            times: row.times.unsigned_abs(),
            entry: Entry { by_assistant: row.by_assistant, deeds: row.deeds, ..row.entry.0 },
            requests: row.requests as u32,
        }
    }
}

/// Where every part of the hub writes down what it does. There is one, so that nothing is lost when the hub stops. Cheap
/// to clone.
#[derive(Clone)]
pub struct Journal {
    family: Home,
    private: PrivateHomes,
    /// What waits to be written down, by whom it is for and its key.
    waiting: Arc<Mutex<HashMap<(Option<Uuid>, String), Entry>>>,
    /// Everything that is being written down, or waits for it.
    tasks: TaskTracker,
    stopping: CancellationToken,
}

impl Journal {
    pub fn new(family: Home, private: PrivateHomes) -> Self {
        let (waiting, tasks, stopping) = Default::default();
        Self { family, private, waiting, tasks, stopping }
    }

    /// Writes down what happened. `owner` is the account or the group that it is about, and nobody else sees it. `None` is
    /// for everyone at home. A problem with this is no reason not to go on, so nobody hears of it.
    pub async fn write(&self, owner: Option<Uuid>, entry: Entry) {
        let (family, private) = (self.family.clone(), self.private.clone());
        self.keep(async move {
            let day = family.today().await?;
            match owner {
                None => family.write_activity(&entry, day).await,
                Some(owner) => private.open(owner).await?.home.write_activity(&entry, day).await,
            }
        })
        .await;
    }

    /// The same for whoever has the database that it is about, and not its owner.
    pub async fn write_into(&self, home: &Home, entry: Entry) {
        let (family, home) = (self.family.clone(), home.clone());
        self.keep(async move {
            let day = family.today().await?;
            home.write_activity(&entry, day).await
        })
        .await;
    }

    /// In a task of its own, because it happened, whatever the one who writes it is trying out, and also if that one is
    /// stopped before it is written down.
    async fn keep(&self, written: impl Future<Output = Result<()>> + Send + 'static) {
        let task = self.tasks.spawn(async move {
            if let Err(error) = written.await {
                tracing::error!("What happened could not be written down: {error}");
            }
        });
        // It only fails if it panics, and that is in the log.
        let _ = task.await;
    }

    /// Writes down what still waits for it. Call it when the hub stops, before the databases close.
    pub async fn finish(&self) {
        self.stopping.cancel();
        self.tasks.close();
        if timeout(PATIENCE, self.tasks.wait()).await.is_err() {
            tracing::error!("The hub stops before everything that happened is written down");
        }
    }

    /// The same for what happens many times in a row, such as looking at each of a thousand new photos. It becomes a single
    /// line after a moment.
    pub fn add(&self, owner: Option<Uuid>, entry: Entry) {
        let key = (owner, entry.key.clone());
        {
            let mut waiting = self.waiting.lock();
            let earlier = waiting.remove(&key);
            let is_first = earlier.is_none();
            // Something new among what is always the same is still new.
            let is_routine = entry.is_routine && earlier.as_ref().is_none_or(|earlier| earlier.is_routine);
            let whole = Entry { is_routine, ..entry.after(earlier.unwrap_or_default()) };
            waiting.insert(key.clone(), whole);
            if !is_first {
                return;
            }
        }
        let this = self.clone();
        self.tasks.spawn(async move {
            let _ = timeout(TOGETHER, this.stopping.cancelled()).await;
            let entry = this.waiting.lock().remove(&key);
            if let Some(entry) = entry {
                this.write(owner, entry).await;
            }
        });
    }

    /// Gives the last one with this key another title.
    pub async fn rename(&self, owner: Option<Uuid>, key: &str, title: &str) -> Result<()> {
        match self.home(owner).await? {
            Some(home) => Doer::nobody(Preview::none(home.rename_activity(key, title))).await,
            None => Ok(()),
        }
    }

    /// Everything with this key, for [`Self::bring_back`].
    pub async fn lines(&self, owner: Option<Uuid>, key: &str) -> Result<Vec<Value>> {
        let Some(home) = self.home(owner).await? else { return Ok(Vec::new()) };
        let lines = "select to_jsonb(a) - 'seen_by' from hub.activity a where key = $1";
        Ok(sqlx::query_scalar(lines).bind(key).fetch_all(&mut *home.connection().await?).await?)
    }

    /// Writes down again what was forgotten, because what it was about is restored.
    pub async fn bring_back(&self, owner: Option<Uuid>, lines: &[Value]) -> Result<()> {
        match self.home(owner).await? {
            Some(home) => Doer::nobody(Preview::none(home.bring_activity_back(lines))).await,
            None => Ok(()),
        }
    }

    /// Forgets everything with this key, because what it was about is deleted.
    pub async fn forget(&self, owner: Option<Uuid>, key: &str) -> Result<()> {
        match self.home(owner).await? {
            Some(home) => Doer::nobody(Preview::none(home.forget_activity(key))).await,
            None => Ok(()),
        }
    }

    /// Forgets what models were asked for these people since these things were there, because some of them cannot see them
    /// any more. See [`forget_requests`].
    pub async fn take_back(&self, owner: Option<Uuid>, things: &[Uuid]) -> Result<()> {
        let Some(home) = self.home(owner).await? else { return Ok(()) };
        let mut connection = home.connection().await?;
        let mut tx = connection.begin().await?;
        forget_requests(&mut tx, things).await?;
        Ok(tx.commit().await?)
    }

    /// `None` if nothing can be in it yet.
    async fn home(&self, owner: Option<Uuid>) -> Result<Option<Home>> {
        match owner {
            None => Ok(Some(self.family.clone())),
            Some(owner) => Ok(self.private.open_if_there(owner).await?.map(|private| private.home)),
        }
    }
}

impl Home {
    /// When the day began where the family lives.
    async fn today(&self) -> Result<Timestamp> {
        let zone = self.time_zone().await?.and_then(|zone| TimeZone::get(&zone).ok()).unwrap_or_else(TimeZone::system);
        let now = Timestamp::now().to_zoned_datetime(zone);
        Ok(now.start_of_day().unwrap_or(now).timestamp())
    }

    async fn write_activity(&self, entry: &Entry, since: Timestamp) -> Result<()> {
        let mut connection = self.connection().await?;
        let mut tx = connection.begin().await?;
        // Two at once would each make a line of their own.
        sqlx::query("select pg_advisory_xact_lock(hashtextextended('activity ' || $1, 0))")
            .bind(&entry.key)
            .execute(&mut *tx)
            .await?;
        let known: Option<KeptRow> = sqlx::query_as(
            "select id, began, at, times, by_assistant, deeds, entry, 0::bigint as requests from hub.activity
             where key = $1 and at >= $2 order by at desc limit 1",
        )
        .bind(&entry.key)
        .bind(since.to_sqlx())
        .fetch_optional(&mut *tx)
        .await?;
        let (id, times, whole) = match known.map(Kept::from) {
            Some(known)
                if entry.is_routine
                    && known.entry.state == entry.state
                    && entry.sent.iter().all(|sent| known.entry.sent.contains(sent)) =>
            {
                if (&known.entry.status, known.entry.next_at) != (&entry.status, entry.next_at) {
                    // Nothing new, but why it does not work and when it is tried again should be right.
                    sqlx::query(
                        "update hub.activity
                         set entry = entry || jsonb_build_object('status', $2::text, 'next_at', $3::jsonb) where id = $1",
                    )
                    .bind(known.id)
                    .bind(&entry.status)
                    .bind(Json(entry.next_at))
                    .execute(&mut *tx)
                    .await?;
                    tell(&mut tx).await?;
                    tx.commit().await?;
                }
                return Ok(());
            }
            Some(known) => {
                // Of what the hub does all the time, only the news is here, so nobody knows how often it was.
                let is_known = entry.is_part || entry.is_routine;
                let goes_on = is_known || matches!(known.entry.state, State::Running | State::Waiting);
                let times = if goes_on { known.times } else { known.times + 1 };
                (known.id, times, entry.clone().after(known.entry))
            }
            None => (Uuid::now_v7(), 1, entry.clone().after(Entry::default())),
        };
        // What people did not ask for a title of still has one.
        let whole = if whole.title.is_empty() { Entry { title: entry.title.clone(), ..whole } } else { whole };
        sqlx::query(
            "insert into hub.activity (id, key, began, at, times, by_assistant, is_outside, deeds, entry)
             values ($1, $2, now(), now(), $3, $4, $5, $6, $7)
             on conflict (id) do update set at = excluded.at, times = excluded.times, is_outside = excluded.is_outside,
                 deeds = excluded.deeds, entry = excluded.entry",
        )
        .bind(id)
        .bind(&entry.key)
        .bind(times as i32)
        .bind(whole.by_assistant)
        .bind(whole.is_outside())
        .bind(&whole.deeds)
        .bind(Json(&whole))
        .execute(&mut *tx)
        .await?;
        for (request_id, request) in &entry.requests {
            sqlx::query(
                // What began before something was taken back can still have it in it.
                "insert into hub.activity_requests (activity, at, made, input, output, request)
                 select $1, $2, $3, $4, $5, $6 where not exists (select from hub.taken_back where at > $7)",
            )
            .bind(id)
            .bind(request.at.to_sqlx())
            .bind(Json(&request.made))
            .bind(Json(&request.input))
            // PostgreSQL has no text with a zero in it.
            .bind(request.output.replace('\0', ""))
            .bind(request_id)
            .bind(began(request).to_sqlx())
            .execute(&mut *tx)
            .await?;
        }
        tell(&mut tx).await?;
        Ok(tx.commit().await?)
    }

    /// Gives it another title, because what it is about is called something else now.
    async fn rename_activity(&self, key: &str, title: &str) -> Result<()> {
        let mut connection = self.connection().await?;
        sqlx::query(
            "update hub.activity set entry = entry || jsonb_build_object('title', $2::text)
             where id = (select id from hub.activity where key = $1 order by at desc limit 1)",
        )
        .bind(key)
        .bind(title)
        .execute(&mut *connection)
        .await?;
        tell(&mut connection).await
    }

    async fn bring_activity_back(&self, lines: &[Value]) -> Result<()> {
        let mut connection = self.connection().await?;
        let back = "insert into hub.activity select r.* from jsonb_array_elements($1) line,
                jsonb_populate_record(null::hub.activity, line || jsonb_build_object('seen_by', hub.writes())) r
            on conflict (id) do nothing";
        sqlx::query(back).bind(Json(lines)).execute(&mut *connection).await?;
        tell(&mut connection).await
    }

    async fn forget_activity(&self, key: &str) -> Result<()> {
        let mut connection = self.connection().await?;
        sqlx::query("delete from hub.activity where key = $1").bind(key).execute(&mut *connection).await?;
        tell(&mut connection).await
    }

    /// The newest of what the assistant and the hub did, or what was before `before`.
    pub async fn activity(
        &self,
        before: Option<Timestamp>,
        most: usize,
        filter: Filter,
        part: Option<&PartOf>,
    ) -> Result<Vec<Kept>> {
        let by = match filter {
            Filter::People => Some("person"),
            Filter::Assistant => Some("assistant"),
            Filter::Hub => Some("hub"),
            Filter::Everything | Filter::Outside => None,
        };
        let rows: Vec<KeptRow> = sqlx::query_as(
            "select a.id, a.began, a.at, a.times, a.by_assistant, a.deeds, a.entry,
                 (select count(*) from hub.activity_requests r where r.activity = a.id) as requests
             from hub.activity a
             where ($1::timestamptz is null or a.at < $1) and ($2::text is null or $2 = case
                     when a.by_assistant then 'assistant' when a.entry ? 'person' then 'person' else 'hub' end)
               and (a.is_outside or not $3)
               and ($5::text[] is null or exists (select from unnest($5) part where starts_with(a.key, part)))
             order by a.at desc, a.id desc limit $4",
        )
        .bind(before.map(|at| at.to_sqlx()))
        .bind(by)
        .bind(filter == Filter::Outside)
        .bind(most as i64)
        .bind(part.map(|part| part.keys))
        .fetch_all(&mut *self.connection().await?)
        .await?;
        Ok(rows.into_iter().map(Kept::from).collect())
    }

    /// Those of these deeds that belong to something that the assistant did, see [`Home::activity`].
    pub async fn deeds_of_activity(&self, deeds: &[Uuid]) -> Result<Vec<Uuid>> {
        let known = "select distinct deed from hub.activity, unnest(deeds) deed where deeds && $1 and deed = any($1)";
        Ok(sqlx::query_scalar(known).bind(deeds).fetch_all(&mut *self.connection().await?).await?)
    }

    /// What models were asked for one of them, the newest first. `None` if it is not in this database.
    pub async fn requests_of_activity(&self, id: Uuid, most: usize) -> Result<Option<Vec<ModelRequest>>> {
        let mut connection = self.connection().await?;
        let is_there: bool = sqlx::query_scalar("select exists (select from hub.activity where id = $1)")
            .bind(id)
            .fetch_one(&mut *connection)
            .await?;
        if !is_there {
            return Ok(None);
        }
        let rows: Vec<RequestRow> = sqlx::query_as(
            "select at, made, input, output from hub.activity_requests where activity = $1 order by id desc limit $2",
        )
        .bind(id)
        .bind(most as i64)
        .fetch_all(&mut *connection)
        .await?;
        Ok(Some(rows.into_iter().map(request).collect()))
    }

    /// What a model was asked under this id, and what it answered. `None` if it is not in this database, or not any more.
    pub async fn request_of_activity(&self, id: Uuid) -> Result<Option<ModelRequest>> {
        let row: Option<RequestRow> =
            sqlx::query_as("select at, made, input, output from hub.activity_requests where request = $1")
                .bind(id)
                .fetch_optional(&mut *self.connection().await?)
                .await?;
        Ok(row.map(request))
    }
}

/// Forgets what models were asked since these things were there. What a model read for everybody at home has all kinds of
/// things in it, and what it said about a photo does not even name it, so nobody can tell which of the requests are about
/// one of them. What happened stays in Activity, only without the exact words.
pub(crate) async fn forget_requests(connection: &mut PgConnection, things: &[Uuid]) -> Result<()> {
    if things.is_empty() {
        return Ok(());
    }
    sqlx::query(
        "delete from hub.activity_requests where seen_by = hub.writes() and ($1::timestamptz is null or at >= $1)",
    )
    .bind(there_since(things).map(|since| since.to_sqlx()))
    .execute(&mut *connection)
    .await?;
    sqlx::query("delete from hub.taken_back where seen_by = hub.writes()").execute(&mut *connection).await?;
    sqlx::query("insert into hub.taken_back (at) values (clock_timestamp())").execute(&mut *connection).await?;
    tell(connection).await
}

/// Since when one of these can have been there, as far as their ids say so. If one of them does not, it can have been there
/// all the time.
pub fn there_since(things: &[Uuid]) -> Option<Timestamp> {
    let made: Option<Vec<Timestamp>> = things.iter().map(|id| made_at(*id)).collect();
    made?.into_iter().min()?.checked_sub(CLOCKS_DIFFER).ok()
}

/// When somebody began to put together what the model read. A request is noted down once it is answered.
fn began(request: &ModelRequest) -> Timestamp {
    let took = SignedDuration::from_millis(request.made.milliseconds.try_into().unwrap_or(i64::MAX));
    request.at.checked_sub(GETS_READY.saturating_add(took)).unwrap_or(Timestamp::MIN)
}

fn made_at(id: Uuid) -> Option<Timestamp> {
    let (seconds, nanoseconds) = id.get_timestamp()?.to_unix();
    Timestamp::new(seconds.try_into().ok()?, nanoseconds.try_into().ok()?).ok()
}

/// Lets the apps know.
async fn tell(connection: &mut PgConnection) -> Result<()> {
    let topic = hub_protocol::activity::ACTIVITY;
    sqlx::query("select hub.say(hub.writes(), $1)").bind(topic).execute(connection).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use hub_protocol::ai::AiChoice;

    use super::*;

    fn made(name: &str, dollars: f64) -> Made {
        Made { by: AiChoice { name: name.into(), ..AiChoice::default() }, dollars, ..Made::default() }
    }

    #[test]
    fn a_thing_cannot_have_been_there_before_its_id() {
        let now = Timestamp::now();
        let new = Uuid::now_v7();
        let since = there_since(&[new]).unwrap();
        assert!(since < now && now.duration_since(since) <= CLOCKS_DIFFER + SignedDuration::from_mins(1));
        // One that says nothing can have been there all the time.
        assert_eq!(there_since(&[new, Uuid::new_v4()]), None);
        assert_eq!(there_since(&[Uuid::nil()]), None);
    }

    #[test]
    fn what_happens_again_adds_up() {
        let first =
            Entry::hub("mail", "Fetched 3 emails").because("Every 5 minutes").sent("imap.example.org", "Sign-in");
        let first = Entry { models: vec![made("Small", 1.)], ..first };
        let then =
            Entry::hub("mail", "Checked for new mail").sent("imap.example.org", "Sign-in").failed("No connection");
        let then = Entry { models: vec![made("Small", 2.), made("Large", 5.)], ..then };
        let whole = then.after(first);
        assert_eq!(whole.title, "Checked for new mail");
        assert_eq!(whole.reason.as_deref(), Some("Every 5 minutes"));
        assert_eq!((whole.state, whole.status.as_deref()), (State::Failed, Some("No connection")));
        assert_eq!(whole.sent.len(), 1);
        assert_eq!(whole.models, [made("Small", 3.), made("Large", 5.)]);
    }

    #[test]
    fn how_many_there_were_adds_up() {
        let looked = |photos| Entry::hub("faces", "Looked for people in photos").counting(photos, "photo", "photos");
        let number = |entry: &Entry| entry.amount.as_ref().map(|amount| amount.number);
        let whole = looked(3).after(looked(1));
        assert_eq!(number(&whole), Some(4));
        // None is nothing to talk about, and does not take back what was said before.
        let whole = looked(0).after(whole);
        assert_eq!(number(&whole), Some(4));
        assert_eq!(number(&looked(0)), None);
    }

    #[test]
    fn everybody_has_a_line_of_their_own() {
        let shared = |doer: Option<Doer>| Entry::hub("share", "Shared the album Summer").by(doer.as_ref());
        let [anna, bob] = [Uuid::now_v7(), Uuid::now_v7()].map(Some);
        let all = [None, Some(Doer::new(anna, false)), Some(Doer::new(bob, false)), Some(Doer::new(bob, true))];
        let all = all.map(shared);
        let keys: HashSet<&str> = all.iter().map(|entry| entry.key.as_str()).collect();
        assert_eq!(keys.len(), 4);
        assert_eq!(all[1], shared(Some(Doer::new(anna, false))));
        assert_eq!(
            all.map(|entry| (entry.person, entry.by_assistant)),
            [(None, false), (anna, false), (bob, false), (bob, true)]
        );
    }

    #[test]
    fn a_part_does_not_say_what_happened() {
        let whole = Entry::assistant("chat", "Answered in “Boats”").because("You asked").running();
        let part =
            Entry { is_part: true, ..Entry::assistant("chat", "Named a chat").sent("example.org", "A question") };
        let whole = part.after(whole);
        assert_eq!((whole.title.as_str(), whole.state), ("Answered in “Boats”", State::Running));
        assert_eq!(whole.sent.len(), 1);
    }
}
