//! What the AI does by itself: schedules, and watching things until they change.
//!
//! A schedule puts a notice into the inbox of a conversation, in the same transaction that plans the next time. That is
//! the conversation it was planned in, or a new one each time, see [`tasks`](crate::tasks). So it happens exactly once, also when the hub is switched off in the middle. What was missed while the hub was off
//! happens once when it is back.
//!
//! What is watched in a database is looked at as soon as the database says that something in it has changed. What the
//! AI waits for in words comes from [`happenings`](crate::happenings).

use std::{collections::HashMap, pin::pin, sync::Arc, time::Duration};

use anyhow::{Context, bail, ensure};
use hub_index::{Touch, gone, touched};
use hub_live::Changed;
use hub_postgres::trash;
use hub_protocol::{
    Audience,
    ai::{AiEvent, ConversationKind, GroupWatch, PersonWatch, Schedule, ScheduleChange, TaskRun, Watch, When},
    chats::POSITIONS,
};
use hub_words::shortened;
use jiff::{SignedDuration, Timestamp};
use jiff_sqlx::{Timestamp as SqlTimestamp, ToSqlx};
use sqlx::{FromRow, PgConnection, types::Json};
use uuid::Uuid;

use crate::{
    account::Account,
    books::{self, Books, NewLetter, Origin},
    clock,
    finds::TASKS,
    lookback,
    secrecy::Secrecy,
    show, standing,
    tasks::{self, Brief},
    tools, whereabouts, work,
};

const MOST_SCHEDULES: i64 = 100;

/// Waking a model costs something, looking whether something changed costs almost nothing.
const SHORTEST_GAP: SignedDuration = SignedDuration::from_mins(5);

/// After this many failed looks in a row the person hears about it.
const FAILURES_TO_REPORT: i32 = 5;

/// Marks a conversation that got one thing of a task from another one.
const GIVEN_AWAY: &str = "hand_over";

pub struct NewSchedule {
    pub title: String,
    pub instructions: String,
    pub when: When,
    pub watches: Option<Watch>,
    /// What its text and what it watches can tell.
    pub secrecy: Secrecy,
    /// The kinds of things that it is about.
    pub about: Vec<String>,
    /// Whether they want to see everything that it sends to someone.
    pub asks_first: bool,
    /// Who does it. The one that was chosen for tasks, if there is no name.
    pub model: Option<String>,
    /// Where it gets a conversation of its own.
    pub project: Option<Uuid>,
    /// The conversation in which it was made.
    pub asked_in: Option<Uuid>,
    /// The task that it was made for. When somebody deletes that one, this one goes as well.
    pub part_of: Option<Uuid>,
}

/// What only the AI changes about a schedule.
#[derive(Default)]
pub struct Rework {
    pub watches: Option<Watch>,
    pub about: Option<Vec<String>>,
    /// Whether there is nothing left to do.
    pub is_done: bool,
    /// What the new text can repeat.
    pub secrecy: Secrecy,
}

#[derive(FromRow)]
struct Row {
    id: Uuid,
    conversation_id: Uuid,
    title: String,
    instructions: String,
    rule: Json<When>,
    watches: Option<Json<Watch>>,
    seen: Option<String>,
    time_zone: String,
    private: bool,
    groups: Vec<Uuid>,
    enabled: bool,
    next_at: Option<SqlTimestamp>,
    last_at: Option<SqlTimestamp>,
    failures: i32,
    problem: Option<String>,
    words: String,
    about: Vec<String>,
    is_ready: bool,
    own: bool,
    asks_first: bool,
    model: Option<String>,
    part_of: Option<Uuid>,
    /// Only looked up for the list.
    #[sqlx(default)]
    dollars: Option<f64>,
}

impl Row {
    fn secrecy(&self) -> Secrecy {
        Secrecy::read(self.private, self.groups.clone())
    }

    fn brief(&self) -> Brief<'_> {
        Brief {
            task: self.id,
            talk: self.conversation_id,
            title: &self.title,
            words: &self.words,
            instructions: &self.instructions,
            model: self.model.as_deref(),
            secrecy: self.secrecy(),
            thing: None,
        }
    }
}

