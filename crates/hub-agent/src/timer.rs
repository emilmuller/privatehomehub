//! What the AI does by itself: schedules, and watching things until they change.
//!
//! A schedule puts a notice into the inbox of a conversation, in the same transaction that plans the next time. So it
//! happens exactly once, also when the hub is switched off in the middle. What was missed while the hub was off
//! happens once when it is back.
//!
//! What is watched in a database is looked at as soon as the database says that something in it has changed. What the
//! AI waits for in words comes from [`happenings`](crate::happenings).

use std::{sync::Arc, time::Duration};

use anyhow::{Context, bail, ensure};
use hub_live::Listening;
use hub_protocol::ai::{AiEvent, ConversationKind, Schedule, ScheduleChange, Watch, When};
use jiff::{SignedDuration, Timestamp};
use jiff_sqlx::{Timestamp as SqlTimestamp, ToSqlx};
use sqlx::{FromRow, types::Json};
use uuid::Uuid;

use crate::{
    account::Account,
    books::{Books, NewLetter, Origin},
    clock, tools, whereabouts,
};

const MOST_SCHEDULES: i64 = 100;

/// Waking a model costs something, looking whether something changed costs almost nothing.
const SHORTEST_GAP: SignedDuration = SignedDuration::from_mins(5);

/// After this many failed looks in a row the person hears about it.
const FAILURES_TO_REPORT: i32 = 5;

pub struct NewSchedule {
    pub title: String,
    pub instructions: String,
    pub when: When,
    pub watches: Option<Watch>,
    pub private: bool,
    /// Where it gets a conversation of its own.
    pub project: Option<Uuid>,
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
    enabled: bool,
    next_at: Option<SqlTimestamp>,
    last_at: Option<SqlTimestamp>,
    failures: i32,
    problem: Option<String>,
    /// These two are only looked up for the list.
    #[sqlx(default)]
    model: Option<String>,
    #[sqlx(default)]
    dollars: Option<f64>,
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
        }
    }
}

/// All schedules, and whether their text says something private.
pub async fn list(account: &Account) -> sqlx::Result<Vec<(Schedule, bool)>> {
    let rows: Vec<Row> = sqlx::query_as(
        "select s.*, own.model, own.dollars
         from schedules s left join lateral (
             select c.model, (select coalesce(sum((e.body->'made'->>'dollars')::float8), 0) from entries e
                 where e.conversation_id = c.id and e.kind = 'ai' and e.created_at > now() - interval '30 days') as dollars
             from conversations c where c.id = s.conversation_id and c.kind = 'task'
         ) own on true
         order by s.next_at nulls last, s.id",
    )
    .fetch_all(&account.books.pool)
    .await?;
    Ok(rows.into_iter().map(|row| (row.private, row)).map(|(private, row)| (row.into(), private)).collect())
}

/// Without a conversation, the schedule gets one of its own.
pub async fn create(
    account: &Arc<Account>,
    new: NewSchedule,
    conversation: Option<Uuid>,
    model: Option<&str>,
) -> anyhow::Result<Schedule> {
    let pool = &account.books.pool;
    let time_zone = account.time_zone().await?;
    let next = first(&new.when, new.watches.is_some(), &time_zone)?;
    let count: i64 = sqlx::query_scalar("select count(*) from schedules where enabled").fetch_one(pool).await?;
    ensure!(count < MOST_SCHEDULES, "There are already {count} tasks. Delete some first");
    // What was for once and is long over.
    sqlx::query(
        "delete from schedules where not enabled and rule::jsonb ? 'once' and last_at < now() - interval '30 days'",
    )
    .execute(pool)
    .await?;
    let seen = match &new.watches {
        // What is there now is what later looks are compared with. This also shows right away if it does not work.
        Some(watch) => look(account, watch, None).await?,
        None => None,
    };
    let conversation = match conversation {
        Some(id) => id,
        None => {
            let kind = ConversationKind::Task;
            let talk = account.books.new_talk(kind, None, &new.title, model, new.project, new.private).await?;
            account.emit(AiEvent::Conversation { conversation: talk.shown.clone() });
            talk.shown.id
        }
    };
    let row: Row = sqlx::query_as(
        "insert into schedules (conversation_id, title, instructions, rule, watches, seen, time_zone, private, next_at)
         values ($1, $2, $3, $4, $5, $6, $7, $8, $9) returning *",
    )
    .bind(conversation)
    .bind(&new.title)
    .bind(&new.instructions)
    .bind(Json(&new.when))
    .bind(new.watches.as_ref().map(Json))
    .bind(seen)
    .bind(&time_zone)
    .bind(new.private)
    .bind(next.to_sqlx())
    .fetch_one(pool)
    .await?;
    account.schedules_changed();
    Ok(row.into())
}

