use sqlx::{AssertSqlSafe, migrate::Migrator};
use tokio::sync::{Mutex, MutexGuard};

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
        match self.missing(home).await? {
            Some(missing) => missing.bring().await,
            None => Ok(()),
        }
    }

    /// The same for a feature that does more than that. Nobody else gets to the tables until it has dropped this.
    pub async fn missing<'a>(&'a self, home: &'a Home) -> Result<Option<Missing<'a>>> {
        home.needs(self.needed);
        if self.are_there(home).await? {
            return Ok(None);
        }
        let turn = self.turn.lock().await;
        // Somebody else may have brought them in the meantime.
        Ok((!self.are_there(home).await?).then_some(Missing { tables: self, home, _turn: turn }))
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
        // Each of them, because parts of a feature that grow at the same time can get theirs out of order.
        let done = format!("select version from {} where success", self.list);
        let done: Vec<i64> = sqlx::query_scalar(AssertSqlSafe(done)).fetch_all(&mut *connection).await?;
        Ok((self.migrations)().iter().all(|migration| done.contains(&migration.version)))
    }
}

/// Tables that a database does not have yet, or not as they are now.
pub struct Missing<'a> {
    tables: &'a Tables,
    home: &'a Home,
    _turn: MutexGuard<'a, ()>,
}

impl Missing<'_> {
    pub async fn bring(&self) -> Result<()> {
        self.home.update((self.tables.migrations)(), self.tables.list).await
    }
}
