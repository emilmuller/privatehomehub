use sqlx::{AssertSqlSafe, migrate::Migrator};
use tokio::sync::Mutex;

use crate::{Home, Part, Result};

/// The tables that a feature brings into the database of the family and into each private one.
pub struct Tables {
    migrations: fn() -> Migrator,
    list: &'static str,
    needed: &'static [Part],
    /// Only one at a time, so that nobody sees half of it.
    turn: Mutex<()>,
}

impl Tables {
    /// `list` is the table in which the feature keeps track of what it has done, see [`Home::update`]. The hub relies on
    /// what is `needed`, and the AI can change everything else.
    pub const fn new(migrations: fn() -> Migrator, list: &'static str, needed: &'static [Part]) -> Self {
        Self { migrations, list, needed, turn: Mutex::const_new(()) }
    }

    /// Creates or updates them if a database needs it. Cheap after the first time, so it is done for every request: going
    /// back to an old restore point can take the tables away while the hub runs.
    pub async fn furnish(&self, home: &Home) -> Result<()> {
        home.needs(self.needed);
        if !self.are_there(home).await? {
            let _one = self.turn.lock().await;
            if !self.are_there(home).await? {
                home.update((self.migrations)(), self.list).await?;
            }
        }
        Ok(())
    }

    async fn are_there(&self, home: &Home) -> Result<bool> {
        let mut connection = home.connection().await?;
        let is_known: bool = sqlx::query_scalar("select to_regclass($1) is not null")
            .bind(self.list)
            .fetch_one(&mut *connection)
            .await?;
        if !is_known {
            return Ok(false);
        }
        let done = format!("select max(version) from {} where success", self.list);
        let done: Option<i64> = sqlx::query_scalar(AssertSqlSafe(done)).fetch_one(&mut *connection).await?;
        Ok(done >= (self.migrations)().iter().map(|migration| migration.version).max())
    }
}