impl From<Row> for Schedule {
    fn from(row: Row) -> Self {
        Self {
            id: row.id,
            title: row.title,
            instructions: row.instructions,
            when: row.rule.0,
            time_zone: row.time_zone,
            watches: row.watches.map(|watches| watches.0),
            conversation: row.conversation_id,
            enabled: row.enabled,
            next_at: row.next_at.map(|at| at.to_jiff()),
            last_at: row.last_at.map(|at| at.to_jiff()),
            problem: row.problem,
            model: row.model,
            dollars: row.dollars,
            words: row.words,
            about: row.about,
            is_ready: row.is_ready,
            asks_first: row.asks_first,
            runs: Vec::new(),
            instruction: None,
        }
    }
}

/// All schedules, and who may know what is in their text. What takes care of something that comes in is not one of them,
/// see [`crate::handling`].
pub async fn list(account: &Account) -> sqlx::Result<Vec<(Schedule, Secrecy)>> {
    let rows: Vec<Row> = sqlx::query_as(
        "select s.*, (
             select sum(coalesce((e.body->'made'->>'dollars')::float8, 0))
             from conversations c left join entries e
                 on e.conversation_id = c.id and e.kind = 'ai' and e.created_at > now() - interval '30 days'
             where s.own and (c.schedule_id = s.id or c.id = s.conversation_id)
         ) as dollars
         from schedules s where s.source is null order by s.next_at nulls last, s.id",
    )
    .fetch_all(&account.books.pool)
    .await?;
    let mut runs: HashMap<Uuid, Vec<TaskRun>> = HashMap::new();
    for (task, run) in tasks::runs(&account.books).await? {
        runs.entry(task).or_default().push(run);
    }
    let instructions = standing::instructions_of(account).await?;
    let mut shown = |row: Row| {
        let secrecy = row.secrecy();
        let instruction = instructions.get(&row.part_of.unwrap_or(row.id)).copied();
        let mut schedule = Schedule { instruction, ..Schedule::from(row) };
        schedule.runs = runs.remove(&schedule.id).unwrap_or_default();
        (schedule, secrecy)
    };
    Ok(rows.into_iter().map(&mut shown).collect())
}

/// One of them, without what it did.
pub async fn one(account: &Account, id: Uuid) -> sqlx::Result<Option<Schedule>> {
    let row = sqlx::query_as::<_, Row>("select * from schedules where id = $1 and source is null").bind(id);
    let Some(row) = row.fetch_optional(&account.books.pool).await? else { return Ok(None) };
    let instruction = standing::instructions_of(account).await?.get(&row.part_of.unwrap_or(row.id)).copied();
    Ok(Some(Schedule { instruction, ..row.into() }))
}

/// Without a conversation, it is a task that does its work in one of its own each time.
pub async fn create(account: &Arc<Account>, new: NewSchedule, conversation: Option<Uuid>) -> anyhow::Result<Schedule> {
    let pool = &account.books.pool;
    let time_zone = account.time_zone().await?;
    let next = first(&new.when, new.watches.is_some(), &time_zone)?;
    let count: i64 =
        sqlx::query_scalar("select count(*) from schedules where enabled and source is null").fetch_one(pool).await?;
    ensure!(count < MOST_SCHEDULES, "There are already {count} tasks. Delete some first");
    // What was for once and is long over, unless it still stands for something.
    sqlx::query(
        "delete from schedules s where not enabled and source is null and rule::jsonb ? 'once'
             and last_at < now() - interval '30 days'
             and not exists (select from schedules where part_of = s.id)
             and not exists (select from standing where task = s.id and gone_at is null)",
    )
    .execute(pool)
    .await?;
    let seen = match &new.watches {
        // What is there now is what later looks are compared with. This also shows right away if it does not work.
        Some(watch) => look(account, watch, None).await?,
        None => None,
    };
    let own = conversation.is_none();
    let conversation = match conversation {
        Some(id) => id,
        None => {
            let kind = ConversationKind::Task;
            let talk = account.books.new_talk(kind, &new.title, None, new.project, &new.secrecy).await?;
            account.emit(AiEvent::Conversation { conversation: talk.shown.clone() });
            talk.shown.id
        }
    };
    let row: Row = sqlx::query_as(
        "insert into schedules (conversation_id, title, instructions, rule, watches, seen, time_zone, private, next_at,
             about, model, own, asks_first, groups, asked_in, part_of, from_outside)
         values ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16,
             exists (select from conversations where id = $15 and from_outside)) returning *",
    )
    .bind(conversation)
    .bind(&new.title)
    .bind(&new.instructions)
    .bind(Json(&new.when))
    .bind(new.watches.as_ref().map(Json))
    .bind(seen)
    .bind(&time_zone)
    .bind(!new.secrecy.is_open())
    .bind(next.to_sqlx())
    .bind(&new.about)
    .bind(&new.model)
    .bind(own)
    .bind(new.asks_first)
    .bind(new.secrecy.groups())
    .bind(new.asked_in)
    .bind(new.part_of)
    .fetch_one(pool)
    .await?;
    touched(TASKS, row.id, Touch::Added, Some(account.audience()));
    account.changed(TASKS, row.id);
    account.schedules_changed();
    Ok(row.into())
}

