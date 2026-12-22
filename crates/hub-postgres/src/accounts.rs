use std::sync::Arc;

use sqlx::{
    Connection, PgConnection, PgPool,
    postgres::{PgConnectOptions, PgPoolOptions},
};
use uuid::Uuid;

use crate::Database;

/// Creates and opens databases that belong to one account each, and can do nothing else.
///
/// This keeps the administrator's rights in here. Code that works for a person, above all the AI's tools, only gets
/// connections with the role of that person's database. PostgreSQL then refuses everything that belongs to others.
#[derive(Clone)]
pub struct AccountDatabases {
    admin: PgConnectOptions,
    password: Arc<Password>,
}

type Password = dyn Fn(&str) -> sqlx::Result<String> + Send + Sync;

/// A family is small, but everyone has several of these databases and they share PostgreSQL's connections.
const CONNECTIONS: u32 = 12;

impl AccountDatabases {
    /// `password` returns the lasting password of a role, making one up when it is new.
    pub fn new(
        admin: PgConnectOptions,
        password: impl Fn(&str) -> sqlx::Result<String> + Send + Sync + 'static,
    ) -> Self {
        Self { admin, password: Arc::new(password) }
    }

    /// Makes sure the account's database for `purpose` exists and connects to it.
    pub async fn open(&self, purpose: &str, user: Uuid) -> sqlx::Result<PgPool> {
        self.with_database(purpose, user, async |database, admin| Ok(database.pool(admin))).await
    }

    /// Whether the account has used its database for `purpose` before.
    pub async fn exists(&self, purpose: &str, user: Uuid) -> sqlx::Result<bool> {
        let mut admin = PgConnection::connect_with(&self.admin).await?;
        let exists = sqlx::query_scalar("select exists (select from pg_database where datname = $1)")
            .bind(name(purpose, user))
            .fetch_one(&mut admin)
            .await?;
        admin.close().await?;
        Ok(exists)
    }

    /// Deletes everything there is of an account for these purposes, copies included. This cannot be undone.
    pub async fn remove(&self, purposes: &[&str], user: Uuid) -> sqlx::Result<()> {
        let mut admin = PgConnection::connect_with(&self.admin).await?;
        for purpose in purposes {
            let name = name(purpose, user);
            // Copies have the name of the original and something after it.
            let databases: Vec<String> =
                sqlx::query_scalar("select quote_ident(datname) from pg_database where starts_with(datname, $1)")
                    .bind(&name)
                    .fetch_all(&mut admin)
                    .await?;
            for database in databases {
                let drop = format!("drop database if exists {database} with (force)");
                sqlx::raw_sql(sqlx::AssertSqlSafe(drop)).execute(&mut admin).await?;
            }
            // The name consists of the purpose and a hexadecimal number.
            sqlx::raw_sql(sqlx::AssertSqlSafe(format!("drop role if exists {name}"))).execute(&mut admin).await?;
        }
        admin.close().await
    }

    /// For parts of the hub that also make restore points. Never hand the second argument on.
    pub async fn with_database<T, E: From<sqlx::Error>>(
        &self,
        purpose: &str,
        user: Uuid,
        work: impl AsyncFnOnce(&Database<'_>, &PgConnectOptions) -> Result<T, E>,
    ) -> Result<T, E> {
        let name = name(purpose, user);
        let password = (self.password)(&name)?;
        let database = Database { name: &name, role: &name, password: &password, max_connections: CONNECTIONS };
        let admin = PgPoolOptions::new().max_connections(1).connect_with(self.admin.clone()).await?;
        database.ensure(&admin).await?;
        admin.close().await;
        work(&database, &self.admin).await
    }
}

/// PostgreSQL cuts names after 63 characters, and restore points add 41 to this one. The end of a UUID is random.
fn name(purpose: &str, user: Uuid) -> String {
    let id = user.simple().to_string();
    let name = format!("{purpose}_{}", &id[id.len() - 14..]);
    debug_assert!(name.len() <= 22, "{purpose} is too long");
    name
}