/// `private` says that whoever changes it knows something private, which the new text may repeat.
pub async fn change(account: &Account, id: Uuid, change: ScheduleChange, private: bool) -> anyhow::Result<Schedule> {
    let pool = &account.books.pool;
    let row: Option<Row> =
        sqlx::query_as("select * from schedules where id = $1").bind(id).fetch_optional(pool).await?;
    let row = row.context("There is no such schedule")?;
    let enabled = change.enabled.unwrap_or(row.enabled);
    let when = change.when.unwrap_or(row.rule.0);
    let next = if enabled { Some(first(&when, row.watches.is_some(), &row.time_zone)?) } else { None };
    let row: Row = sqlx::query_as(
        "update schedules set title = $2, instructions = $3, rule = $4, enabled = $5, next_at = $6,
             private = private or $7, failures = 0, problem = null
         where id = $1 returning *",
    )
    .bind(id)
    .bind(change.title.unwrap_or(row.title))
    .bind(change.instructions.unwrap_or(row.instructions))
    .bind(Json(when))
    .bind(enabled)
    .bind(next.map(|next| next.to_sqlx()))
    .bind(private)
    .fetch_one(pool)
    .await?;
    account.schedules_changed();
    Ok(row.into())
}

pub async fn remove(account: &Account, id: Uuid) -> sqlx::Result<bool> {
    let done = sqlx::query("delete from schedules where id = $1").bind(id).execute(&account.books.pool).await?;
    account.schedules_changed();
    Ok(done.rows_affected() > 0)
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

/// Runs for as long as the hub does. `news` tells about changes in the databases that this account can read.
pub async fn run(account: Arc<Account>, mut news: Listening) {
    let mut whereabouts = account.hub.whereabouts.listen();
    loop {
        let wait = match fire_due(&account).await {
            Ok(wait) => wait,
            Err(error) => {
                tracing::error!("Looking for what is due failed: {error:#}");
                Duration::from_secs(60)
            }
        };
        // The clock of a computer that was asleep jumps, so never trust a long wait.
        tokio::select! {
            () = tokio::time::sleep(wait.min(Duration::from_secs(60))) => {}
            () = account.schedules_changed.notified() => {}
            changed = news.next() => {
                if changed.is_none() {
                    return; // The hub stops.
                }
                if let Err(error) = look_at_data(&account, &["home", "private"]).await {
                    tracing::error!("Looking at what is watched failed: {error:#}");
                }
            }
            Ok(()) = whereabouts.changed() => {
                if let Err(error) = look_at_data(&account, &["person"]).await {
                    tracing::error!("Looking at where people are failed: {error:#}");
                }
            }
        }
    }
}

/// Makes the schedules due that watch data which is different now.
///
/// Only those that look every few minutes, because that means as soon as possible. Whoever chose eight in the morning
/// wants to hear about it at eight. The AI may well change what it watches, so it is never woken up like this twice
/// within [`SHORTEST_GAP`], but as soon as that is over.
async fn look_at_data(account: &Account, sorts: &[&str]) -> anyhow::Result<()> {
    let pool = &account.books.pool;
    let watching: Vec<Row> = sqlx::query_as(
        "select * from schedules where enabled and rule::jsonb ? 'every_minutes' and watches::jsonb ?| $1",
    )
    .bind(sorts)
    .fetch_all(pool)
    .await?;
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
        }
    }
    Ok(())
}