/// A task from another hub. Says whether it is new here.
///
/// It is paused until the person turns it on. The other hub may still do the same, and nobody here has read what it says,
/// so nothing happens by itself because of a file that somebody has opened.
pub async fn bring(account: &Arc<Account>, task: Schedule) -> anyhow::Result<bool> {
    let pool = &account.books.pool;
    let is_here = sqlx::query_scalar("select exists (select from schedules where id = $1)").bind(task.id);
    // What somebody has deleted here stays deleted.
    if is_here.fetch_one(pool).await? || trash::deed_of(pool, task.id).await?.is_some() {
        return Ok(false);
    }
    let watches = match task.watches {
        Some(Watch::Answer(_)) => bail!("It waits for an answer to a question from the other home"),
        Some(Watch::Person(watch)) => {
            let people = account.home.home.people().await?;
            let mut people = people.into_iter().filter(|person| person.name == watch.name);
            let Some(person) = people.next() else { bail!("{} isn't in this home", watch.name) };
            Some(Watch::Person(PersonWatch { person: person.id, ..watch }))
        }
        watches => watches,
    };
    let time_zone = account.time_zone().await?;
    first(&task.when, watches.is_some(), &time_zone)?;
    // An export says nothing about who else may know what is in it.
    let secrecy = Secrecy::Own;
    let talk = account.books.new_talk(ConversationKind::Task, &task.title, None, None, &secrecy).await?;
    sqlx::query(
        "insert into schedules (id, conversation_id, title, instructions, rule, watches, time_zone, private, enabled,
             about, own, asks_first, words)
         values ($1, $2, $3, $4, $5, $6, $7, $8, false, $9, true, $10, $11)",
    )
    .bind(task.id)
    .bind(talk.shown.id)
    .bind(&task.title)
    .bind(&task.instructions)
    .bind(Json(&task.when))
    .bind(watches.map(Json))
    .bind(&time_zone)
    .bind(!secrecy.is_open())
    .bind(&task.about)
    .bind(task.asks_first)
    .bind(&task.words)
    .execute(pool)
    .await?;
    account.emit(AiEvent::Conversation { conversation: talk.shown });
    touched(TASKS, task.id, Touch::Added, Some(account.audience()));
    account.changed(TASKS, task.id);
    account.schedules_changed();
    Ok(true)
}

