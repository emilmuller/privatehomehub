use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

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

/// Opens the private database of an account, creating it on first use. Cheap to clone.
///
/// Whoever holds this can reach the private data of everyone, so only ever pass on the [`PrivateHome`] of the account a
/// piece of work is for.
#[derive(Clone)]
pub struct PrivateHomes {
    databases: AccountDatabases,
    opened: Arc<Mutex<HashMap<Uuid, Arc<OnceCell<PrivateHome>>>>>,
}

impl PrivateHomes {
    pub fn new(databases: AccountDatabases) -> Self {
        Self { databases, opened: Arc::default() }
    }

    /// `user` is the id of the account, not of the person it belongs to.
    pub async fn open(&self, user: Uuid) -> Result<PrivateHome> {
        let cell = self.lock().entry(user).or_default().clone();
        cell.get_or_try_init(async || {
            self.databases
                .with_database("private", user, async |database, admin| {
                    let restore_points = RestorePoints::new(admin.clone(), database);
                    restore_points.clean_up().await?;
                    let home = Home::open(database.pool(admin), &restore_points).await?;
                    Ok::<_, HomeError>(PrivateHome { home, restore_points })
                })
                .await
        })
        .await
        .cloned()
    }

    /// The ones that were used since the hub started. The others cannot have changed.
    pub fn opened(&self) -> Vec<PrivateHome> {
        self.lock().values().filter_map(|cell| cell.get().cloned()).collect()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<Uuid, Arc<OnceCell<PrivateHome>>>> {
        self.opened.lock().unwrap_or_else(|e| e.into_inner())
    }
}
