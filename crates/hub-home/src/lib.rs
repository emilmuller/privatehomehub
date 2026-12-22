//! The home database: people and everything around them.
//!
//! It belongs to the AI, which may reshape it. Two things keep that safe: [`restore`] can bring back an earlier
//! version, and the server depends on as little of the shape as possible.

mod private;
mod restore;

pub use private::{PrivateHome, PrivateHomes};
pub use restore::RestorePoints;

use std::time::Duration;

use hub_protocol::Person;
use sqlx::{Acquire, PgConnection, PgPool, Postgres, pool::PoolConnection};
use uuid::Uuid;

#[derive(Debug, thiserror::Error)]
pub enum HomeError {
    #[error("there is no such restore point")]
    NoSuchRestorePoint,
    #[error(transparent)]
    Database(#[from] sqlx::Error),
    #[error(transparent)]
    Migration(#[from] sqlx::migrate::MigrateError),
}

type Result<T> = std::result::Result<T, HomeError>;

#[derive(Clone)]
pub struct Home {
    pool: PgPool,
}

/// What the server itself reads and writes. The AI can change anything else.
const NEEDED: &[(&str, &str, &str)] =
    &[("entities", "id", "uuid"), ("entities", "kind", "text"), ("entities", "name", "text"), ("people", "id", "uuid")];

impl Home {
    /// Opens the database, creating or updating its first tables.
    pub async fn open(pool: PgPool) -> Result<Self> {
        sqlx::migrate!().run(&pool).await?;
        let home = Self { pool };
        for part in home.missing_parts().await? {
            tracing::error!("The home database has changed in a way the server cannot work with: {part} is missing");
        }
        Ok(home)
    }

    /// A connection to the database.
    ///
    /// While a restore point is made or brought back, nobody can connect for a moment. This waits until that is over.
    pub async fn connection(&self) -> Result<PoolConnection<Postgres>> {
        const TRIES: u32 = 100;
        for _ in 1..TRIES {
            match self.pool.acquire().await {
                Err(sqlx::Error::Database(error)) if is_restoring(error.code().as_deref()) => {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
                other => return Ok(other?),
            }
        }
        Ok(self.pool.acquire().await?)
    }

    /// The parts the server needs that are gone, such as `people.id`. Check this after changing the structure and
    /// bring back a restore point if it is not empty.
    pub async fn missing_parts(&self) -> Result<Vec<String>> {
        self.missing_parts_seen_by(&mut *self.connection().await?).await
    }

    /// Like [`missing_parts`](Self::missing_parts), but inside a transaction it also sees changes that are not
    /// committed yet, so that a bad one can still be taken back.
    pub async fn missing_parts_seen_by(&self, connection: &mut PgConnection) -> Result<Vec<String>> {
        let found: Vec<(String, String, String)> = sqlx::query_as(
            "select table_name::text, column_name::text, data_type::text from information_schema.columns
             where table_schema = 'public'",
        )
        .fetch_all(connection)
        .await?;
        Ok(NEEDED
            .iter()
            .filter(|(table, column, kind)| !found.iter().any(|(t, c, k)| t == table && c == column && k == kind))
            .map(|(table, column, _)| format!("{table}.{column}"))
            .collect())
    }

    /// Adds a person, or makes sure one with this id exists.
    pub async fn ensure_person(&self, id: Uuid, name: &str) -> Result<Person> {
        let mut connection = self.connection().await?;
        let mut tx = connection.begin().await?;
        sqlx::query("insert into entities (id, kind, name) values ($1, 'person', $2) on conflict (id) do nothing")
            .bind(id)
            .bind(name)
            .execute(&mut *tx)
            .await?;
        sqlx::query("insert into people (id) values ($1) on conflict (id) do nothing")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        let name = sqlx::query_scalar("select name from entities where id = $1").bind(id).fetch_one(&mut *tx).await?;
        tx.commit().await?;
        Ok(Person { id, name })
    }

    pub async fn person(&self, id: Uuid) -> Result<Option<Person>> {
        let row: Option<(Uuid, String)> =
            sqlx::query_as("select e.id, e.name from people p join entities e on e.id = p.id where p.id = $1")
                .bind(id)
                .fetch_optional(&mut *self.connection().await?)
                .await?;
        Ok(row.map(|(id, name)| Person { id, name }))
    }

    pub async fn people(&self) -> Result<Vec<Person>> {
        let rows: Vec<(Uuid, String)> =
            sqlx::query_as("select e.id, e.name from people p join entities e on e.id = p.id order by e.name, e.id")
                .fetch_all(&mut *self.connection().await?)
                .await?;
        Ok(rows.into_iter().map(|(id, name)| Person { id, name }).collect())
    }
}

/// Whether PostgreSQL refused a connection because the database is being copied or swapped.
fn is_restoring(code: Option<&str>) -> bool {
    // Not accepting connections, disconnected by the administrator, and not there between two renames.
    matches!(code, Some("55000" | "57P01" | "3D000"))
}