pub async fn change(
    account: &Arc<Account>,
    id: Uuid,
    change: ScheduleChange,
    rework: Option<Rework>,
) -> anyhow::Result<Schedule> {
    let pool = &account.books.pool;
    let row: Option<Row> = sqlx::query_as("select * from schedules where id = $1 and source is null")
        .bind(id)
        .fetch_optional(pool)
        .await?;
    let row = row.context("There is no such schedule")?;
    let is_by_the_ai = rework.is_some();
    let rework = rework.unwrap_or_default();
    // As soon as the AI has set it up, it goes on.
    let is_set_up = is_by_the_ai && !row.is_ready;
    let enabled = !rework.is_done && change.enabled.unwrap_or(row.enabled || is_set_up);
    let secrecy = row.secrecy().and(rework.secrecy);
    let when = if rework.is_done { When::Once(Timestamp::now()) } else { change.when.unwrap_or(row.rule.0) };
    // One from another hub looks for the first time when somebody turns it on.
    let is_first_look = rework.watches.is_some() || enabled && !row.enabled && row.seen.is_none();
    let watches = rework.watches.or(row.watches.map(|watches| watches.0));
    let seen = match &watches {
        Some(watch) if is_first_look => look(account, watch, None).await?,
        _ => row.seen,
    };
    let next = if enabled { Some(first(&when, watches.is_some(), &row.time_zone)?) } else { None };
    let row: Row = sqlx::query_as(
        "update schedules set title = $2, instructions = $3, rule = $4, enabled = $5, next_at = $6,
             private = $7, groups = $15, watches = $8, seen = $9, about = $10, model = $11, is_ready = is_ready or $12,
             last_at = case when $13 then now() else last_at end,
             on_since = case when $5 and not enabled then now() else on_since end, asks_first = $14,
             failures = 0, problem = null
         where id = $1 returning *",
    )
    .bind(id)
    .bind(change.title.unwrap_or(row.title))
    .bind(change.instructions.unwrap_or(row.instructions))
    .bind(Json(when))
    .bind(enabled)
    .bind(next.map(|next| next.to_sqlx()))
    .bind(!secrecy.is_open())
    .bind(watches.map(Json))
    .bind(seen)
    .bind(rework.about.unwrap_or(row.about))
    .bind(row.model)
    .bind(is_by_the_ai)
    .bind(rework.is_done)
    .bind(change.asks_first.unwrap_or(row.asks_first))
    .bind(secrecy.groups())
    .fetch_one(pool)
    .await?;
    if row.own {
        work::call_it(account, row.conversation_id, &row.title).await;
    }
    match change.words {
        Some(words) if row.own && words.trim() != row.words => account.reword_task(id, &words).await?,
        // What goes on in a chat about other things is only a text for the AI there.
        Some(words) if !row.own && !words.trim().is_empty() => {
            let done = sqlx::query("update schedules set instructions = $2 where id = $1").bind(id).bind(words.trim());
            done.execute(pool).await?;
        }
        _ => {}
    }
    account.changed(TASKS, id);
    account.schedules_changed();
    Ok(row.into())
}

/// Chooses the model for one task, also for what takes care of something that comes in. None for the one that does all tasks
/// without their own. Whatever the task does right now goes on with it.
pub async fn set_model(account: &Arc<Account>, id: Uuid, name: Option<&str>) -> anyhow::Result<Schedule> {
    let is_known = |name| account.models().iter().any(|one| one.choice.name == name);
    ensure!(name.is_none_or(is_known), "There is no such model");
    let pool = &account.books.pool;
    let row = sqlx::query_as("update schedules set model = $2 where id = $1 and own returning *").bind(id).bind(name);
    let row: Option<Row> = row.fetch_optional(pool).await?;
    let row = row.context("There is no such schedule")?;
    let talks = "update conversations set model = $2
                 where (schedule_id = $1 or id = $3) and model is distinct from $2 returning id";
    let mut talks: Vec<Uuid> =
        sqlx::query_scalar(talks).bind(id).bind(name).bind(row.conversation_id).fetch_all(pool).await?;
    talks.sort_unstable();
    // Nobody looks at more of them than that.
    for talk in talks.into_iter().rev().take(20) {
        if let Some(talk) = account.books.talk(talk).await? {
            account.show(talk.shown);
        }
    }
    account.emit(AiEvent::SchedulesChanged);
    Ok(row.into())
}

/// Does one thing of a task in a conversation of its own.
pub async fn give_away(
    account: &Arc<Account>,
    id: Uuid,
    title: &str,
    what: &str,
    secrecy: Secrecy,
) -> anyhow::Result<()> {
    let row: Option<Row> =
        sqlx::query_as("select * from schedules where id = $1").bind(id).fetch_optional(&account.books.pool).await?;
    let row = row.context("There is no such task any more")?;
    let mut tx = account.books.pool.begin().await?;
    let brief = Brief { secrecy, ..row.brief() };
    let title = shortened(title, 100);
    let text = format!(
        "Take care of this one thing. The rest is done elsewhere.\n{what}\n\nThis note only says what it is about. How you do \
         it is up to you, and to what is said above."
    );
    let talk = tasks::begin(&mut tx, &brief, &title, &text, Some(GIVEN_AWAY)).await?;
    tx.commit().await?;
    account.emit(AiEvent::SchedulesChanged);
    Ok(tasks::begun(account, talk).await?)
}

