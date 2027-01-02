//! Whom people know: those at home, everybody else, and organizations.
//!
//! All of them are rows of `people` or `organizations`, for those who can see them. Whoever gets an account or moves in
//! stays the same person, with the same id and everything that is about them.
//!
//! Everybody is there only once, and something can be about somebody whom others have added, such as a private note about a
//! teacher whom everyone at home knows. In a [room](crate::rooms), only their name stands in for them.

use std::sync::Arc;

use hub_protocol::{Person, contacts::Is};
use sqlx::{AssertSqlSafe, Connection, FromRow, PgConnection};
use uuid::Uuid;

use crate::{
    Home, HomeError, Result, columns,
    moving::{quoted, run, ties},
    rooms::until_kept,
};

/// Somebody, or an organization, by name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Someone {
    pub id: Uuid,
    pub name: String,
    pub is: Is,
    /// Whether they belong to this home. Everybody there sees them.
    pub at_home: bool,
}

impl Someone {
    pub fn at_home(id: Uuid, name: impl Into<String>) -> Self {
        Self { id, name: name.into(), is: Is::Person, at_home: true }
    }
}

#[derive(FromRow)]
struct Row {
    id: Uuid,
    name: String,
    is_organization: bool,
    at_home: bool,
}

impl From<Row> for Someone {
    fn from(Row { id, name, is_organization, at_home }: Row) -> Self {
        Self { id, name, is: if is_organization { Is::Organization } else { Is::Person }, at_home }
    }
}

/// Those whom these people have added, and everyone at home.
const KNOWN: &str = "
    select e.id, e.name, k.is_organization, k.at_home
    from (select id, false as is_organization, at_home from people where seen_by = hub.writes() or at_home
          union all select id, true, false from organizations where seen_by = hub.writes()) k
    join entities e on e.id = k.id
    where $1::uuid[] is null or e.id = any($1) order by e.name, e.id";

pub(crate) async fn known_in(connection: &mut PgConnection, only: Option<&[Uuid]>) -> Result<Vec<Someone>> {
    let rows: Vec<Row> = sqlx::query_as(KNOWN).bind(only).fetch_all(connection).await?;
    Ok(rows.into_iter().map(Into::into).collect())
}

/// The tables of people and organizations. In a [room](crate::rooms), some of their rows only stand in for somebody whom
/// others have added.
pub const SOMEONE: [&str; 2] = [table(Is::Person), table(Is::Organization)];

const fn table(is: Is) -> &'static str {
    match is {
        Is::Person => "people",
        Is::Organization => "organizations",
    }
}

/// These people say more about somebody whom others have added, or about anything else that others have. So they find what
/// that is called next to what they say. It does nothing about what they can't see anywhere.
pub async fn know(connection: &mut PgConnection, ids: &[Uuid]) -> sqlx::Result<()> {
    sqlx::query("select hub.know($1)").bind(ids).execute(connection).await.map(drop)
}

/// Copies the row about somebody to a table that says the same about others, as far as both have the same columns.
pub(crate) async fn copy(connection: &mut PgConnection, from: &str, to: &str, id: Uuid) -> Result<()> {
    let names = "select a.attname::text from pg_attribute a join pg_attribute b using (attname)
        where a.attrelid = to_regclass(format('public.%I', $1::text)) and b.attrelid = to_regclass(format('public.%I', $2::text))
          and a.attnum > 0 and b.attnum > 0 and not a.attisdropped and not b.attisdropped
          and b.attgenerated = '' and b.attidentity = '' order by b.attnum";
    let columns: Vec<String> = sqlx::query_scalar(names).bind(from).bind(to).fetch_all(&mut *connection).await?;
    let columns = columns.iter().map(|column| quoted(column)).collect::<Vec<_>>().join(", ");
    let (from, to) = (quoted(from), quoted(to));
    run(
        connection,
        format!("insert into public.{to} ({columns}) select {columns} from public.{from} where id = '{id}'"),
    )
    .await?;
    Ok(())
}

/// Those who have something in the table beside another one than the one they are in, and where it belongs. It happens when
/// somebody else has said that they are an organization, or a person after all.
const TURNED: [[&str; 2]; 2] = [["people", "organizations"], ["organizations", "people"]];

/// Takes along what these people have added about somebody whom others now call an organization, or the other way round.
pub(crate) async fn follow_turned(room: &mut PgConnection) -> Result<u64> {
    let mut count = 0;
    for [before, after] in TURNED {
        let details = columns::details_of(before);
        let is_there = "select to_regclass(format('public.%I', $1::text)) is not null";
        if !sqlx::query_scalar(is_there).bind(&details).fetch_one(&mut *room).await? {
            continue;
        }
        let turned = format!(
            "select id from public.{} where id not in (select id from {before}) and id in (select id from {after})",
            quoted(&details)
        );
        let turned: Vec<Uuid> = sqlx::query_scalar(AssertSqlSafe(turned)).fetch_all(&mut *room).await?;
        for id in turned {
            columns::take_along(room, before, after, id).await?;
            count += 1;
        }
    }
    Ok(count)
}

