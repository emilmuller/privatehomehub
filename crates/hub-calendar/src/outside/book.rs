//! What the hub remembers about calendars at other services, next to their events.

use std::collections::HashMap;

use sqlx::Connection;
use uuid::Uuid;

use super::caldav::Trouble;
use crate::{
    Result,
    store::{Change, Row, Store, make},
};

/// An event at the service, as it was when both sides were last in line.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Known {
    pub address: String,
    /// `None` if it never got there.
    pub tag: Option<String>,
    pub file: String,
    /// The rows it became, in the order they are read from the file. Without changed occurrences.
    pub events: Vec<Uuid>,
    pub mark: String,
    pub problem: Option<String>,
    /// Whether the events have what is attached to them in the file.
    pub attached: bool,
}

/// An event with its changed occurrences.
#[derive(Debug, Clone)]
pub struct Group {
    pub event: Row,
    pub changed: Vec<Row>,
}

impl Group {
    pub fn rows(&self) -> impl Iterator<Item = &Row> {
        std::iter::once(&self.event).chain(&self.changed)
    }
}

/// Sees every change to rows, because every change gives them a new version.
pub fn mark<'a>(rows: impl IntoIterator<Item = &'a Row>) -> String {
    mark_of(rows.into_iter().map(|row| (row.id, row.version)))
}

pub fn mark_of(versions: impl IntoIterator<Item = (Uuid, i64)>) -> String {
    let mut parts: Vec<_> = versions.into_iter().map(|(id, version)| format!("{id}:{version}")).collect();
    parts.sort_unstable();
    hub_dav::tag(parts)
}

pub fn grouped(rows: Vec<Row>) -> HashMap<Uuid, Group> {
    let (events, changed): (Vec<_>, Vec<_>) = rows.into_iter().partition(|row| row.series_id.is_none());
    let mut groups: HashMap<_, _> =
        events.into_iter().map(|event| (event.id, Group { event, changed: vec![] })).collect();
    for row in changed {
        if let Some(group) = row.series_id.and_then(|series| groups.get_mut(&series)) {
            group.changed.push(row);
        }
    }
    groups
}

impl Store {
    /// Changes with every change to the events of a calendar.
    pub async fn state_of(&self, calendar: Uuid) -> Result<(i64, i64)> {
        let state = sqlx::query_as(
            "select count(*), coalesce(bit_xor(hashtextextended(id::text || version, 0)), 0)
             from events where calendar_id = $1",
        );
        Ok(state.bind(calendar).fetch_one(&mut *self.connection().await?).await?)
    }

    pub async fn known(&self, calendar: Uuid) -> Result<Vec<Known>> {
        let rows = sqlx::query_as(
            "select address, tag, file, events, mark, problem, attached from connected_events where calendar_id = $1",
        );
        Ok(rows.bind(calendar).fetch_all(&mut *self.connection().await?).await?)
    }

    pub async fn token(&self, calendar: Uuid) -> Result<Option<String>> {
        let token = sqlx::query_scalar("select token from connected_calendars where calendar_id = $1");
        let token: Option<Option<String>> = token.bind(calendar).fetch_optional(&mut *self.connection().await?).await?;
        Ok(token.flatten())
    }

    /// Changes events and remembers what they are in line with: all of it or nothing.
    pub async fn bring_in_line(&self, calendar: Uuid, changes: &[Change], known: &[&Known]) -> Result<()> {
        let mut connection = self.connection().await?;
        let mut tx = connection.begin().await?;
        for change in changes {
            make(&mut tx, change).await?;
        }
        for known in known {
            sqlx::query(
                "insert into connected_events (calendar_id, address, tag, file, events, mark, problem, attached)
                 values ($1, $2, $3, $4, $5, $6, $7, $8)
                 on conflict (calendar_id, address) do update set tag = excluded.tag, file = excluded.file,
                     events = excluded.events, mark = excluded.mark, problem = excluded.problem,
                     attached = excluded.attached",
            )
            .bind(calendar)
            .bind(&known.address)
            .bind(&known.tag)
            .bind(&known.file)
            .bind(&known.events)
            .bind(&known.mark)
            .bind(&known.problem)
            .bind(known.attached)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    pub async fn forget(&self, calendar: Uuid, addresses: &[String]) -> Result<()> {
        sqlx::query("delete from connected_events where calendar_id = $1 and address = any($2)")
            .bind(calendar)
            .bind(addresses)
            .execute(&mut *self.connection().await?)
            .await?;
        Ok(())
    }

    /// Remembers how it went. `token` is only new after a look that worked.
    pub async fn went(&self, calendar: Uuid, token: Option<&str>, trouble: Option<&Trouble>) -> Result<()> {
        // Every write tells the apps that something changed, and most looks find nothing.
        let same = sqlx::query_scalar(
            "select exists (select from connected_calendars where calendar_id = $1 and token is not distinct from
                 coalesce($2, token) and problem is not distinct from $3
                 and ($3 is not null or worked_at > now() - interval '1 hour'))",
        );
        let same = same.bind(calendar).bind(token).bind(trouble.map(ToString::to_string));
        if same.fetch_one(&mut *self.connection().await?).await? {
            return Ok(());
        }
        sqlx::query(
            "insert into connected_calendars as c (calendar_id, token, problem, needs_help)
             select id, $2, $3, $4 from calendars where id = $1
             on conflict (calendar_id) do update set token = coalesce(excluded.token, c.token),
                 worked_at = case when $3 is null then now() else c.worked_at end,
                 problem = excluded.problem, needs_help = excluded.needs_help",
        )
        .bind(calendar)
        .bind(token)
        .bind(trouble.map(ToString::to_string))
        .bind(trouble.is_some_and(|trouble| !matches!(trouble, Trouble::Later(_))))
        .execute(&mut *self.connection().await?)
        .await?;
        Ok(())
    }

    /// Copies what is remembered about a calendar from the database it was in.
    pub async fn remember_like(&self, other: &Store, calendar: Uuid) -> Result<()> {
        let known = other.known(calendar).await?;
        self.bring_in_line(calendar, &[], &known.iter().collect::<Vec<_>>()).await?;
        self.went(calendar, other.token(calendar).await?.as_deref(), None).await
    }
}