/// Takes back that something was planned, as if it never was. What somebody deletes goes through
/// [`Account::remove_task`], so that they can restore it.
pub async fn unplan(account: &Account, id: Uuid) -> sqlx::Result<bool> {
    let title: Option<String> =
        sqlx::query_scalar("delete from schedules where id = $1 and source is null returning title")
            .bind(id)
            .fetch_optional(&account.books.pool)
            .await?;
    account.schedules_changed();
    if let Some(title) = &title {
        gone(TASKS, id, ("scheduled_task", title), Some(account.audience()));
        account.changed(TASKS, id);
    }
    Ok(title.is_some())
}

/// When it is its turn after somebody has restored it. What it missed meanwhile does not count.
pub fn next_after_a_while(when: &When, time_zone: &str) -> Timestamp {
    let now = Timestamp::now();
    clock::next(when, &clock::zone(time_zone), now).ok().flatten().unwrap_or(now)
}

/// The first time of a rule, if it is a sensible one.
fn first(when: &When, watches: bool, time_zone: &str) -> anyhow::Result<Timestamp> {
    let (zone, now) = (clock::zone(time_zone), Timestamp::now());
    let shortest = clock::shortest_gap(when, &zone, now).map_err(anyhow::Error::msg)?;
    if !watches && shortest.is_some_and(|gap| gap < SHORTEST_GAP) {
        bail!(
            "Waking you more often than every {} minutes is only possible with only_when_changed",
            SHORTEST_GAP.as_mins()
        );
    }
    clock::next(when, &zone, now).map_err(anyhow::Error::msg)?.context("This time is in the past")
}

/// Runs for as long as the hub does.
pub async fn run(account: Arc<Account>) {
    let mut news = account.news();
    let mut whereabouts = account.hub.whereabouts.listen();
    loop {
        let wait = match fire_due(&account).await {
            Ok(wait) => wait,
            Err(error) => {
                tracing::error!("Looking for what is due failed: {error:#}");
                Duration::from_secs(60)
            }
        };
        let wait = wait.min(lookback::look_back(&account).await.unwrap_or_else(|error| {
            tracing::error!("Looking back at a conversation failed: {error:#}");
            Duration::MAX
        }));
        // Everybody at home hears of each change, and usually nobody has asked for anything to be watched.
        let watched = watched(&account).await;
        if let Err(error) = &watched {
            tracing::error!("Looking for what is watched failed: {error:#}");
        }
        let is_watched = |sorts: &[&str]| match &watched {
            Ok(watched) => watched.iter().any(|sort| sorts.contains(&sort.as_str())),
            Err(_) => true,
        };
        let (data, people) = (["home", "private", "group"], ["person"]);
        let (is_data, is_people) = (is_watched(&data), is_watched(&people));
        // The clock of a computer that was asleep jumps, so never trust a long wait.
        let mut over = pin!(tokio::time::sleep(wait.min(Duration::from_secs(60))));
        // Somebody on the way or a sensor brings news every few seconds, and mostly nobody waits for it.
        loop {
            let is_due = tokio::select! {
                () = &mut over => break,
                () = account.schedules_changed.notified() => break,
                changed = news.next() => match changed {
                    None => return, // The hub stops.
                    // That is no table, and `whereabouts` says it too.
                    Some(Changed::Topics(topics)) if topics.iter().all(|topic| **topic == *POSITIONS) => continue,
                    Some(_) if !is_data => continue,
                    Some(_) => look_at_data(&account, &data).await,
                },
                Ok(()) = whereabouts.changed() => match is_people {
                    true => look_at_data(&account, &people).await,
                    false => continue,
                },
            };
            match is_due {
                Ok(true) => break,
                Ok(false) => {}
                Err(error) => tracing::error!("Looking at what is watched failed: {error:#}"),
            }
        }
    }
}

