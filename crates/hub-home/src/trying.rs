//! Copies of a database in which somebody tries something out. Nothing that happens there happens for real, and all of it
//! is gone with the copy.

use std::time::Duration;

use hub_postgres::quote_name;
use sqlx::{AssertSqlSafe, postgres::PgPoolOptions};
use uuid::Uuid;

use crate::{Home, RestorePoints, Result, restore::drop_database};

/// One person looks at one page.
const CONNECTIONS: u32 = 6;

impl RestorePoints {
    fn trying(&self) -> String {
        format!("{}_trying_", self.database)
    }

    fn copy_to_try(&self, id: Uuid) -> String {
        format!("{}{}", self.trying(), id.simple())
    }

    /// Makes one of the database as it is now. Everyone using that is disconnected for the moment this takes and
    /// reconnects automatically.
    pub async fn begin_to_try(&self, id: Uuid) -> Result<()> {
        let mut admin = self.connect().await?;
        let (copy, role) = (self.copy_to_try(id), quote_name(&self.role));
        self.copy(&mut admin, &self.database, &copy).await?;
        let open = format!("alter database {name} allow_connections true", name = quote_name(&copy));
        let give = format!("alter database {name} owner to {role}", name = quote_name(&copy));
        for statement in [give, open] {
            sqlx::raw_sql(AssertSqlSafe(statement)).execute(&mut admin).await?;
        }
        Ok(())
    }

    /// Deletes a copy with everything that happened in it. Fine if it is gone already.
    pub async fn end_trial(&self, id: Uuid) -> Result<()> {
        drop_database(&mut self.connect().await?, &self.copy_to_try(id)).await
    }

    /// The copy, for whoever tries something out there. `home` is the database it was made of.
    pub fn trial(&self, home: &Home, id: Uuid) -> Home {
        let options = (*home.pool.connect_options()).clone().database(&self.copy_to_try(id));
        let pool = PgPoolOptions::new()
            .max_connections(CONNECTIONS)
            .acquire_timeout(Duration::from_secs(15))
            .idle_timeout(Duration::from_secs(60))
            .connect_lazy_with(options);
        // A copy is never copied, so nobody has to wait for that.
        Home { pool, in_use: Default::default(), guests: home.guests.elsewhere(), ..home.clone() }
    }
}
