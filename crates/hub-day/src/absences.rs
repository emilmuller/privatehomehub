//! Who cannot do what they usually do, and when: they are on a journey, stay with somebody, or are ill.
//!
//! The calendar is the only place where people say that. From there it goes into a table of its own, and whatever has to
//! know it looks there: what repeats on the page To-do, and anything that somebody or the assistant builds. The home gets
//! what everybody at home can see, and what only one person can see stays in their own database.

use std::collections::BTreeMap;

use hub_home::{Home, Tables};
use hub_live::Changed;
use hub_notice::Asked;
use hub_protocol::{
    Audience,
    calendar::{EventStatus, When},
};
use jiff::{
    Timestamp, ToSpan,
    civil::{Date, DateTime},
};
use jiff_sqlx::ToSqlx;
use uuid::Uuid;

use crate::{
    Days, Result,
    known::{Known, Plan, Somebody},
};

static TABLES: Tables = Tables::new(
    || sqlx::migrate!("migrations/absences"),
    "_absence_migrations",
    &[
        ("absences", "event", "uuid"),
        ("absences", "original", "timestamp without time zone"),
        ("absences", "person", "uuid"),
        ("absences", "kind", "text"),
        ("absences", "title", "text"),
        ("absences", "starts_on", "date"),
        ("absences", "back_on", "date"),
        ("absences", "counts", "boolean"),
    ],
);

/// So far ahead the hub looks for them, in days. People plan their chores for the next weeks, not for next year.
const AHEAD: i32 = 60;
/// What changes them. The table itself is one, because what does not count leaves somebody at home after all.
const TOPICS: [&str; 6] = ["events", "calendars", "links", "people", "plan_natures", "absences"];
/// Somebody who changes one event often changes another.
const REST: std::time::Duration = std::time::Duration::from_millis(500);
/// Each day there is one more to look at.
const AGAIN: std::time::Duration = std::time::Duration::from_secs(60 * 60);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Away,
    Unwell,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Self::Away => "away",
            Self::Unwell => "unwell",
        }
    }
}

/// The event, and which time of it.
type Source = (Uuid, Option<DateTime>);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Absence {
    pub source: Source,
    /// Nobody in particular if it says that nobody is at home.
    pub person: Option<Uuid>,
    pub kind: Kind,
    pub title: String,
    pub starts_on: Date,
    pub back_on: Date,
}

/// The first day on which somebody in this plan does nothing at home, and the first on which they can again.
pub fn days_of(plan: &Plan) -> Option<(Kind, Date, Date)> {
    let kind = match plan.nature {
        nature if nature.unwell => Kind::Unwell,
        nature if nature.away => Kind::Away,
        _ => return None,
    };
    if plan.it.status == EventStatus::Cancelled {
        return None;
    }
    let (start, end) = (
        plan.it.when.start(),
        match &plan.it.when {
            When::Days { last, .. } => last.at(23, 59, 59, 0),
            When::Times { end, .. } => *end,
        },
    );
    // Whoever is back in the evening can still take out the bins.
    if kind == Kind::Away && start.date() == end.date() {
        return None;
    }
    let next = |day: Date| day.tomorrow().unwrap_or(day);
    let (starts_on, back_on) = match kind {
        // They are ill all day, whenever somebody wrote it down.
        Kind::Unwell => (start.date(), next(end.date())),
        Kind::Away => (
            if start.hour() < 12 { start.date() } else { next(start.date()) },
            if end.hour() < 12 { end.date() } else { next(end.date()) },
        ),
    };
    (starts_on < back_on).then_some((kind, starts_on, back_on))
}

/// Whom a plan takes away from home, as far as it says so. If only one lives here, it is them.
fn who_goes(plan: &Plan, at_home: &[Uuid]) -> Vec<Uuid> {
    match at_home {
        [only] if plan.who.is_empty() => vec![*only],
        _ => plan.who.clone(),
    }
}

/// Somebody at home is away, but nobody can tell who.
pub fn is_open(known: &Known, plan: &Plan) -> bool {
    !plan.is_private() && days_of(plan).is_some() && who_goes(plan, &known.at_home()).is_empty()
}