/// What the schedules watch that look every few minutes, such as `home` for everyone's data.
async fn watched(account: &Account) -> sqlx::Result<Vec<String>> {
    sqlx::query_scalar(
        "select distinct sort from schedules, jsonb_object_keys(watches::jsonb) sort
         where enabled and rule::jsonb ? 'every_minutes' and watches is not null",
    )
    .fetch_all(&account.books.pool)
    .await
}

/// Makes the schedules due that watch data which is different now, and returns whether there are any.
///
/// Only those that look every few minutes, because that means as soon as possible. Whoever chose eight in the morning
/// wants to hear about it at eight. The AI may well change what it watches, so it is never woken up like this twice
/// within [`SHORTEST_GAP`], but as soon as that is over.
async fn look_at_data(account: &Account, sorts: &[&str]) -> anyhow::Result<bool> {
    let pool = &account.books.pool;
    let watching: Vec<Row> = sqlx::query_as(
        "select * from schedules where enabled and rule::jsonb ? 'every_minutes' and watches::jsonb ?| $1",
    )
    .bind(sorts)
    .fetch_all(pool)
    .await?;
    let mut is_due = false;
    for row in watching {
        let Some(watch) = &row.watches else { continue };
        // A look that fails is counted and reported when it is due anyway.
        let Ok(Some(seen)) = look(account, &watch.0, row.seen.as_deref()).await else { continue };
        if row.seen.as_ref() != Some(&seen) {
            sqlx::query(
                "update schedules set next_at = least(next_at, greatest(now(), woke_at + make_interval(secs => $2)))
                 where id = $1 and enabled",
            )
            .bind(row.id)
            .bind(SHORTEST_GAP.as_secs_f64())
            .execute(pool)
            .await?;
            is_due = true;
        }
    }
    Ok(is_due)
}

/// Does everything that is due and returns how long there is nothing to do.
async fn fire_due(account: &Arc<Account>) -> anyhow::Result<Duration> {
    let due: Vec<Row> = sqlx::query_as("select * from schedules where enabled and next_at <= now() order by next_at")
        .fetch_all(&account.books.pool)
        .await?;
    // One slow web page should not hold up the rest.
    futures::future::join_all(due.into_iter().map(|row| async {
        let id = row.id;
        if let Err(error) = fire(account, row).await {
            tracing::error!("The schedule {id} failed: {error:#}");
        }
    }))
    .await;
    let next: Option<SqlTimestamp> =
        sqlx::query_scalar("select min(next_at) from schedules where enabled").fetch_one(&account.books.pool).await?;
    let wait = next.map(|next| next.to_jiff().duration_since(Timestamp::now()));
    Ok(wait.map_or(Duration::MAX, |wait| wait.max(SignedDuration::from_secs(1)).unsigned_abs()))
}

