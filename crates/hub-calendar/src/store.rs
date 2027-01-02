//! The calendars and events that the same people see: the family, a person or a circle.

use std::{
    collections::{BTreeSet, HashMap, HashSet},
    sync::Arc,
};

use hub_colors::Hue;
use hub_contacts::Tie;
use hub_dates::read::KnownPerson;
use hub_home::{Crossing, ForPeople, Home, HomeConnection, Reading, Tables};
use hub_postgres::{quote_name, quote_text};
use hub_protocol::{
    Audience,
    calendar::{
        Calendar, CalendarContent, CalendarDetails, CalendarProblem, Event, EventDetails, EventStatus, Participant,
        Repeat, SeriesPart, When,
    },
};
use jiff::{
    Timestamp,
    civil::{Date, DateTime, Time},
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use sqlx::{AssertSqlSafe, Connection, PgConnection, types::Json};
use uuid::Uuid;

use crate::{CalendarError, Result, follow::Seen, suggest::Before};

/// The server relies on these. The AI can add to the tables and reshape everything else.
pub static TABLES: Tables = Tables::new(
    || sqlx::migrate!(),
    "_calendar_migrations",
    &[
        ("calendars", "id", "uuid"),
        ("calendars", "color", "text"),
        ("calendars", "icon", "text"),
        ("calendars", "people", "ARRAY"),
        ("calendars", "content", "jsonb"),
        ("calendars", "version", "bigint"),
        ("events", "id", "uuid"),
        ("events", "calendar_id", "uuid"),
        ("events", "starts", "timestamp without time zone"),
        ("events", "ends", "timestamp without time zone"),
        ("events", "time_zone", "text"),
        ("events", "end_time_zone", "text"),
        ("events", "repeat", "jsonb"),
        ("events", "skipped", "ARRAY"),
        ("events", "series_id", "uuid"),
        ("events", "original", "timestamp without time zone"),
        ("events", "location", "text"),
        ("events", "notes", "text"),
        ("events", "color", "text"),
        ("events", "icon", "text"),
        ("events", "busy", "boolean"),
        ("events", "status", "text"),
        ("events", "reminders", "ARRAY"),
        ("events", "uid", "text"),
        ("events", "file", "text"),
        ("events", "created_by", "uuid"),
        ("events", "meeting", "uuid"),
        ("events", "version", "bigint"),
        ("followed_calendars", "calendar_id", "uuid"),
        ("followed_calendars", "address", "text"),
        ("followed_calendars", "tag", "text"),
        ("followed_calendars", "modified", "text"),
        ("followed_calendars", "checked_at", "timestamp with time zone"),
        ("followed_calendars", "worked_at", "timestamp with time zone"),
        ("followed_calendars", "problem", "text"),
        ("connected_calendars", "calendar_id", "uuid"),
        ("connected_calendars", "token", "text"),
        ("connected_calendars", "worked_at", "timestamp with time zone"),
        ("connected_calendars", "problem", "text"),
        ("connected_calendars", "needs_help", "boolean"),
        ("connected_events", "calendar_id", "uuid"),
        ("connected_events", "address", "text"),
        ("connected_events", "tag", "text"),
        ("connected_events", "file", "text"),
        ("connected_events", "events", "ARRAY"),
        ("connected_events", "mark", "text"),
        ("connected_events", "problem", "text"),
        ("connected_events", "attached", "boolean"),
        ("imported_events", "calendar_id", "uuid"),
        ("imported_events", "uid", "text"),
        ("imported_events", "mark", "text"),
        ("people", "birthday", "date"),
        ("links", "from_id", "uuid"),
        ("links", "relation", "text"),
        ("links", "to_id", "uuid"),
        ("links", "attributes", "jsonb"),
    ],
)
.for_people(&[
    ForPeople { table: "events", title: "Events", about: "What is in your calendars", kind: "event" },
    ForPeople { table: "calendars", title: "Calendars", about: "Your calendars, with their colors", kind: "calendar" },
]);

#[derive(Clone)]
pub struct Store {
    pub(crate) home: Home,
    pub audience: Audience,
}

/// An event as it is stored. Exceptions of a series are rows of their own.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Row {
    pub id: Uuid,
    pub title: String,
    pub calendar_id: Uuid,
    pub starts: DateTime,
    pub ends: DateTime,
    pub time_zone: Option<String>,
    pub end_time_zone: Option<String>,
    pub repeat: Option<Repeat>,
    pub skipped: Vec<DateTime>,
    pub series_id: Option<Uuid>,
    pub original: Option<DateTime>,
    pub location: String,
    pub notes: String,
    pub color: Option<String>,
    pub icon: Option<String>,
    pub busy: bool,
    pub status: EventStatus,
    pub reminders: Vec<i32>,
    pub uid: Option<String>,
    /// What a calendar program that added this calls it.
    pub file: Option<String>,
    pub created_by: Option<Uuid>,
    pub version: i64,
    pub updated_at: Timestamp,
    pub people: Vec<Participant>,
    pub meeting: Option<Uuid>,
}

impl Row {
    pub fn new(details: EventDetails, created_by: Option<Uuid>) -> Self {
        let mut row = Self {
            id: Uuid::now_v7(),
            title: String::new(),
            calendar_id: details.calendar,
            starts: DateTime::default(),
            ends: DateTime::default(),
            time_zone: None,
            end_time_zone: None,
            repeat: None,
            skipped: vec![],
            series_id: None,
            original: None,
            location: String::new(),
            notes: String::new(),
            color: None,
            icon: None,
            busy: true,
            status: EventStatus::Confirmed,
            reminders: vec![],
            uid: None,
            file: None,
            created_by,
            version: 1,
            updated_at: Timestamp::now(),
            people: vec![],
            meeting: None,
        };
        row.set(details);
        row
    }

