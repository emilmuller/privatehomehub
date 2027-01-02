use std::time::Duration;

use sqlx::{
    AssertSqlSafe, Connection, PgPool,
    postgres::{PgConnectOptions, PgPoolOptions},
};

/// How long a connection rests before it is closed. Each is a process of PostgreSQL that takes a few megabytes, and all
/// databases of a home share the few hundred that there can be. But opening one takes a small computer as long as dozens of
/// questions.
const REST: Duration = Duration::from_secs(2 * 60);
const JUST_NOW: Duration = Duration::from_secs(1);
/// They take more memory the longer they live.
const LIFETIME: Duration = Duration::from_secs(60 * 60);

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
        self.connections(self.most(), REST).connect_lazy_with(self.options(admin))
    }

    /// The same, and others for programs that nobody has checked. Whatever they set on one of those is gone afterwards, as
    /// if each had a new one.
    pub fn pools(&self, admin: &PgConnectOptions) -> (PgPool, PgPool) {
        let (half, options) = (self.most() / 2, self.options(admin));
        let like_new = self.connections(half, REST).after_release(|connection, _| {
            Box::pin(async move {
                connection.clear_cached_statements().await?;
                sqlx::raw_sql("discard all").execute(connection).await?;
                Ok(true)
            })
        });
        (self.connections(half, REST).connect_lazy_with(options.clone()), like_new.connect_lazy_with(options))
    }

    /// Leaves room for commands run next to the server.
    fn most(&self) -> u32 {
        self.max_connections - 4
    }

    fn connections(&self, most: u32, rest: Duration) -> PgPoolOptions {
        PgPoolOptions::new()
            .max_connections(most)
            .acquire_timeout(Duration::from_secs(15))
            // Only works because the last one is used first, see `vendor/sqlx-core/CHANGES.md`.
            .idle_timeout(rest)
            .max_lifetime(LIFETIME)
            // sqlx asks each connection whether it still works when it comes back, and by default again right before the
            // next question. That is only worth the wait if it was away for a while.
            .test_before_acquire(false)
            .before_acquire(|connection, since| {
                Box::pin(async move { Ok(since.idle_for < JUST_NOW || connection.ping().await.is_ok()) })
            })
    }

    /// Settings to connect as this role.
    pub fn options(&self, admin: &PgConnectOptions) -> PgConnectOptions {
        admin.clone().username(self.role).password(self.password).database(self.name)
    }
}

/// Creates a role that can log in and nothing else, or resets its password and limits.
async fn ensure_role(admin: &PgPool, role: &str, password: &str, connections: u32) -> sqlx::Result<()> {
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
    use std::{collections::HashSet, path::PathBuf};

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

        let pool = database.connections(8, Duration::from_secs(1)).connect_lazy_with(database.options(engine.admin()));
        let work = || sqlx::raw_sql("select pg_sleep(0.2)").execute(&pool);
        join_all((0..8).map(|_| work())).await.into_iter().for_each(|done| drop(done.unwrap()));
        assert_eq!(pool.size(), 8);
        // Somebody who looks again and again keeps one of them open, and only that.
        tokio::time::sleep(Duration::from_millis(200)).await;
        let mut used = HashSet::new();
        for _ in 0..30 {
            used.insert(sqlx::query_scalar::<_, i32>("select pg_backend_pid()").fetch_one(&pool).await.unwrap());
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert_eq!((pool.size(), used.len()), (1, 1));
        pool.close().await;

        // Nothing that a program has set reaches the next, although both get the same connection.
        let (_, like_new) = database.pools(engine.admin());
        let mut first = like_new.acquire().await.unwrap();
        let process = "select pg_backend_pid()";
        let was: i32 = sqlx::query_scalar(process).fetch_one(&mut *first).await.unwrap();
        let sets = "set work_mem = '1MB'; create temp table mine (id int); prepare mine as select 1; select pg_advisory_lock(1)";
        sqlx::raw_sql(sets).execute(&mut *first).await.unwrap();
        drop(first);
        tokio::time::sleep(Duration::from_millis(200)).await;
        let mut second = like_new.acquire().await.unwrap();
        assert_eq!(was, sqlx::query_scalar::<_, i32>(process).fetch_one(&mut *second).await.unwrap());
        let left = "select current_setting('work_mem') = '1MB' or to_regclass('mine') is not null
            or exists (select from pg_prepared_statements where name = 'mine') or exists (select from pg_locks where locktype = 'advisory')";
        assert!(!sqlx::query_scalar::<_, bool>(left).fetch_one(&mut *second).await.unwrap());
        // One that somebody has left in the middle of something is not used again.
        sqlx::raw_sql("begin").execute(&mut *second).await.unwrap();
        drop(second);
        tokio::time::sleep(Duration::from_millis(200)).await;
        let mut third = like_new.acquire().await.unwrap();
        assert_ne!(was, sqlx::query_scalar::<_, i32>(process).fetch_one(&mut *third).await.unwrap());
        drop(third);
        like_new.close().await;
        admin.close().await;
        engine.stop().await.unwrap();
    }

    #[test]
    fn quoting_cannot_be_escaped() {
        assert_eq!(quote_name(r#"a"; drop"#), r#""a""; drop""#);
        assert_eq!(quote_text("it's"), "'it''s'");
    }
}
