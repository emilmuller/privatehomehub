use std::sync::Arc;

use futures::future::BoxFuture;
use hub_live::{Live, To};
use hub_postgres::{AccountDatabase, AccountDatabases, PerAccount};
use uuid::Uuid;

use crate::{Doer, Home, RestorePoints, Result};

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
    databases: PerAccount<PrivateHome>,
    furnish: Arc<[Furnish]>,
    live: Live,
}

impl PrivateHomes {
    pub fn new(databases: &AccountDatabases, furnish: Vec<Furnish>, live: Live) -> Self {
        Self { databases: databases.each("private"), furnish: furnish.into(), live }
    }

    /// `user` is the id of the account, not of the person it belongs to.
    pub async fn open(&self, user: Uuid) -> Result<PrivateHome> {
        self.databases.open(user, async |database| Doer::nobody(self.make(user, database)).await).await
    }

    /// The same for whoever only wants to look: `None` if this account has never used its database.
    pub async fn open_if_there(&self, user: Uuid) -> Result<Option<PrivateHome>> {
        self.databases.open_if_there(user, async |database| Doer::nobody(self.make(user, database)).await).await
    }

    async fn make(&self, user: Uuid, database: &AccountDatabase<'_>) -> Result<PrivateHome> {
        let (its, admin) = database.with_admin();
        let restore_points = RestorePoints::new(admin.clone(), its);
        restore_points.clean_up().await?;
        let home = Home::open(database.pool(), &restore_points, &self.live, To::User(user)).await?;
        for furnish in self.furnish.iter() {
            // The feature tries again when somebody uses it. Until then the rest of the database is still good.
            if let Err(error) = furnish(home.clone()).await {
                tracing::error!("A private database is missing the tables of a feature: {error:#}");
            }
        }
        Ok(PrivateHome { home, restore_points })
    }

    /// Only if somebody has used it since the hub started. Otherwise it cannot have changed.
    pub fn if_open(&self, user: Uuid) -> Option<PrivateHome> {
        self.databases.if_open(user)
    }

    /// Whether this account has ever used its database.
    pub async fn is_there(&self, user: Uuid) -> Result<bool> {
        Ok(self.databases.is_there(user).await?)
    }

    /// Deletes the database of an account and its restore points. This cannot be undone.
    pub async fn remove(&self, user: Uuid) -> Result<()> {
        Ok(self.databases.remove(user).await?)
    }

    /// The ones that were used since the hub started. The others cannot have changed.
    pub fn opened(&self) -> Vec<PrivateHome> {
        self.databases.opened()
    }
}