fn at(audience: Audience, known: &Known) -> Vec<Absence> {
    let at_home = known.at_home();
    let mut found = Vec::new();
    for plan in known.plans.iter().filter(|plan| plan.seen_by() == audience) {
        let (Some(event), Some((kind, starts_on, back_on))) = (plan.it.event, days_of(plan)) else { continue };
        for person in who_goes(plan, &at_home) {
            found.push(Absence {
                source: (event, plan.it.original),
                person: Some(person),
                kind,
                title: plan.it.title.clone(),
                starts_on,
                back_on,
            });
        }
    }
    found
}

/// What everybody at home can see. When nobody is at home, that is said as well, and the children are away then even if
/// nobody thought of naming them. `off` are those that do not count.
pub fn of_the_home(known: &Known, off: &[Source]) -> Vec<Absence> {
    let mut found = at(Audience::Home, known);
    let at_home = known.at_home();
    let covers = |person: Uuid, day: Date| {
        found.iter().filter(move |one| {
            one.person == Some(person)
                && one.kind == Kind::Away
                && (one.starts_on..one.back_on).contains(&day)
                && !off.contains(&one.source)
        })
    };
    let mut empty: Vec<Absence> = Vec::new();
    let first = found.iter().map(|one| one.starts_on).min();
    let last = found.iter().map(|one| one.back_on).max();
    let mut day = first;
    while let (Some(today), Some(end)) = (day, last)
        && today < end
    {
        let tomorrow = today.tomorrow().unwrap_or(end);
        let everybody: Option<Vec<&Absence>> = at_home.iter().map(|person| covers(*person, today).next()).collect();
        // Named after the one that made it empty.
        if let Some(why) = everybody.and_then(|all| all.into_iter().max_by_key(|one| one.starts_on)) {
            match empty.last_mut().filter(|run| run.back_on == today && run.source == why.source) {
                Some(run) => run.back_on = tomorrow,
                None => empty.push(Absence { person: None, starts_on: today, back_on: tomorrow, ..why.clone() }),
            }
        }
        day = Some(tomorrow);
    }
    let come_along = |person: &&Somebody| !person.has_account && !at_home.contains(&person.id);
    let mut children = Vec::new();
    for child in known.people.iter().filter(come_along) {
        let is_named =
            |run: &&Absence| found.iter().any(|one| one.person == Some(child.id) && one.source == run.source);
        children.extend(
            empty.iter().filter(|run| !is_named(run)).map(|run| Absence { person: Some(child.id), ..run.clone() }),
        );
    }
    found.extend(empty);
    found.extend(children);
    one_each(found)
}

/// What only this person can see, and only about them.
pub fn of_one(known: &Known) -> Vec<Absence> {
    let mut found = at(Audience::Private, known);
    found.retain(|one| one.person == Some(known.me()));
    one_each(found)
}

/// Somebody can come home for a day in between, but there is one row for a person and an event.
fn one_each(all: Vec<Absence>) -> Vec<Absence> {
    let mut each: BTreeMap<_, Absence> = BTreeMap::new();
    for one in all {
        each.entry((one.source, one.person))
            .and_modify(|same| same.back_on = same.back_on.max(one.back_on))
            .or_insert(one);
    }
    each.into_values().collect()
}

pub async fn furnish(home: &Home) -> Result<()> {
    Ok(TABLES.furnish(home).await?)
}

/// The ones that somebody has turned off.
async fn off(home: &Home) -> Result<Vec<Source>> {
    let rows: Vec<(Uuid, Option<jiff_sqlx::DateTime>)> =
        sqlx::query_as("select distinct event, original from absences where not counts")
            .fetch_all(&mut *home.connection().await?)
            .await?;
    Ok(rows.into_iter().map(|(event, original)| (event, original.map(|at| at.to_jiff()))).collect())
}