async fn turn_into(connection: &mut PgConnection, id: Uuid, is: Is) -> Result<()> {
    let (before, after) = match is {
        Is::Person => (table(Is::Organization), table(Is::Person)),
        Is::Organization => (table(Is::Person), table(Is::Organization)),
    };
    let there = format!("select exists (select from public.{before} where id = $1)");
    if !sqlx::query_scalar::<_, bool>(AssertSqlSafe(there)).bind(id).fetch_one(&mut *connection).await? {
        return Ok(());
    }
    for tie in ties(connection).await?.into_iter().filter(|tie| tie.parent == before) {
        let [column] = tie.columns.as_slice() else { continue };
        let refers = format!("select exists (select from public.{} where {} = $1)", quoted(&tie.child), quoted(column));
        if sqlx::query_scalar(AssertSqlSafe(refers)).bind(id).fetch_one(&mut *connection).await? {
            let why = "Something else uses this as what it is now, so it has to stay that way";
            return Err(HomeError::Stays(why.into()));
        }
    }
    copy(connection, before, after, id).await?;
    columns::take_along(connection, before, after, id).await?;
    run(connection, format!("delete from public.{before} where id = '{id}'")).await?;
    sqlx::query("update entities set kind = $2, updated_at = now() where id = $1")
        .bind(id)
        .bind(is.kind())
        .execute(connection)
        .await?;
    Ok(())
}

impl Home {
    /// Somebody turns out to be an organization, or the other way round, and keeps the same id and whatever both can have.
    /// That includes what was added about them, see [`columns`]. Whatever else is about them only makes sense for what they
    /// were, so it keeps them that way.
    pub async fn turn_into(&self, id: Uuid, is: Is) -> Result<()> {
        let room = self.room().await?;
        until_kept(|| async {
            let mut connection = room.connection().await?;
            let mut tx = connection.begin().await?;
            let begun = room.begins(&mut tx).await?;
            turn_into(&mut tx, id, is).await?;
            Ok((room.keeps(tx, begun).await?, ()))
        })
        .await
    }

    /// Adds somebody at home, or makes sure one with this id exists.
    pub async fn ensure_person(&self, id: Uuid, name: &str) -> Result<Person> {
        let mut connection = self.connection().await?;
        sqlx::query(
            "with new as (insert into entities (id, kind, name) values ($1, 'person', $2) on conflict (id) do nothing returning id)
             insert into people (id, at_home) select id, true from new",
        )
        .bind(id)
        .bind(name)
        .execute(&mut *connection)
        .await?;
        let name =
            sqlx::query_scalar("select name from entities where id = $1").bind(id).fetch_one(&mut *connection).await?;
        Ok(Person { id, name })
    }

    /// Everybody whom these people have added or who is at home, and every organization of theirs. All of them, or only
    /// those with these ids.
    pub async fn known(&self, only: Option<&[Uuid]>) -> Result<Vec<Someone>> {
        known_in(&mut *self.connection().await?, only).await
    }

    /// Somebody moves in or out. Everyone at home has to see them already. Returns whether that was different before.
    pub async fn set_at_home(&self, id: Uuid, at_home: bool) -> Result<bool> {
        let changed = sqlx::query("update people set at_home = $2 where id = $1 and at_home <> $2")
            .bind(id)
            .bind(at_home)
            .execute(&mut *self.connection().await?)
            .await?;
        Ok(changed.rows_affected() > 0)
    }

    /// Calls somebody at home by this name.
    pub async fn rename_person(&self, id: Uuid, name: &str) -> Result<()> {
        sqlx::query(
            "update entities set name = $2, updated_at = now() where id = $1 and name <> $2
             and exists (select from people p where p.id = $1 and p.at_home)",
        )
        .bind(id)
        .bind(name)
        .execute(&mut *self.connection().await?)
        .await?;
        Ok(())
    }

    /// Takes their connections to everything else along, but nothing that they were connected to.
    pub async fn remove_person(&self, id: Uuid) -> Result<()> {
        sqlx::query("delete from entities where id = $1 and exists (select from people where id = $1)")
            .bind(id)
            .execute(&mut *self.connection().await?)
            .await?;
        Ok(())
    }

    /// Somebody at home.
    pub async fn person(&self, id: Uuid) -> Result<Option<Person>> {
        let row: Option<(Uuid, String)> = sqlx::query_as(
            "select e.id, e.name from people p join entities e on e.id = p.id where p.id = $1 and p.at_home",
        )
        .bind(id)
        .fetch_optional(&mut *self.connection().await?)
        .await?;
        Ok(row.map(|(id, name)| Person { id, name }))
    }

    /// Everyone at home. For everybody else there is [`known`](Self::known).
    pub async fn people(&self) -> Result<Vec<Person>> {
        let read = async {
            let rows: Vec<(Uuid, String)> = sqlx::query_as(
                "select e.id, e.name from people p join entities e on e.id = p.id where p.at_home order by e.name, e.id",
            )
            .fetch_all(&mut *self.connection().await?)
            .await?;
            Ok(rows.into_iter().map(|(id, name)| Person { id, name }).collect())
        };
        self.once("people", read).await.map(Arc::unwrap_or_clone)
    }
}