    /// Takes over everything people can change. The history and the place in a series stay.
    pub fn set(&mut self, details: EventDetails) {
        self.set_when(details.when);
        self.calendar_id = details.calendar;
        self.title = details.title;
        self.repeat = details.repeat;
        self.location = details.location;
        self.notes = details.notes;
        self.color = details.color;
        self.icon = details.icon;
        self.busy = details.busy;
        self.status = details.status;
        self.reminders = details.reminders;
        self.people = details.people;
        self.meeting = details.meeting;
    }

    pub fn set_when(&mut self, when: When) {
        self.starts = when.start();
        (self.ends, self.time_zone, self.end_time_zone) = match when {
            When::Days { last, .. } => (last.to_datetime(Time::midnight()), None, None),
            When::Times { end, time_zone, end_time_zone, .. } => (end, Some(time_zone), end_time_zone),
        };
    }

    pub fn when(&self) -> When {
        match &self.time_zone {
            None => When::Days { first: self.starts.date(), last: self.ends.date() },
            Some(time_zone) => When::Times {
                start: self.starts,
                end: self.ends,
                time_zone: time_zone.clone(),
                end_time_zone: self.end_time_zone.clone(),
            },
        }
    }

    pub fn details(&self) -> EventDetails {
        EventDetails {
            calendar: self.calendar_id,
            title: self.title.clone(),
            when: self.when(),
            repeat: self.repeat.clone(),
            location: self.location.clone(),
            notes: self.notes.clone(),
            color: self.color.clone(),
            icon: self.icon.clone(),
            busy: self.busy,
            status: self.status,
            reminders: self.reminders.clone(),
            people: self.people.clone(),
            guests: None,
            meeting: self.meeting,
        }
    }

    pub fn event(&self) -> Event {
        let when = self.when();
        Event {
            id: self.id,
            version: self.version,
            series: self.series_id.zip(self.original).map(|(event, original)| SeriesPart { event, original }),
            created_by: self.created_by,
            updated_at: self.updated_at,
            repeats: self.repeat.as_ref().map(|repeat| hub_dates::describe(&when, repeat)),
            details: self.details(),
        }
    }
}

/// Reads whole events at once, so that the links do not need questions of their own.
const EVENT: &str = "select e.id, to_jsonb(e) || jsonb_build_object(
        'title', n.name,
        'updated_at', n.updated_at,
        'people', coalesce((
            select jsonb_agg(jsonb_build_object('person', l.from_id, 'reply', coalesce(l.attributes->>'reply', 'waiting'))
                order by l.created_at, l.id)
            from links l join people p on p.id = l.from_id
            where l.to_id = e.id and l.relation = 'attends' and p.at_home), '[]'))
    from events e join entities n on n.id = e.id";

const CALENDAR: &str = "select c.id, to_jsonb(c) || jsonb_build_object('name', n.name)
    from calendars c join entities n on n.id = c.id";

#[derive(Deserialize)]
struct CalendarRow {
    id: Uuid,
    name: String,
    #[serde(default)]
    description: String,
    color: String,
    icon: Option<String>,
    #[serde(default)]
    people: Vec<Uuid>,
    content: CalendarContent,
    version: i64,
}

/// One row of a view behind a live calendar.
#[derive(Debug, Clone, Deserialize)]
pub struct LiveDay {
    pub id: Option<Uuid>,
    pub title: String,
    pub day: Date,
    #[serde(default)]
    pub yearly: bool,
    #[serde(default)]
    pub icon: Option<String>,
}

/// Rows the AI wrote in a way nobody can read are left out, but not without a word.
fn readable<T: DeserializeOwned>(rows: Vec<(Uuid, Json<Value>)>) -> Vec<T> {
    let read = rows.into_iter().filter_map(|(id, row)| match serde_json::from_value(row.0) {
        Ok(row) => Some(row),
        Err(error) => {
            tracing::warn!("Calendar entry {id} cannot be read: {error}");
            None
        }
    });
    read.collect()
}

impl Store {
    pub fn new(home: Home, audience: Audience) -> Self {
        Self { home, audience }
    }

    /// Whose calendars these are.
    pub fn home(&self) -> &Home {
        &self.home
    }

    pub async fn connection(&self) -> Result<HomeConnection> {
        Ok(self.home.connection().await?)
    }

    /// The country the home is in, if the hub knows that.
    pub async fn country(&self) -> Result<Option<String>> {
        Ok(self.home.location().await?.and_then(|location| location.country))
    }

    /// Whether there is a view with this name.
    pub async fn has_view(&self, name: &str) -> Result<bool> {
        let there = self.home.with(&[name]).await?;
        let found = sqlx::query_scalar("select to_regclass($1) is not null").bind(quote_name(name));
        Ok(found.fetch_one(&mut *there.connection().await?).await?)
    }