async fn fire(account: &Arc<Account>, row: Row) -> anyhow::Result<()> {
    let due = row.next_at.map(|at| at.to_jiff());
    let now = Timestamp::now();
    if let Some(waits) = row.watches.as_ref().and_then(|watch| Waits::of(&watch.0)) {
        return go_on(account, &row, waits).await;
    }
    let looked = match &row.watches {
        Some(watch) => Some(look(account, &watch.0, row.seen.as_deref()).await),
        None => None,
    };
    let (changed, seen, problem) = match looked {
        None => (true, None, None),
        Some(Ok(None)) => (false, row.seen.clone(), None),
        Some(Ok(Some(seen))) => (row.seen.as_ref() != Some(&seen), Some(seen), None),
        Some(Err(error)) => (false, row.seen.clone(), Some(error.to_string())),
    };
    let person = row.watches.as_ref().and_then(|watch| match &watch.0 {
        Watch::Person(person) => Some(person),
        _ => None,
    });
    let news = person.zip(seen.as_deref()).map(|(watch, now)| whereabouts::is_news(watch, row.seen.as_deref(), now));
    let (changed, is_over) = news.unwrap_or((changed, false));
    let zone = clock::zone(&row.time_zone);
    let next = clock::next(&row.rule.0, &zone, now).unwrap_or_default().filter(|_| !is_over);

    let mut tx = account.books.pool.begin().await?;
    let still_due = sqlx::query(
        "update schedules set next_at = $2, enabled = $2 is not null, last_at = now(), seen = $3, problem = $4,
             woke_at = case when $6 then now() else woke_at end,
             failures = case when $4 is null then 0 else failures + 1 end
         where id = $1 and enabled and next_at is not distinct from $5",
    )
    .bind(row.id)
    .bind(next.map(|next| next.to_sqlx()))
    .bind(&seen)
    .bind(&problem)
    .bind(row.next_at)
    .bind(changed)
    .execute(&mut *tx)
    .await?;
    if still_due.rows_affected() == 0 {
        return Ok(()); // Changed by somebody in the meantime.
    }
    let mut talk = None;
    if changed {
        let mut text = match row.own {
            true => "It is time.".to_owned(),
            false => format!("Its id is {}.", row.id),
        };
        if let Some(due) = due.filter(|due| now.duration_since(*due) > SignedDuration::from_mins(10)) {
            let why = match account.hub.era.has_lost(due) {
                true => {
                    "and the hub was restored from an older backup since. It may have been done already, so check before \
                     you do something that shouldn't happen twice."
                }
                false => "but the hub was off then.",
            };
            text.push_str(&format!(" It was planned for {}, {why}", clock::written(due, &zone)));
        }
        if next.is_none() {
            text.push_str(" This was its last time.");
        }
        if !row.own {
            text.push_str(&format!("\n\n{}", row.instructions));
        }
        if let (Some(watch), Some(seen)) = (person, &seen) {
            text.push_str(&format!("\n\n{}", whereabouts::say(watch, seen)));
        } else if let (Some(seen), Some(before)) = (&seen, &row.seen) {
            text.push_str(&format!(
                "\n\nWhat it watches has changed.\nBefore:\n{}\n\nNow:\n{}",
                tools::cut(before, 6000),
                tools::cut(seen, 6000)
            ));
        }
        talk = wake(account, &mut tx, &row, text).await?;
    }
    tx.commit().await?;
    account.emit(AiEvent::SchedulesChanged);
    if let Some(talk) = talk {
        tasks::begun(account, talk).await?;
    }
    if let Some(problem) = problem.filter(|_| row.failures + 1 == FAILURES_TO_REPORT) {
        let title = format!("“{}” isn't working right now", row.title);
        account.notify(Some(row.conversation_id), &title, &problem, false).await?;
    }
    Ok(())
}

/// Puts it into the conversation where the work goes on, and says which one that is. A task that works far too often is
/// paused instead.
async fn wake(account: &Account, tx: &mut PgConnection, row: &Row, text: String) -> anyhow::Result<Option<Uuid>> {
    if !row.own {
        // If the AI has not even seen the last one, another one adds nothing.
        sqlx::query("delete from inbox where schedule_id = $1").bind(row.id).execute(&mut *tx).await?;
        let text = show::due(&row.title, &text);
        let secrecy = row.secrecy();
        let notice = NewLetter::notice(Origin::Schedule, text, secrecy == Secrecy::Own);
        let letter = NewLetter { schedule: Some(row.id), ..notice };
        books::mark(&mut *tx, row.conversation_id, &secrecy).await?;
        Books::post(&mut *tx, row.conversation_id, &letter).await?;
        return Ok(Some(row.conversation_id));
    }
    if tasks::is_too_often(account, row.id).await? {
        let problem = "Paused because it ran unusually often. Turn it on again if that's right.";
        sqlx::query("update schedules set enabled = false, next_at = null, problem = $2 where id = $1")
            .bind(row.id)
            .bind(problem)
            .execute(&mut *tx)
            .await?;
        account.notify(Some(row.conversation_id), &format!("“{}” is paused", row.title), problem, false).await?;
        return Ok(None);
    }
    Ok(Some(tasks::begin(tx, &row.brief(), &row.title, &text, None).await?))
}

/// What the AI waits for until the hub hears of it.
struct Waits<'a> {
    /// Such as "the school writes about the trip". Nothing if it is everything new of a kind.
    what: Option<&'a str>,
    /// Who was asked, if it is an answer.
    from: Option<&'a str>,
}

impl<'a> Waits<'a> {
    fn of(watch: &'a Watch) -> Option<Self> {
        match watch {
            Watch::Happens(what) => Some(Self { what: Some(what), from: None }),
            Watch::New(_) => Some(Self { what: None, from: None }),
            Watch::Answer(answer) => Some(Self { what: Some(&answer.question), from: Some(&answer.from) }),
            Watch::WebPage(_) | Watch::Home(_) | Watch::Private(_) | Watch::Group(_) | Watch::Person(_) => None,
        }
    }
}

