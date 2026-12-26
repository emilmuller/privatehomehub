//! Whom people know: those at home, everybody else, and organizations.
//!
//! All of them are rows of `people` or `organizations`, in the database of those who can see them. Whoever gets an account
//! or moves in stays the same person, with the same id and everything that is about them.
//!
//! Something can be about somebody who is in another database, such as a private note about a teacher whom everyone at
//! home knows. Then this database has a row with only their name, which stands in for them.

use hub_protocol::{Person, contacts::Is};
use sqlx::{AssertSqlSafe, Connection, FromRow, PgConnection};
use uuid::Uuid;

use crate::{
    Home, HomeError, Result,
    moving::{quoted, run, ties},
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

/// Those who are in this database, and not only stand in for somebody in another one.
const KNOWN: &str = "
    select e.id, e.name, k.is_organization, k.at_home
    from (select id, false as is_organization, at_home from people where not stands_in
          union all select id, true, false from organizations where not stands_in) k
    join entities e on e.id = k.id
    where $1::uuid[] is null or e.id = any($1) order by e.name, e.id";

pub(crate) async fn known_in(connection: &mut PgConnection, only: Option<&[Uuid]>) -> Result<Vec<Someone>> {
    let rows: Vec<Row> = sqlx::query_as(KNOWN).bind(only).fetch_all(connection).await?;
    Ok(rows.into_iter().map(Into::into).collect())
}

/// Makes sure that something in a database can refer to these, and leaves those alone who are there. This is the only way
/// to do that, so that everybody can tell who only stands in for somebody.
pub async fn stand_in(connection: &mut PgConnection, for_whom: &[Someone]) -> Result<()> {
    for Someone { id, name, is, at_home } in for_whom {
        sqlx::query("insert into entities (id, kind, name) values ($1, $2, $3) on conflict (id) do nothing")
            .bind(id)
            .bind(is.kind())
            .bind(name)
            .execute(&mut *connection)
            .await?;
        // Only if the row there is about the same.
        let row = match is {
            Is::Person => {
                "insert into people (id, at_home, stands_in) select id, $2, not $2 from entities
                 where id = $1 and kind = 'person' on conflict (id) do nothing"
            }
            Is::Organization => {
                "insert into organizations (id, stands_in) select id, not $2 from entities
                 where id = $1 and kind = 'organization' on conflict (id) do nothing"
            }
        };
        sqlx::query(row).bind(id).bind(at_home).execute(&mut *connection).await?;
    }
    Ok(())
}

fn table(is: Is) -> &'static str {
    match is {
        Is::Person => "people",
        Is::Organization => "organizations",
    }
}

/// The columns that two tables have in common, as a list.
async fn in_common(connection: &mut PgConnection, one: &str, other: &str) -> Result<Vec<String>> {
    let names = "select a.attname::text from pg_attribute a join pg_attribute b using (attname)
        where a.attrelid = to_regclass(format('public.%I', $1::text)) and b.attrelid = to_regclass(format('public.%I', $2::text))
          and a.attnum > 0 and b.attnum > 0 and not a.attisdropped and not b.attisdropped
          and b.attgenerated = '' and b.attidentity = '' order by b.attnum";
    Ok(sqlx::query_scalar(names).bind(one).bind(other).fetch_all(connection).await?)
}

/// Copies the rows about somebody to a table that says the same about others.
async fn copy(connection: &mut PgConnection, from: &str, to: &str, column: &str, id: Uuid) -> Result<()> {
    let columns: Vec<String> = in_common(connection, from, to).await?.iter().map(|column| quoted(column)).collect();
    let (columns, from, to, column) = (columns.join(", "), quoted(from), quoted(to), quoted(column));
    let rows =
        format!("insert into public.{to} ({columns}) select {columns} from public.{from} where {column} = '{id}'");
    run(connection, rows).await?;
    Ok(())
}