    pub async fn add_first_calendars(&self) -> Result<()> {
        let calendar = |name: &str, color: Hue, icon: Option<&str>, content| CalendarDetails {
            name: name.into(),
            description: String::new(),
            color: color.hex().into(),
            icon: icon.map(Into::into),
            people: vec![],
            content,
        };
        match self.audience {
            Audience::Home => {
                let birthdays = CalendarContent::Live { view: "calendar_birthdays".into() };
                self.add_calendar(calendar("Family", Hue::Blue, None, CalendarContent::Events)).await?;
                self.add_calendar(calendar("Birthdays", Hue::Pink, Some("🎂"), birthdays)).await?;
                let holidays = CalendarContent::Holidays { country: None, region: None, kind: None };
                self.add_calendar(calendar("Holidays", Hue::Red, Some("🎉"), holidays)).await?;
            }
            Audience::Private => {
                self.add_calendar(calendar("Personal", Hue::Purple, None, CalendarContent::Events)).await?;
            }
            // Somebody puts one here when they need it.
            Audience::Circle(_) => {}
        }
        Ok(())
    }

    fn calendar_from(&self, row: CalendarRow) -> Calendar {
        Calendar {
            id: row.id,
            audience: self.audience,
            version: row.version,
            to_add: None,
            details: CalendarDetails {
                name: row.name,
                description: row.description,
                color: row.color,
                icon: row.icon,
                people: row.people,
                content: row.content,
            },
        }
    }

    pub async fn calendars(&self) -> Result<Vec<Calendar>> {
        let read = async {
            let rows = sqlx::query_as(AssertSqlSafe(format!("{CALENDAR} order by n.created_at, c.id")))
                .fetch_all(&mut *self.connection().await?)
                .await?;
            Ok(readable(rows).into_iter().map(|row| self.calendar_from(row)).collect())
        };
        self.home.once("calendars", read).await.map(Arc::unwrap_or_clone)
    }

    /// Who has added these events.
    pub async fn added_by(&self, events: &[Uuid]) -> Result<Vec<(Uuid, Uuid)>> {
        let query = "select id, created_by from events where id = any($1) and created_by is not null";
        Ok(sqlx::query_as(query).bind(events).fetch_all(&mut *self.connection().await?).await?)
    }

    pub async fn calendar(&self, id: Uuid) -> Result<Option<Calendar>> {
        let row: Option<(Uuid, Json<Value>)> = sqlx::query_as(AssertSqlSafe(format!("{CALENDAR} where c.id = $1")))
            .bind(id)
            .fetch_optional(&mut *self.connection().await?)
            .await?;
        Ok(readable(row.into_iter().collect()).into_iter().next().map(|row| self.calendar_from(row)))
    }

    /// The calendars that fill themselves and were offered here already, and what they are called.
    pub async fn offered(&self) -> Result<HashMap<String, Option<String>>> {
        let offered: Vec<(String, Option<String>)> = sqlx::query_as("select provider, name from offered_calendars")
            .fetch_all(&mut *self.connection().await?)
            .await?;
        Ok(offered.into_iter().collect())
    }

