use hub_protocol::{Backup, BackupOverview, NewBackup, Offer, RecoveryKey};
use reqwest::Method;
use uuid::Uuid;

use crate::{Error, Session};

/// Only the owner of the hub may do any of this.
impl Session {
    pub async fn backups(&self) -> Result<BackupOverview, Error> {
        self.get("/backups").await
    }

    /// Adds a place and starts copying. The hub tries it first, so a wrong password or path comes back as an error.
    pub async fn add_backup(&self, backup: &NewBackup) -> Result<Backup, Error> {
        self.post("/backups", backup).await
    }

    /// Stops copying to a place. What is there stays there.
    pub async fn remove_backup(&self, id: Uuid) -> Result<(), Error> {
        self.send(Method::DELETE, &format!("/backups/{id}"), |request| request).await.map(drop)
    }

    /// Brings all copies up to date now instead of within the hour.
    pub async fn run_backups(&self) -> Result<(), Error> {
        self.send(Method::POST, "/backups/run", |request| request).await.map(drop)
    }

    /// Orders lost files out of a frozen place. The service charges for this.
    pub async fn bring_back_from(&self, id: Uuid) -> Result<(), Error> {
        self.send(Method::POST, &format!("/backups/{id}/bring-back"), |request| request).await.map(drop)
    }

    /// What copies in different places would cost, cheapest first.
    pub async fn backup_offers(&self) -> Result<Vec<Offer>, Error> {
        self.get("/backups/offers").await
    }

    pub async fn recovery_key(&self) -> Result<RecoveryKey, Error> {
        self.get("/backups/recovery-key").await
    }
}
