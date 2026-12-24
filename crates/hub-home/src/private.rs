use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use futures::future::BoxFuture;
use hub_live::{Live, To};
use hub_postgres::AccountDatabases;
use tokio::sync::OnceCell;
use uuid::Uuid;

use crate::{Home, HomeError, RestorePoints, Result};

/// One person's own database, which nobody else's AI can connect to.
///
/// It starts out with the same tables as the shared one and can be reshaped and rolled back just like it.
#[derive(Clone)]
pub struct PrivateHome {
    pub home: Home,
    pub restore_points: RestorePoints,
}

/// Puts the tables of a feature into a private database. It happens before anybody else gets to use the database, so that
/// the AI finds the calendar there instead of inventing one of its own.
pub type Furnish = Arc<dyn Fn(Home) -> BoxFuture<'static, anyhow::Result<()>> + Send + Sync>;

/// Opens the private database of an account, creating it on first use. Cheap to clone.
///
/// Whoever holds this can reach the private data of everyone, so only ever pass on the [`PrivateHome`] of the account a
/// piece of work is for.
#[derive(Clone)]
pub struct PrivateHomes {
    databases: AccountDatabases,
    furnish: Arc<[Furnish]>,
    live: Live,
    opened: Arc<Mutex<HashMap<Uuid, Arc<OnceCell<PrivateHome>>>>>,
}

impl PrivateHomes {
    pub fn new(databases: AccountDatabases, furnish: Vec<Furnish>, live: Live) -> Self {
        Self { databases, furnish: furnish.into(), live, opened: Arc::default() }
    }

    /// `user` is the id of the account, not of the person it belongs to.
    pub async fn open(&self, user: Uuid) -> Result<PrivateHome> {
        let cell = self.lock().entry(user).or_default().clone();
        cell.get_or_try_init(async || {
            let opened = self
                .databases
                .with_database("private", user, async |database, admin| {
                    let restore_points = RestorePoints::new(admin.clone(), database);
                    restore_points.clean_up().await?;
                    let pool = database.pool(admin);
                    let home = Home::open(pool, &restore_points, &self.live, To::User(user)).await?;
                    Ok::<_, HomeError>(PrivateHome { home, restore_points })
                })
                .await?;
            for furnish in self.furnish.iter() {
                // The feature tries again when somebody uses it. Until then the rest of the database is still good.
                if let Err(error) = furnish(opened.home.clone()).await {
                    tracing::error!("A private database is missing the tables of a feature: {error:#}");
                }
            }
            Ok(opened)
        })
        .await
        .cloned()
    }

    /// The same for whoever only wants to look: `None` if this account has never used its database.
    pub async fn open_if_there(&self, user: Uuid) -> Result<Option<PrivateHome>> {
        let is_open = self.lock().get(&user).is_some_and(|cell| cell.initialized());
        if !is_open && !self.databases.exists("private", user).await? {
            return Ok(None);
        }
        self.open(user).await.map(Some)
    }

    /// Lets go of one that is about to be deleted.
    pub fn close(&self, user: Uuid) {
        self.lock().remove(&user);
    }

    /// The ones that were used since the hub started. The others cannot have changed.
    pub fn opened(&self) -> Vec<PrivateHome> {
        self.lock().values().filter_map(|cell| cell.get().cloned()).collect()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<Uuid, Arc<OnceCell<PrivateHome>>>> {
        self.opened.lock().unwrap_or_else(|e| e.into_inner())
    }
}