    /// Whether a calendar that fills itself has not been offered here before. One that is there already takes over a new
    /// name of what fills it, unless somebody has called it something else.
    pub async fn is_first_offer(&self, by: &str, name: &str) -> Result<bool> {
        let mut connection = self.connection().await?;
        let mut tx = connection.begin().await?;
        let query = "insert into offered_calendars (provider, name) values ($1, $2)
            on conflict (seen_by, provider) do update set name = excluded.name
            where offered_calendars.name is distinct from excluded.name
            returning old.provider is null, old.name";
        let changed: Option<(bool, Option<String>)> =
            sqlx::query_as(query).bind(by).bind(name).fetch_optional(&mut *tx).await?;
        if let Some((false, Some(before))) = &changed {
            let query = "with renamed as (
                    update entities e set name = $2, updated_at = now() from calendars c
                    where e.id = c.id and e.name = $3 and c.content ->> 'by' = $1 returning e.id
                ) update calendars set version = version + 1 where id in (select id from renamed)";
            sqlx::query(query).bind(by).bind(name).bind(before).execute(&mut *tx).await?;
        }
        tx.commit().await?;
        Ok(changed.is_some_and(|(is_first, _)| is_first))
    }

    pub async fn add_calendar(&self, details: CalendarDetails) -> Result<Calendar> {
        self.add_calendar_as(Uuid::now_v7(), details).await
    }

    /// For one that was somewhere else before.
    pub async fn add_calendar_as(&self, id: Uuid, details: CalendarDetails) -> Result<Calendar> {
        let mut connection = self.connection().await?;
        let mut tx = connection.begin().await?;
        add_entity(&mut tx, id, "calendar", &details.name).await?;
        sqlx::query(
            "insert into calendars (id, description, color, icon, content, people) values ($1, $2, $3, $4, $5, $6)",
        )
        .bind(id)
        .bind(&details.description)
        .bind(&details.color)
        .bind(&details.icon)
        .bind(Json(&details.content))
        .bind(&details.people)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        // Somebody may have been looking at their calendars, and this one is offered to them.
        Reading::forget();
        Ok(Calendar { id, audience: self.audience, version: 1, to_add: None, details })
    }

    pub async fn change_calendar(&self, id: Uuid, version: i64, details: CalendarDetails) -> Result<Calendar> {
        let mut connection = self.connection().await?;
        let mut tx = connection.begin().await?;
        let changed = sqlx::query(
            "update calendars set description = $3, color = $4, icon = $5, content = $6, people = $7
             where id = $1 and version = $2",
        )
        .bind(id)
        .bind(version)
        .bind(&details.description)
        .bind(&details.color)
        .bind(&details.icon)
        .bind(Json(&details.content))
        .bind(&details.people)
        .execute(&mut *tx)
        .await?;
        if changed.rows_affected() == 0 {
            return Err(CalendarError::Conflict);
        }
        rename(&mut tx, id, &details.name).await?;
        tx.commit().await?;
        Ok(Calendar { id, audience: self.audience, version: version + 1, to_add: None, details })
    }

    /// Deletes a calendar with all its events.
    pub async fn delete_calendar(&self, id: Uuid) -> Result<()> {
        sqlx::query("delete from calendars where id = $1").bind(id).execute(&mut *self.connection().await?).await?;
        Ok(())
    }

    /// Deletes a calendar that another home doesn't share any more. It leaves nothing here, not even among the last changes,
    /// because nobody can get back what is no longer theirs to see.
    pub async fn forget_calendar(&self, id: Uuid) -> Result<()> {
        let mut connection = self.connection().await?;
        let mut tx = connection.begin().await?;
        // The other home can have deleted some of its events before.
        let mut gone: Vec<Uuid> = sqlx::query_scalar(
            "select id from events where calendar_id = $1
             union
             select (coalesce(was, became) ->> 'id')::uuid from hub.changes
             where seen_by = hub.writes() and tab = 'events' and $1::text in (was ->> 'calendar_id', became ->> 'calendar_id')",
        )
        .bind(id)
        .fetch_all(&mut *tx)
        .await?;
        gone.push(id);
        sqlx::query("delete from calendars where id = $1").bind(id).execute(&mut *tx).await?;
        hub_home::forget_about(&mut tx, &gone).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Events of some calendars that can happen between two days: the ones that do, and all that repeat.
    pub async fn events_between(&self, calendars: &[Uuid], from: Date, to: Date) -> Result<Vec<Row>> {
        let rows = sqlx::query_as(AssertSqlSafe(format!(
            "{EVENT} where e.calendar_id = any($1) and e.starts < $3::text::timestamp
                and (e.ends >= $2::text::timestamp or e.repeat is not null)"
        )))
        .bind(calendars)
        .bind(from.to_string())
        .bind(to.to_string())
        .fetch_all(&mut *self.connection().await?)
        .await?;
        Ok(readable(rows))
    }

    /// Which occurrences of repeating events have been replaced: the series and the start by its rule.
    pub async fn replaced(&self, calendars: &[Uuid]) -> Result<Vec<(Uuid, DateTime)>> {
        let rows: Vec<(Uuid, String)> = sqlx::query_as(
            "select e.series_id, e.original::text from events e join events s on s.id = e.series_id
             where s.calendar_id = any($1)",
        )
        .bind(calendars)
        .fetch_all(&mut *self.connection().await?)
        .await?;
        Ok(rows.into_iter().filter_map(|(series, original)| Some((series, original.parse().ok()?))).collect())
    }

    /// Every event with a meeting in a chat, and what else belongs to those that repeat.
    pub async fn with_meetings(&self) -> Result<Vec<Row>> {
        let rows = sqlx::query_as(AssertSqlSafe(format!(
            "{EVENT} where e.meeting is not null
                 or e.series_id in (select id from events where meeting is not null)"
        )));
        Ok(readable(rows.fetch_all(&mut *self.connection().await?).await?))
    }

    pub async fn events_of(&self, calendar: Uuid) -> Result<Vec<Row>> {
        let rows = sqlx::query_as(AssertSqlSafe(format!("{EVENT} where e.calendar_id = $1 order by e.starts, e.id")))
            .bind(calendar)
            .fetch_all(&mut *self.connection().await?)
            .await?;
        Ok(readable(rows))
    }

    pub async fn event(&self, id: Uuid) -> Result<Option<Row>> {
        let row: Option<(Uuid, Json<Value>)> = sqlx::query_as(AssertSqlSafe(format!("{EVENT} where e.id = $1")))
            .bind(id)
            .fetch_optional(&mut *self.connection().await?)
            .await?;
        Ok(readable(row.into_iter().collect()).into_iter().next())
    }

    /// Those of them that are here.
    pub async fn events(&self, ids: &[Uuid]) -> Result<Vec<Row>> {
        let rows =
            sqlx::query_as(AssertSqlSafe(format!("{EVENT} where e.id = any($1) order by e.starts desc limit 100")))
                .bind(ids)
                .fetch_all(&mut *self.connection().await?)
                .await?;
        Ok(readable(rows))
    }

    /// Whoever somebody has linked with one of these events although they are not at home. The AI does that, and so does
    /// somebody who moves out. Whoever sees this event sees them as well, if they know them. Everything else is in [`hub_contacts::Ties`].
    pub async fn linked_contacts(&self, events: &[Uuid]) -> Result<Vec<Tie>> {
        let links = "select l.from_id as contact, l.to_id as thing from links l
            where l.to_id = any($1) and l.relation = 'attends'
              and not exists (select from people p where p.id = l.from_id and p.at_home) order by l.created_at, l.id";
        let links: Vec<(Uuid, Uuid)> =
            sqlx::query_as(links).bind(events).fetch_all(&mut *self.connection().await?).await?;
        Ok(links.into_iter().map(|(contact, event)| Tie::new(contact, event)).collect())
    }

    pub async fn unlink_contacts(&self, event: Uuid, contacts: &[Uuid]) -> Result<()> {
        sqlx::query("delete from links where to_id = $1 and relation = 'attends' and from_id = any($2)")
            .bind(event)
            .bind(contacts)
            .execute(&mut *self.connection().await?)
            .await?;
        Ok(())
    }

    /// Those with these names in calendar files.
    pub async fn named(&self, names: &[String]) -> Result<Vec<Row>> {
        let rows = sqlx::query_as(AssertSqlSafe(format!("{EVENT} where e.uid = any($1) and e.series_id is null")))
            .bind(names)
            .fetch_all(&mut *self.connection().await?)
            .await?;
        Ok(readable(rows))
    }

    /// The occurrences of a repeating event that were changed on their own.
    pub async fn exceptions(&self, series: Uuid) -> Result<Vec<Row>> {
        let rows = sqlx::query_as(AssertSqlSafe(format!("{EVENT} where e.series_id = $1 order by e.original")))
            .bind(series)
            .fetch_all(&mut *self.connection().await?)
            .await?;
        Ok(readable(rows))
    }

    pub async fn search(&self, text: &str) -> Result<Vec<Row>> {
        let pattern = format!("%{}%", text.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"));
        let rows = sqlx::query_as(AssertSqlSafe(format!(
            "{EVENT} where n.name ilike $1 or e.location ilike $1 or e.notes ilike $1
                or exists (select from links l join entities p on p.id = l.from_id
                    where l.to_id = e.id and l.relation = 'attends' and p.name ilike $1)
             order by e.starts desc limit 100"
        )))
        .bind(pattern)
        .fetch_all(&mut *self.connection().await?)
        .await?;
        Ok(readable(rows))
    }

    /// The events that were added last, to learn from.
    pub async fn latest(&self) -> Result<Vec<Before>> {
        let rows = sqlx::query_as(
            "select e.calendar_id, n.name as title,
                    array(select l.from_id from links l where l.to_id = e.id and l.relation = 'attends') as people
             from events e join entities n on n.id = e.id join calendars c on c.id = e.calendar_id
             where e.series_id is null and c.content->>'type' in ('events', 'connected') order by n.created_at desc limit 500",
        );
        Ok(rows.fetch_all(&mut *self.connection().await?).await?)
    }

    /// What the files said that were imported into a calendar, by the names of the events.
    pub async fn marks(&self, calendar: Uuid) -> Result<HashMap<String, String>> {
        let rows: Vec<(String, String)> =
            sqlx::query_as("select uid, mark from imported_events where calendar_id = $1")
                .bind(calendar)
                .fetch_all(&mut *self.connection().await?)
                .await?;
        Ok(rows.into_iter().collect())
    }

    /// What events are called that are in calendars from elsewhere, and get here on their own.
    pub async fn names_from_elsewhere(&self) -> Result<HashSet<String>> {
        let names: Vec<String> = sqlx::query_scalar(
            "select distinct coalesce(e.uid, e.id::text) from events e join calendars c on c.id = e.calendar_id
             where c.content->>'type' in ('connected', 'followed', 'shared') and e.series_id is null",
        )
        .fetch_all(&mut *self.connection().await?)
        .await?;
        Ok(names.into_iter().collect())
    }

    /// Calendars that got events out of files.
    pub async fn with_imports(&self) -> Result<Vec<Uuid>> {
        let calendars = sqlx::query_scalar("select distinct calendar_id from imported_events");
        Ok(calendars.fetch_all(&mut *self.connection().await?).await?)
    }

    /// The calendar that got a file with these events before. An event can be in several calendars, so one or two that
    /// are the same are no proof.
    pub async fn imported_into(&self, names: &[String]) -> Result<Option<Uuid>> {
        let found = sqlx::query_scalar(
            r#"with counted as (
                 select calendar_id, count(*) as "all", count(*) filter (where uid = any($1)) as same
                 from imported_events group by calendar_id)
             select calendar_id from counted where same > 0 and same * 2 >= least("all", cardinality($1))
             order by same desc, calendar_id limit 1"#,
        );
        Ok(found.bind(names).fetch_optional(&mut *self.connection().await?).await?)
    }

    /// Makes the changes a file brings, and remembers what it said.
    pub async fn take_in(&self, calendar: Uuid, changes: Vec<Change>, marks: &[(String, String)]) -> Result<()> {
        let mut connection = self.connection().await?;
        let mut tx = connection.begin().await?;
        for change in changes {
            make(&mut tx, &change).await?;
        }
        let (names, marks): (Vec<&str>, Vec<&str>) =
            marks.iter().map(|(name, mark)| (name.as_str(), mark.as_str())).unzip();
        sqlx::query(
            "insert into imported_events (calendar_id, uid, mark)
             select $1, * from unnest($2::text[], $3::text[])
             on conflict (seen_by, calendar_id, uid) do update set mark = excluded.mark",
        )
        .bind(calendar)
        .bind(names)
        .bind(marks)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Followed calendars nobody looked at for an hour, with their address and what was seen there.
    pub async fn to_look_at(&self) -> Result<Vec<(Uuid, String, Seen)>> {
        let rows: Vec<(Uuid, String, Option<String>, Option<String>)> = sqlx::query_as(
            "select c.id, c.content->>'address', f.tag, f.modified
             from calendars c
             left join followed_calendars f on f.calendar_id = c.id and f.address = c.content->>'address'
             where c.content->>'type' = 'followed' and c.content->>'address' is not null
                 and (f.checked_at is null or f.checked_at < now() - interval '1 hour')",
        )
        .fetch_all(&mut *self.connection().await?)
        .await?;
        Ok(rows.into_iter().map(|(id, address, tag, modified)| (id, address, Seen { tag, modified })).collect())
    }

    /// Remembers how a look at a followed calendar went.
    pub async fn looked(&self, calendar: Uuid, address: &str, went: std::result::Result<&Seen, &str>) -> Result<()> {
        let seen = went.ok();
        // From a new address, nothing of the old one is worth remembering.
        sqlx::query(
            "insert into followed_calendars as f (calendar_id, address, tag, modified, problem)
             select id, $2, $3, $4, $5 from calendars where id = $1
             on conflict (calendar_id) do update set
                 tag = case when $5 is null or f.address <> $2 then excluded.tag else f.tag end,
                 modified = case when $5 is null or f.address <> $2 then excluded.modified else f.modified end,
                 worked_at = case when $5 is null or f.address <> $2 then now() else f.worked_at end,
                 checked_at = now(), address = excluded.address, problem = excluded.problem",
        )
        .bind(calendar)
        .bind(address)
        .bind(seen.and_then(|seen| seen.tag.as_deref()))
        .bind(seen.and_then(|seen| seen.modified.as_deref()))
        .bind(went.err())
        .execute(&mut *self.connection().await?)
        .await?;
        Ok(())
    }

    /// Calendars from elsewhere that did not work for a day. Before that, nobody has to know, unless only a person can
    /// do something about it.
    pub async fn out_of_date(&self, calendars: &[Uuid]) -> Result<Vec<CalendarProblem>> {
        let rows: Vec<(Uuid, String)> = sqlx::query_as(
            "select calendar_id, problem from followed_calendars
             where calendar_id = any($1) and problem is not null and worked_at < now() - interval '1 day'
             union all
             select calendar_id, problem from connected_calendars
             where calendar_id = any($1) and problem is not null
                 and (needs_help or worked_at < now() - interval '1 day')
             union all
             select calendar_id, case count(*) when 1 then 'One change is only here. ' else count(*) || ' changes are only here. ' end
                 || min(problem)
             from connected_events where calendar_id = any($1) and problem is not null group by calendar_id",
        )
        .bind(calendars)
        .fetch_all(&mut *self.connection().await?)
        .await?;
        Ok(rows.into_iter().map(|(calendar, reason)| CalendarProblem { calendar, reason }).collect())
    }

    /// Like [`Store::apply`], and returns what takes the changes back.
    pub async fn change(&self, changes: Vec<Change>) -> Result<Vec<Back>> {
        let mut connection = self.connection().await?;
        let mut tx = connection.begin().await?;
        let back = make_all(&mut tx, &changes).await?;
        tx.commit().await?;
        Ok(back)
    }

    /// Like [`Store::change`], for events that are with other people from now on: what happens here, and then what happens
    /// `to` them. Whoever cannot see them any more doesn't find them among the last changes either.
    pub async fn hand_over(&self, leave: &[Change], to: &Self, arrive: &[Change]) -> Result<(Vec<Back>, Vec<Back>)> {
        let mut tx = Crossing::begin(&self.home, &to.home).await?;
        let left = make_all(&mut tx, leave).await?;
        let gone = leave.iter().filter_map(|change| match change {
            Change::Delete(id) => Some(*id),
            Change::Add(_) | Change::Update(_) => None,
        });
        hub_home::forget_about(&mut tx, &gone.collect::<Vec<_>>()).await?;
        tx.arrive().await?;
        let arrived = make_all(&mut tx, arrive).await?;
        tx.end().await?;
        Ok((left, arrived))
    }

    /// Takes changes back: all of them or none.
    pub async fn go_back(&self, back: Vec<Back>) -> Result<()> {
        let mut connection = self.connection().await?;
        let mut tx = connection.begin().await?;
        take_back(&mut tx, back).await?;
        tx.commit().await?;
        Ok(())
    }

    /// The same for what [`hand_over`](Store::hand_over) has done, from where the events are now to where they were.
    pub async fn hand_back(&self, back: Vec<Back>, to: &Self, theirs: Vec<Back>) -> Result<()> {
        let mut tx = Crossing::begin(&self.home, &to.home).await?;
        let gone = take_back(&mut tx, back).await?;
        hub_home::forget_about(&mut tx, &gone).await?;
        tx.arrive().await?;
        take_back(&mut tx, theirs).await?;
        Ok(tx.end().await?)
    }

    /// Makes several changes that belong together: all of them happen or none.
    pub async fn apply(&self, changes: Vec<Change>) -> Result<()> {
        let mut connection = self.connection().await?;
        let mut tx = connection.begin().await?;
        for change in changes {
            make(&mut tx, &change).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    pub async fn known_people(&self) -> Result<Vec<KnownPerson>> {
        let rows: Vec<(Uuid, String, Option<String>)> = sqlx::query_as(
            "select e.id, e.name, p.birthday::text from people p join entities e on e.id = p.id
             where p.at_home order by e.name",
        )
        .fetch_all(&mut *self.connection().await?)
        .await?;
        let person = |(id, name, birthday): (_, _, Option<String>)| KnownPerson {
            id,
            name,
            birthday: birthday.and_then(|day| day.parse().ok()),
            is_contact: false,
        };
        Ok(rows.into_iter().map(person).collect())
    }

    pub async fn set_birthday(&self, person: Uuid, birthday: Option<Date>) -> Result<()> {
        let changed = sqlx::query("update people set birthday = $2::text::date where id = $1 and at_home")
            .bind(person)
            .bind(birthday.map(|day| day.to_string()))
            .execute(&mut *self.connection().await?)
            .await?;
        if changed.rows_affected() == 0 { Err(CalendarError::NotFound) } else { Ok(()) }
    }

    /// Every table that a view behind a live calendar reads, and at most a few more.
    pub async fn tables_behind(&self, view: &str) -> Result<BTreeSet<String>> {
        Ok(hub_home::reads::tables_in(&self.home, view).await?)
    }

    /// What a view behind a live calendar shows. The AI writes these views, so they can only read and not take long.
    pub async fn live_days(&self, view: &str) -> Result<Vec<LiveDay>> {
        let read = self.home.once(format!("the days of {view}"), self.read_live_days(view));
        read.await.map(Arc::unwrap_or_clone)
    }

    async fn read_live_days(&self, view: &str) -> Result<Vec<LiveDay>> {
        let there = match self.audience {
            Audience::Home => self.home.with(&[view]).await?,
            // Otherwise the birthdays of the family would be in everybody's own calendar as well.
            _ => self.home.room().await?,
        };
        let mut connection = there.connection().await?;
        let mut tx = connection.begin().await?;
        sqlx::raw_sql("set transaction read only; set local statement_timeout = '3s'").execute(&mut *tx).await?;
        let select = format!("select to_jsonb(v) from {} v limit 5000", quote_name(view));
        let rows: Vec<Json<Value>> = sqlx::query_scalar(AssertSqlSafe(select)).fetch_all(&mut *tx).await?;
        rows.into_iter().map(|row| serde_json::from_value(row.0).map_err(CalendarError::LiveView)).collect()
    }
}

/// Part of a change to events.
#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    Add(Row),
    /// Only if nobody changed it since: the version has to be the stored one.
    Update(Row),
    /// Takes the changed occurrences of a repeating event with it.
    Delete(Uuid),
}

/// A step that takes a change back.
pub enum Back {
    /// Removes what was added, if it still has this version.
    Remove(Uuid, i64),
    /// Makes an event what it was. The version is the one the change left behind.
    Return(Box<Row>),
    Restore(Whole),
}

/// Deleted events with everything that belonged to them, also what the AI added to the tables. Rows as they were.
pub struct Whole {
    entities: Value,
    events: Value,
    links: Value,
}

pub(crate) async fn make(tx: &mut PgConnection, change: &Change) -> Result<()> {
    let (statements, given) = steps(change);
    for (number, statement) in statements.into_iter().enumerate() {
        let done = sqlx::query(statement).bind(&given).execute(&mut *tx).await?;
        if number == 0 && matches!(change, Change::Update(_)) && done.rows_affected() == 0 {
            return Err(CalendarError::Conflict);
        }
    }
    Ok(())
}

/// Makes changes and returns what takes them back.
async fn make_all(tx: &mut PgConnection, changes: &[Change]) -> Result<Vec<Back>> {
    let mut back = vec![];
    for change in changes {
        back.push(match change {
            Change::Add(row) => Back::Remove(row.id, row.version),
            Change::Update(row) => {
                let stored: Option<(Uuid, Json<Value>)> =
                    sqlx::query_as(AssertSqlSafe(format!("{EVENT} where e.id = $1")))
                        .bind(row.id)
                        .fetch_optional(&mut *tx)
                        .await?;
                let stored: Row = readable(stored.into_iter().collect()).pop().ok_or(CalendarError::Conflict)?;
                Back::Return(Box::new(Row { version: stored.version + 1, ..stored }))
            }
            Change::Delete(id) => Back::Restore(whole(&mut *tx, *id).await?),
        });
        make(&mut *tx, change).await?;
    }
    back.reverse();
    Ok(back)
}

/// Returns the events that are gone afterwards.
async fn take_back(tx: &mut PgConnection, back: Vec<Back>) -> Result<Vec<Uuid>> {
    let mut gone = vec![];
    for step in back {
        match step {
            Back::Remove(id, version) => {
                gone.push(id);
                let removed = sqlx::query("delete from events where id = $1 and version = $2");
                if removed.bind(id).bind(version).execute(&mut *tx).await?.rows_affected() == 0 {
                    return Err(CalendarError::Conflict);
                }
            }
            Back::Return(row) => make(&mut *tx, &Change::Update(*row)).await?,
            Back::Restore(whole) => restore(&mut *tx, whole).await?,
        }
    }
    Ok(gone)
}

/// The same as statements that need nothing else, for whoever wants to run them in their own way.
pub fn written(change: &Change) -> Vec<String> {
    let (statements, given) = steps(change);
    let given = quote_text(&given.to_string());
    statements.into_iter().map(|statement| statement.replace("$1", &given)).collect()
}

/// What to do, one after another. `$1` is the event in each of them.
fn steps(change: &Change) -> (Vec<&'static str>, Value) {
    let (first, row): (&[&str], _) = match change {
        Change::Add(row) => (&[ADD_NAME, ADD_EVENT], row),
        Change::Update(row) => (&[CHANGE_EVENT, CHANGE_NAME], row),
        Change::Delete(id) => return (vec![DELETE_EVENT], json!({ "id": id })),
    };
    let is_new = matches!(change, Change::Add(_));
    let people = if is_new { &[ADD_PEOPLE][..] } else { &[REMOVE_PEOPLE, ADD_PEOPLE] };
    let people = if is_new && row.people.is_empty() { &[] } else { people };
    ([first, people].concat(), json!(row))
}

const ADD_NAME: &str =
    "insert into entities (id, kind, name) select ($1::jsonb->>'id')::uuid, 'event', $1::jsonb->>'title'";

const ADD_EVENT: &str =
    "insert into events (id, calendar_id, starts, ends, time_zone, end_time_zone, repeat, skipped, series_id,
         original, location, notes, color, icon, busy, status, reminders, uid, file, created_by, version, meeting)
     select id, calendar_id, starts, ends, time_zone, end_time_zone, nullif(repeat, 'null'), skipped, series_id,
         original, location, notes, color, icon, busy, status, reminders, uid, file, created_by, version, meeting
     from jsonb_populate_record(null::events, $1::jsonb)";

const CHANGE_EVENT: &str =
    "update events e set calendar_id = r.calendar_id, starts = r.starts, ends = r.ends, time_zone = r.time_zone,
         end_time_zone = r.end_time_zone, repeat = nullif(r.repeat, 'null'), skipped = r.skipped,
         series_id = r.series_id, original = r.original, location = r.location, notes = r.notes, color = r.color,
         icon = r.icon, busy = r.busy, status = r.status, reminders = r.reminders, uid = r.uid, file = r.file,
         meeting = r.meeting
     from jsonb_populate_record(null::events, $1::jsonb) r
     where e.id = r.id and e.version = r.version";

const CHANGE_NAME: &str =
    "update entities set name = $1::jsonb->>'title', updated_at = now() where id = ($1::jsonb->>'id')::uuid";

const DELETE_EVENT: &str = "delete from events where id = ($1::jsonb->>'id')::uuid";

// These bring the links of an event in line with it. Links to people who do not exist are left out. Who comes from outside
// the home is for `guests` to say, and what is attached is in `hub-attachments`.
const REMOVE_PEOPLE: &str = "delete from links where to_id = ($1::jsonb->>'id')::uuid and relation = 'attends'
         and from_id in (select id from people where at_home)
         and from_id not in (select (p->>'person')::uuid from jsonb_array_elements($1::jsonb->'people') p)";

// The keys of the tables are not the same where the assistant works, so this doesn't name one.
const ADD_PEOPLE: &str = "merge into links l
     using (select n.id as person, ($1::jsonb->>'id')::uuid as event, jsonb_build_object('reply', p->>'reply') as said
         from jsonb_array_elements($1::jsonb->'people') p join entities n on n.id = (p->>'person')::uuid) r
     on l.from_id = r.person and l.relation = 'attends' and l.to_id = r.event
     when matched then update set attributes = l.attributes || r.said
     when not matched then insert (from_id, relation, to_id, attributes) values (r.person, 'attends', r.event, r.said)";

/// An event and the changed occurrences that would be deleted with it.
async fn whole(tx: &mut PgConnection, id: Uuid) -> Result<Whole> {
    let (entities, events, links) = sqlx::query_as(
        "with gone as (select id from events where id = $1 or series_id = $1)
         select
             (select coalesce(jsonb_agg(to_jsonb(n)), '[]') from entities n join gone using (id)),
             -- The event first, because the others refer to it.
             (select coalesce(jsonb_agg(to_jsonb(e) order by e.series_id nulls first), '[]')
                 from events e join gone using (id)),
             (select coalesce(jsonb_agg(to_jsonb(l)), '[]') from links l
                 where l.from_id in (select id from gone) or l.to_id in (select id from gone))",
    )
    .bind(id)
    .fetch_one(tx)
    .await?;
    Ok(Whole { entities, events, links })
}

async fn restore(tx: &mut PgConnection, whole: Whole) -> Result<()> {
    // The calendar can be gone by now, and so can whatever an event was linked to.
    let has_calendar: bool = sqlx::query_scalar(
        "select not exists (select from jsonb_populate_recordset(null::events, $1) r
             where r.calendar_id not in (select id from calendars))",
    )
    .bind(&whole.events)
    .fetch_one(&mut *tx)
    .await?;
    if !has_calendar {
        return Err(CalendarError::NotFound);
    }
    let both_ends = "where r.from_id in (select id from entities) and r.to_id in (select id from entities)
        on conflict do nothing";
    for (table, rows, only) in
        [("entities", &whole.entities, ""), ("events", &whole.events, ""), ("links", &whole.links, both_ends)]
    {
        let columns: String = sqlx::query_scalar(
            "select string_agg(quote_ident(attname), ', ' order by attnum) from pg_attribute
             where attrelid = $1::regclass and attnum > 0 and not attisdropped and attgenerated = ''",
        )
        .bind(table)
        .fetch_one(&mut *tx)
        .await?;
        // The names come from the database, which quoted them.
        let insert = format!(
            "insert into {table} ({columns}) select {columns} from jsonb_populate_recordset(null::{table}, $1) r {only}"
        );
        sqlx::query(AssertSqlSafe(insert)).bind(rows).execute(&mut *tx).await?;
    }
    Ok(())
}

async fn add_entity(tx: &mut PgConnection, id: Uuid, kind: &str, name: &str) -> Result<()> {
    let insert = sqlx::query("insert into entities (id, kind, name) values ($1, $2, $3)");
    insert.bind(id).bind(kind).bind(name).execute(tx).await?;
    Ok(())
}

async fn rename(tx: &mut PgConnection, id: Uuid, name: &str) -> Result<()> {
    let update = sqlx::query("update entities set name = $2, updated_at = now() where id = $1");
    update.bind(id).bind(name).execute(tx).await?;
    Ok(())
}