/// Wakes up a conversation because of what [`happenings`](crate::happenings) has written down for it, or because it has
/// waited long enough.
async fn go_on(account: &Arc<Account>, row: &Row, waits: Waits<'_>) -> anyhow::Result<()> {
    let zone = clock::zone(&row.time_zone);
    let is_once = matches!(row.rule.0, When::Once(_));
    let next = if is_once { None } else { clock::next(&row.rule.0, &zone, Timestamp::now()).unwrap_or_default() };
    let mut tx = account.books.pool.begin().await?;
    let still_due = sqlx::query(
        "update schedules set next_at = $2, enabled = $2 is not null, last_at = now(), seen = null,
             woke_at = case when seen is not null then now() else woke_at end
         where id = $1 and enabled and next_at is not distinct from $3 and seen is not distinct from $4",
    )
    .bind(row.id)
    .bind(next.map(|next| next.to_sqlx()))
    .bind(row.next_at)
    .bind(&row.seen)
    .execute(&mut *tx)
    .await?;
    if still_due.rows_affected() == 0 {
        account.schedules_changed.notify_one();
        return Ok(()); // Something else has happened in the meantime.
    }
    let Waits { what, from } = waits;
    let what = what.unwrap_or("something new");
    let mut text = match (&row.seen, from) {
        (Some(seen), None) if row.own => match row.watches.as_ref().map(|watch| &watch.0) {
            Some(Watch::New(_)) => format!("This is new:\n{seen}"),
            _ => format!("You wait for this: {what}\n\nIt looks as if it has happened:\n{seen}"),
        },
        (Some(seen), Some(from)) => format!("You asked {from}: {what}\n\nThis came back:\n{seen}"),
        (Some(seen), None) => {
            format!("You are waiting for this (schedule {}): {what}\n\nIt looks as if it has happened:\n{seen}", row.id)
        }
        (None, Some(from)) if is_once => format!("You asked {from}: {what}\n\nThere is no answer yet."),
        (None, None) if is_once => format!("You were waiting for this: {what}\n\nIt has not happened until now."),
        // Nothing to tell this time.
        (None, _) => return Ok(tx.commit().await?),
    };
    if !row.own && !row.instructions.trim().is_empty() {
        text.push_str(&format!("\n\n{}", row.instructions));
    }
    if is_once && row.seen.is_some() {
        text.push_str(&format!(
            "\n\nThe hub has stopped waiting. If this is not all you need, go on waiting with change_schedule and the \
             id {}.",
            row.id
        ));
    }
    let talk = wake(account, &mut tx, row, text).await?;
    tx.commit().await?;
    account.emit(AiEvent::SchedulesChanged);
    if let Some(talk) = talk {
        tasks::begun(account, talk).await?;
    }
    Ok(())
}

/// What the watched thing looks like right now. `None` if that cannot be known at the moment.
async fn look(account: &Account, watch: &Watch, before: Option<&str>) -> anyhow::Result<Option<String>> {
    let zone = account.time_zone().await?;
    let seen = match watch {
        Watch::WebPage(address) => {
            account.internet().await?.page(address).await.map(|page| page.text).map_err(tools::Failure::from)
        }
        Watch::Home(query) => tools::look(&account.home, query, &zone).await,
        Watch::Private(query) => tools::look(&account.private, query, &zone).await,
        Watch::Group(GroupWatch { group, query }) => {
            let there = account.space(Audience::Circle(*group)).await;
            tools::look(&there.context("This person isn't in the group any more")?, query, &zone).await
        }
        Watch::Person(watch) => return Ok(account.hub.whereabouts.look(account, watch, before).map(str::to_owned)),
        // Nothing to look at. The hub hears of it.
        Watch::Happens(_) | Watch::New(_) | Watch::Answer(_) => return Ok(None),
    };
    let seen = seen.map_err(|failure| anyhow::anyhow!(failure.0))?;
    Ok(Some(seen.replace('\0', "").chars().take(200_000).collect()))
}
