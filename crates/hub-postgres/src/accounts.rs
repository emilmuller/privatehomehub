use std::{
    collections::HashMap,
    sync::{Arc, Mutex, PoisonError},
};

use sqlx::{
    Connection, PgConnection, PgPool,
    postgres::{PgConnectOptions, PgPoolOptions},
};
use tokio::sync::RwLock;
use uuid::Uuid;

use crate::{Database, provision::ensure_role};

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
/// A guest is one program.
const CONNECTIONS_OF_A_GUEST: u32 = 8;

impl AccountDatabases {
    /// `password` returns the lasting password of a role, making one up when it is new.
    pub fn new(
        admin: PgConnectOptions,
        password: impl Fn(&str) -> sqlx::Result<String> + Send + Sync + 'static,
    ) -> Self {
        Self { admin, password: Arc::new(password) }
    }

    /// The databases for one purpose, of which every account has its own. Ask for them once and pass them on, because
    /// they know which ones are open.
    pub fn each<T>(&self, purpose: &'static str) -> PerAccount<T> {
        PerAccount { databases: self.clone(), purpose, places: Arc::default() }
    }

    /// Connections to a database with a role of its own that has nothing there, for a program that gets to less than the
    /// people it works for. Whoever owns the database lets the role in and says what it can see. What a query names is
    /// looked up in the schemas of `path`.
    pub async fn guest(&self, role: &str, database: &str, path: &str) -> sqlx::Result<PgPool> {
        let password = (self.password)(role)?;
        let admin = PgPoolOptions::new().max_connections(1).connect_with(self.admin.clone()).await?;
        ensure_role(&admin, role, &password, CONNECTIONS_OF_A_GUEST).await?;
        admin.close().await;
        let guest = Database { name: database, role, password: &password, max_connections: CONNECTIONS_OF_A_GUEST };
        Ok(guest.pool(&self.admin.clone().options([("search_path", path)])))
    }

    async fn exists(&self, purpose: &str, user: Uuid) -> sqlx::Result<bool> {
        let mut admin = PgConnection::connect_with(&self.admin).await?;
        let exists = sqlx::query_scalar("select exists (select from pg_database where datname = $1)")
            .bind(name(purpose, user))
            .fetch_one(&mut admin)
            .await?;
        admin.close().await?;
        Ok(exists)
    }

    async fn remove(&self, purpose: &str, user: Uuid) -> sqlx::Result<()> {
        let mut admin = PgConnection::connect_with(&self.admin).await?;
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
        admin.close().await
    }

    async fn open<T, E: From<sqlx::Error>>(
        &self,
        purpose: &str,
        user: Uuid,
        make: impl AsyncFnOnce(&AccountDatabase<'_>) -> Result<T, E>,
    ) -> Result<T, E> {
        let name = name(purpose, user);
        let password = (self.password)(&name)?;
        let database = Database { name: &name, role: &name, password: &password, max_connections: CONNECTIONS };
        let admin = PgPoolOptions::new().max_connections(1).connect_with(self.admin.clone()).await?;
        database.ensure(&admin).await?;
        admin.close().await;
        make(&AccountDatabase { database, admin: &self.admin }).await
    }
}

/// One of them, which is there and waits for somebody to connect.
pub struct AccountDatabase<'a> {
    database: Database<'a>,
    admin: &'a PgConnectOptions,
}

impl AccountDatabase<'_> {
    /// Connections with the role of this database.
    pub fn pool(&self) -> PgPool {
        self.database.pool(self.admin)
    }

    /// For the part of the hub that also makes restore points. Never hand the settings of the administrator on.
    pub fn with_admin(&self) -> (&Database<'_>, &PgConnectOptions) {
        (&self.database, self.admin)
    }
}

/// The databases for one purpose, as the part of the hub that uses them wants to have them. Cheap to clone.
///
/// Each is opened once, when somebody needs it, and stays open. Nobody can open one while it is being deleted. They would
/// bring it back, or go on with a connection to something that is not there any more.
pub struct PerAccount<T> {
    databases: AccountDatabases,
    purpose: &'static str,
    places: Arc<Mutex<HashMap<Uuid, Place<T>>>>,
}

/// Whoever opens or deletes the database has the lock for writing.
type Place<T> = Arc<RwLock<Option<T>>>;

impl<T> Clone for PerAccount<T> {
    fn clone(&self) -> Self {
        Self { databases: self.databases.clone(), purpose: self.purpose, places: self.places.clone() }
    }
}

impl<T: Clone> PerAccount<T> {
    /// Opens the one of this account, creating it on first use.
    pub async fn open<E: From<sqlx::Error>>(
        &self,
        user: Uuid,
        make: impl AsyncFnOnce(&AccountDatabase<'_>) -> Result<T, E>,
    ) -> Result<T, E> {
        let place = self.place(user);
        if let Some(opened) = &*place.read().await {
            return Ok(opened.clone());
        }
        let mut place = place.write().await;
        if place.is_none() {
            *place = Some(self.databases.open(self.purpose, user, make).await?);
        }
        Ok(place.clone().expect("it was opened just now"))
    }

    /// The same for whoever only wants to look: `None` if this account has never used it.
    pub async fn open_if_there<E: From<sqlx::Error>>(
        &self,
        user: Uuid,
        make: impl AsyncFnOnce(&AccountDatabase<'_>) -> Result<T, E>,
    ) -> Result<Option<T>, E> {
        let place = self.place(user);
        if let Some(opened) = &*place.read().await {
            return Ok(Some(opened.clone()));
        }
        let mut place = place.write().await;
        if place.is_none() && self.databases.exists(self.purpose, user).await? {
            *place = Some(self.databases.open(self.purpose, user, make).await?);
        }
        Ok(place.clone())
    }

    /// Only if somebody has used it since the hub started. Otherwise it cannot have changed.
    pub fn if_open(&self, user: Uuid) -> Option<T> {
        self.place(user).try_read().ok()?.clone()
    }

    /// Whether this account has ever used it.
    pub async fn is_there(&self, user: Uuid) -> sqlx::Result<bool> {
        let place = self.place(user);
        let place = place.read().await;
        Ok(place.is_some() || self.databases.exists(self.purpose, user).await?)
    }

    /// Deletes everything that this account has in it, copies included. This cannot be undone.
    pub async fn remove(&self, user: Uuid) -> sqlx::Result<()> {
        let place = self.place(user);
        let mut place = place.write().await;
        *place = None;
        self.databases.remove(self.purpose, user).await
    }

    /// The ones that were used since the hub started. The others cannot have changed.
    pub fn opened(&self) -> Vec<T> {
        let places = self.places.lock().unwrap_or_else(PoisonError::into_inner);
        places.values().filter_map(|place| place.try_read().ok()?.clone()).collect()
    }

    fn place(&self, user: Uuid) -> Place<T> {
        self.places.lock().unwrap_or_else(PoisonError::into_inner).entry(user).or_default().clone()
    }
}

/// PostgreSQL cuts names after 63 characters, and restore points add 41 to this one. The end of a UUID is random.
fn name(purpose: &str, user: Uuid) -> String {
    let id = user.simple().to_string();
    let name = format!("{purpose}_{}", &id[id.len() - 14..]);
    debug_assert!(name.len() <= 22, "{purpose} is too long");
    name
}