/// Leaves alone what is right already, so that nobody hears of a change that is none.
async fn keep(home: &Home, all: &[Absence]) -> Result<()> {
    let mut connection = home.connection().await?;
    let mut tx = sqlx::Connection::begin(&mut *connection).await?;
    let events: Vec<Uuid> = all.iter().map(|one| one.source.0).collect();
    let originals: Vec<Option<jiff_sqlx::DateTime>> = all.iter().map(|one| one.source.1.map(ToSqlx::to_sqlx)).collect();
    let people: Vec<Option<Uuid>> = all.iter().map(|one| one.person).collect();
    let kinds: Vec<&str> = all.iter().map(|one| one.kind.name()).collect();
    let titles: Vec<&str> = all.iter().map(|one| one.title.as_str()).collect();
    let starts: Vec<jiff_sqlx::Date> = all.iter().map(|one| one.starts_on.to_sqlx()).collect();
    let backs: Vec<jiff_sqlx::Date> = all.iter().map(|one| one.back_on.to_sqlx()).collect();
    sqlx::query(
        "delete from absences a where not exists (
             select from unnest($1::uuid[], $2::timestamp[], $3::uuid[]) as n (event, original, person)
             where n.event = a.event and n.original is not distinct from a.original
               and n.person is not distinct from a.person)",
    )
    .bind(&events)
    .bind(&originals)
    .bind(&people)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "insert into absences (event, original, person, kind, title, starts_on, back_on)
         select * from unnest($1::uuid[], $2::timestamp[], $3::uuid[], $4::text[], $5::text[], $6::date[], $7::date[])
         on conflict (event, original, person) do update
         set kind = excluded.kind, title = excluded.title, starts_on = excluded.starts_on, back_on = excluded.back_on
         where (absences.kind, absences.title, absences.starts_on, absences.back_on)
            is distinct from (excluded.kind, excluded.title, excluded.starts_on, excluded.back_on)",
    )
    .bind(&events)
    .bind(&originals)
    .bind(&people)
    .bind(&kinds)
    .bind(&titles)
    .bind(&starts)
    .bind(&backs)
    .execute(&mut *tx)
    .await?;
    // Whoever joins a journey that does not count does not make it count.
    sqlx::query(
        "update absences a set counts = false where a.counts and exists (
             select from absences o where o.event = a.event and o.original is not distinct from a.original and not o.counts)",
    )
    .execute(&mut *tx)
    .await?;
    Ok(tx.commit().await?)
}

impl Days {
    /// Keeps the table in line with the calendar, for as long as the hub runs.
    pub async fn keep_absences(self) {
        let mut news = self.0.setup.live.listen_for_all();
        loop {
            if let Err(error) = self.look_for_absences().await {
                tracing::warn!("Who is away is not up to date: {error:#}");
            }
            let changed = async {
                loop {
                    match news.next().await? {
                        Changed::Topics(topics) if !TOPICS.iter().any(|topic| topics.contains(*topic)) => {}
                        _ => return Some(()),
                    }
                }
            };
            if let Ok(None) = tokio::time::timeout(AGAIN, changed).await {
                return;
            }
            tokio::time::sleep(REST).await;
        }
    }

    async fn look_for_absences(&self) -> Result<()> {
        let setup = &self.0.setup;
        let zone = match setup.home.time_zone().await? {
            Some(zone) => hub_dates::time_zone(&zone)?,
            None => jiff::tz::TimeZone::system(),
        };
        let mut is_home_done = false;
        for (user, person) in setup.vault.owners().await? {
            let asked = Asked { user, person, now: Timestamp::now(), zone: zone.clone(), clock_24: true };
            let today = asked.today();
            let known =
                self.find_out(&asked, (today.saturating_sub(1.day()), today.saturating_add(AHEAD.days()))).await?;
            // Everybody at home sees the same of what is for everybody.
            if !is_home_done {
                furnish(&setup.home).await?;
                keep(&setup.home, &of_the_home(&known, &off(&setup.home).await?)).await?;
                is_home_done = true;
            }
            if let Some(own) = setup.private_homes.open_if_there(user).await? {
                furnish(&own.home).await?;
                keep(&own.home, &of_one(&known)).await?;
            }
        }
        Ok(())
    }
}
