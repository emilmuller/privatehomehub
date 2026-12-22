use std::time::Duration;

use sqlx::{
    AssertSqlSafe, PgPool,
    postgres::{PgConnectOptions, PgPoolOptions},
};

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
        let (name, role) = (quote_name(self.name), quote_name(self.role));
        let exists: bool = sqlx::query_scalar("select exists (select from pg_roles where rolname = $1)")
            .bind(self.role)
            .fetch_one(admin)
            .await?;
        if !exists {
            run(admin, format!("create role {role}")).await?;
        }
        run(
            admin,
            format!(
                "alter role {role} with login nosuperuser nocreatedb nocreaterole noreplication nobypassrls \
                 connection limit {} password {}",
                self.max_connections,
                quote_text(self.password)
            ),
        )
        .await?;
        run(admin, format!("alter role {role} reset all")).await?;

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

    /// Connections as this role, opened when they are needed and closed again when nobody uses them.
    pub fn pool(&self, admin: &PgConnectOptions) -> PgPool {
        PgPoolOptions::new()
            .max_connections(self.max_connections - 4) // Leaves room for commands run next to the server.
            .acquire_timeout(Duration::from_secs(15))
            .idle_timeout(Duration::from_secs(60))
            .connect_lazy_with(self.options(admin))
    }

    /// Settings to connect as this role.
    pub fn options(&self, admin: &PgConnectOptions) -> PgConnectOptions {
        admin.clone().username(self.role).password(self.password).database(self.name)
    }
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
    use super::*;

    #[test]
    fn quoting_cannot_be_escaped() {
        assert_eq!(quote_name(r#"a"; drop"#), r#""a""; drop""#);
        assert_eq!(quote_text("it's"), "'it''s'");
    }
}
