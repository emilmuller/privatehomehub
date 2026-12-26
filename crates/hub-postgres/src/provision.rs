use std::time::Duration;

use sqlx::{
    AssertSqlSafe, PgPool,
    postgres::{PgConnectOptions, PgPoolOptions},
};

/// Every connection is a process of PostgreSQL that takes a few megabytes, and all databases of a home share the few
/// hundred that there can be. Opening one takes a few milliseconds.
const LIFETIME: Duration = Duration::from_secs(2 * 60);

/// A database with a role of its own that can do anything inside it and nothing outside.
pub struct Database<'a> {
    pub name: &'a str,
    pub role: &'a str,
    pub password: &'a str,
    pub max_connections: u32,
}

impl Database<'_> {
    /// Creates whatever is missing and resets the role's password and limits, which the role could have changed itself.
    pub async fn ensure(&self, admin: &PgPool) -> sqlx::Result<()> {
        ensure_role(admin, self.role, self.password, self.max_connections).await?;
        let (name, role) = (quote_name(self.name), quote_name(self.role));
        let exists: bool = sqlx::query_scalar("select exists (select from pg_database where datname = $1)")
            .bind(self.name)
            .fetch_one(admin)
            .await?;
        if !exists {
            // PostgreSQL 16 and later: an administrator that is not a superuser may only hand over to its own roles.
            run(admin, format!("create database {name} owner {role}")).await?;
        }
        run(admin, format!("revoke all on database {name} from public")).await
    }

    /// Connections as this role, opened when they are needed and closed again soon after a rush.
    pub fn pool(&self, admin: &PgConnectOptions) -> PgPool {
        self.pool_for(admin, LIFETIME)
    }

    fn pool_for(&self, admin: &PgConnectOptions, lifetime: Duration) -> PgPool {
        PgPoolOptions::new()
            .max_connections(self.max_connections - 4) // Leaves room for commands run next to the server.
            .acquire_timeout(Duration::from_secs(15))
            // Connections are used in turns, and sqlx even counts looking after one as using it. So with a limit on how
            // long they are idle, all that a rush has opened would stay open for good.
            .idle_timeout(None)
            .max_lifetime(lifetime)
            .connect_lazy_with(self.options(admin))
    }

    /// Settings to connect as this role.
    pub fn options(&self, admin: &PgConnectOptions) -> PgConnectOptions {
        admin.clone().username(self.role).password(self.password).database(self.name)
    }
}

/// Creates a role that can log in and nothing else, or resets its password and limits.
pub(crate) async fn ensure_role(admin: &PgPool, role: &str, password: &str, connections: u32) -> sqlx::Result<()> {
    let name = quote_name(role);
    let exists: bool = sqlx::query_scalar("select exists (select from pg_roles where rolname = $1)")
        .bind(role)
        .fetch_one(admin)
        .await?;
    if !exists {
        run(admin, format!("create role {name}")).await?;
    }
    run(
        admin,
        format!(
            "alter role {name} with login nosuperuser nocreatedb nocreaterole noreplication nobypassrls \
             connection limit {connections} password {}",
            quote_text(password)
        ),
    )
    .await?;
    run(admin, format!("alter role {name} reset all")).await
}

/// Closes the databases that PostgreSQL brings along. By default every role may connect to them.
///
/// Call once at start. This belongs to the whole server and not to one database, and PostgreSQL refuses it when two
/// connections do it at the same moment, hence the lock.
pub async fn close_shared_databases(admin: &PgPool) -> sqlx::Result<()> {
    run(
        admin,
        "begin;
         select pg_advisory_xact_lock(hashtextextended('hub: close shared databases', 0));
         revoke connect on database postgres from public;
         revoke connect on database template1 from public;
         commit"
            .into(),
    )
    .await
}

async fn run(admin: &PgPool, statement: String) -> sqlx::Result<()> {
    // Statements like these cannot take parameters. Every value was quoted by the functions below.
    sqlx::raw_sql(AssertSqlSafe(statement)).execute(admin).await?;
    Ok(())
}

/// Quotes a name for use inside a statement.
pub fn quote_name(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// Quotes a text for use inside a statement.
pub fn quote_text(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use futures::future::join_all;

    use super::*;
    use crate::Engine;

    #[tokio::test]
    async fn a_rush_leaves_no_connections_behind() {
        let folder = tempfile::tempdir().unwrap();
        let programs = std::env::var_os("HOMEHUB_POSTGRES_PROGRAMS").map(PathBuf::from);
        let engine = Engine::start(folder.path(), programs.as_deref(), "secret").await.unwrap();
        let admin = PgPool::connect_with(engine.admin().clone()).await.unwrap();
        let database = Database { name: "rush", role: "rush", password: "secret", max_connections: 12 };
        database.ensure(&admin).await.unwrap();

        let pool = database.pool_for(engine.admin(), Duration::from_secs(1));
        let work = || sqlx::raw_sql("select pg_sleep(0.2)").execute(&pool);
        join_all((0..8).map(|_| work())).await.into_iter().for_each(|done| drop(done.unwrap()));
        assert_eq!(pool.size(), 8);
        // Somebody who looks again and again does not keep all of them open.
        for _ in 0..30 {
            sqlx::raw_sql("select 1").execute(&pool).await.unwrap();
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert!(pool.size() <= 2, "{} are still open", pool.size());

        pool.close().await;
        admin.close().await;
        engine.stop().await.unwrap();
    }

    #[test]
    fn quoting_cannot_be_escaped() {
        assert_eq!(quote_name(r#"a"; drop"#), r#""a""; drop""#);
        assert_eq!(quote_text("it's"), "'it''s'");
    }
}