/// Somebody turns out to be an organization, or the other way round, and keeps the same id and whatever both can have.
/// That includes the rows of tables that both have one of, such as `people_details` and `organizations_details`. Whatever
/// else is about them only makes sense for what they were, so it keeps them that way.
pub async fn turn_into(connection: &mut PgConnection, id: Uuid, is: Is) -> Result<()> {
    let (before, after) = match is {
        Is::Person => (table(Is::Organization), table(Is::Person)),
        Is::Organization => (table(Is::Person), table(Is::Organization)),
    };
    let there = format!("select exists (select from public.{before} where id = $1)");
    if !sqlx::query_scalar::<_, bool>(AssertSqlSafe(there)).bind(id).fetch_one(&mut *connection).await? {
        return Ok(());
    }
    copy(connection, before, after, "id", id).await?;
    for tie in ties(connection).await?.into_iter().filter(|tie| tie.parent == before) {
        let [column] = tie.columns.as_slice() else { continue };
        let same = tie.child.strip_prefix(before).map(|rest| format!("{after}{rest}"));
        match same {
            Some(same) if !in_common(connection, &tie.child, &same).await?.is_empty() => {
                copy(connection, &tie.child, &same, column, id).await?;
            }
            _ => {
                let refers = format!(
                    "select exists (select from public.{} where {} = $1)",
                    quoted(&tie.child),
                    quoted(column)
                );
                if sqlx::query_scalar(AssertSqlSafe(refers)).bind(id).fetch_one(&mut *connection).await? {
                    let why = "Something else uses this as what it is now, so it has to stay that way";
                    return Err(HomeError::Stays(why.into()));
                }
            }
        }
    }
    run(connection, format!("delete from public.{before} where id = '{id}'")).await?;
    sqlx::query("update entities set kind = $2, updated_at = now() where id = $1")
        .bind(id)
        .bind(is.kind())
        .execute(connection)
        .await?;
    Ok(())
}

impl Home {
    /// Adds somebody at home, or makes sure one with this id exists.
    pub async fn ensure_person(&self, id: Uuid, name: &str) -> Result<Person> {
        let mut connection = self.connection().await?;
        let mut tx = connection.begin().await?;
        stand_in(&mut tx, &[Someone::at_home(id, name)]).await?;
        let name = sqlx::query_scalar("select name from entities where id = $1").bind(id).fetch_one(&mut *tx).await?;
        tx.commit().await?;
        Ok(Person { id, name })
    }

    /// Makes sure that something in this database can be about somebody who is in another one.
    pub async fn stand_in(&self, for_whom: &[Someone]) -> Result<()> {
        let mut connection = self.connection().await?;
        let mut tx = connection.begin().await?;
        stand_in(&mut tx, for_whom).await?;
        Ok(tx.commit().await?)
    }

    /// Everybody in this database, and every organization. All of them, or only those with these ids.
    pub async fn known(&self, only: Option<&[Uuid]>) -> Result<Vec<Someone>> {
        known_in(&mut *self.connection().await?, only).await
    }

    /// Takes over what these are called, what they are and whether they are at home, where they stand in for somebody. The
    /// others stay unknown.
    pub async fn follow(&self, all: &[Someone]) -> Result<()> {
        let ids: Vec<Uuid> = all.iter().map(|one| one.id).collect();
        let names: Vec<&str> = all.iter().map(|one| one.name.as_str()).collect();
        let at_home: Vec<bool> = all.iter().map(|one| one.at_home).collect();
        let kinds: Vec<&str> = all.iter().map(|one| one.is.kind()).collect();
        let mut connection = self.connection().await?;
        let mut tx = connection.begin().await?;
        let others: Vec<(Uuid, bool)> = sqlx::query_as(
            "select e.id, new.kind = 'organization' from unnest($1::uuid[], $2::text[]) new (id, kind) join entities e using (id)
             where e.kind <> new.kind and (exists (select from people p where p.id = e.id and p.stands_in)
                 or exists (select from organizations o where o.id = e.id and o.stands_in))",
        )
        .bind(&ids)
        .bind(kinds)
        .fetch_all(&mut *tx)
        .await?;
        for (id, is_organization) in others {
            turn_into(&mut tx, id, if is_organization { Is::Organization } else { Is::Person }).await?;
        }
        sqlx::query(
            "update people p set at_home = new.at_home, stands_in = not new.at_home
             from unnest($1::uuid[], $2::boolean[]) new (id, at_home)
             where p.id = new.id and (p.at_home or p.stands_in) and p.at_home <> new.at_home",
        )
        .bind(&ids)
        .bind(at_home)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "update entities set name = new.name, updated_at = now()
             from unnest($1::uuid[], $2::text[]) new (id, name)
             where entities.id = new.id and entities.name <> new.name
               and (exists (select from people p where p.id = new.id and (p.at_home or p.stands_in))
                   or exists (select from organizations o where o.id = new.id and o.stands_in))",
        )
        .bind(&ids)
        .bind(names)
        .execute(&mut *tx)
        .await?;
        Ok(tx.commit().await?)
    }

    /// Somebody moves in or out. They have to be in this database, which is the one that everyone at home sees. Returns
    /// whether that was different before.
    pub async fn set_at_home(&self, id: Uuid, at_home: bool) -> Result<bool> {
        let changed =
            sqlx::query("update people set at_home = $2 where id = $1 and at_home <> $2 and not stands_in")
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
        let rows: Vec<(Uuid, String)> = sqlx::query_as(
            "select e.id, e.name from people p join entities e on e.id = p.id where p.at_home order by e.name, e.id",
        )
        .fetch_all(&mut *self.connection().await?)
        .await?;
        Ok(rows.into_iter().map(|(id, name)| Person { id, name }).collect())
    }
}