/// Does everything that is due and returns how long there is nothing to do.
async fn fire_due(account: &Arc<Account>) -> anyhow::Result<Duration> {
    let due: Vec<Row> = sqlx::query_as("select * from schedules where enabled and next_at <= now() order by next_at")
        .fetch_all(&account.books.pool)
        .await?;
    // One slow web page should not hold up the rest.
    futures::future::join_all(due.into_iter().map(|row| async {
        let title = row.title.clone();
        if let Err(error) = fire(account, row).await {
            tracing::error!("The schedule “{title}” failed: {error:#}");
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
    if changed {
        // If the AI has not even seen the last one, another one adds nothing.
        sqlx::query("delete from inbox where schedule_id = $1").bind(row.id).execute(&mut *tx).await?;
        let mut text = format!("The schedule “{}” ({}) is due.", row.title, row.id);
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
        text.push_str(&format!("\n\n{}", row.instructions));
        if let (Some(watch), Some(seen)) = (person, &seen) {
            text.push_str(&format!("\n\n{}", whereabouts::say(watch, seen)));
        } else if let (Some(seen), Some(before)) = (&seen, &row.seen) {
            text.push_str(&format!(
                "\n\nWhat it watches has changed.\nBefore:\n{}\n\nNow:\n{}",
                tools::cut(before, 6000),
                tools::cut(seen, 6000)
            ));
        }
        let letter = NewLetter { schedule: Some(row.id), ..NewLetter::notice(Origin::Schedule, text, row.private) };
        Books::post(&mut tx, row.conversation_id, &letter).await?;
    }
    tx.commit().await?;
    account.emit(AiEvent::SchedulesChanged);
    if changed {
        account.nudge(row.conversation_id);
    }
    if let Some(problem) = problem.filter(|_| row.failures + 1 == FAILURES_TO_REPORT) {
        let title = format!("“{}” isn't working right now", row.title);
        account.notify(Some(row.conversation_id), &title, &problem, false).await?;
    }
    Ok(())
}

/// What the AI waits for until the hub hears of it.
struct Waits<'a> {
    /// Such as "the school writes about the trip".
    what: &'a str,
    /// Who was asked, if it is an answer.
    from: Option<&'a str>,
}

impl<'a> Waits<'a> {
    fn of(watch: &'a Watch) -> Option<Self> {
        match watch {
            Watch::Happens(what) => Some(Self { what, from: None }),
            Watch::Answer(answer) => Some(Self { what: &answer.question, from: Some(&answer.from) }),
            Watch::WebPage(_) | Watch::Home(_) | Watch::Private(_) | Watch::Person(_) => None,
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
    let mut text = match (&row.seen, from) {
        (Some(seen), Some(from)) => format!("You asked {from}: {what}\n\nThis came back:\n{seen}"),
        (Some(seen), None) => {
            format!("You are waiting for this (schedule {}): {what}\n\nIt looks as if it has happened:\n{seen}", row.id)
        }
        (None, Some(from)) if is_once => format!("You asked {from}: {what}\n\nThere is no answer yet."),
        (None, None) if is_once => format!("You were waiting for this: {what}\n\nIt has not happened until now."),
        // Nothing to tell this time.
        (None, _) => return Ok(tx.commit().await?),
    };
    if !row.instructions.trim().is_empty() {
        text.push_str(&format!("\n\n{}", row.instructions));
    }
    if is_once && row.seen.is_some() {
        text.push_str(&format!(
            "\n\nThe hub has stopped waiting. If this is not all you need, go on waiting with change_schedule and the \
             id {}.",
            row.id
        ));
    }
    let letter = NewLetter { schedule: Some(row.id), ..NewLetter::notice(Origin::Schedule, text, row.private) };
    Books::post(&mut tx, row.conversation_id, &letter).await?;
    tx.commit().await?;
    account.emit(AiEvent::SchedulesChanged);
    account.nudge(row.conversation_id);
    Ok(())
}

/// What the watched thing looks like right now. `None` if that cannot be known at the moment.
async fn look(account: &Account, watch: &Watch, before: Option<&str>) -> anyhow::Result<Option<String>> {
    let seen = match watch {
        Watch::WebPage(address) => account.hub.web.text(address).await,
        Watch::Home(query) => tools::look(&account.home, query).await,
        Watch::Private(query) => tools::look(&account.private, query).await,
        Watch::Person(watch) => return Ok(account.hub.whereabouts.look(account, watch, before).map(str::to_owned)),
        // Nothing to look at. The hub hears of it.
        Watch::Happens(_) | Watch::Answer(_) => return Ok(None),
    };
    let seen = seen.map_err(|failure| anyhow::anyhow!(failure.0))?;
    Ok(Some(seen.replace('\0', "").chars().take(200_000).collect()))
}
