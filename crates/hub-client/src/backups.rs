use hub_protocol::{Backup, BackupOverview, Disk, KeyCheck, MoveFiles, NewBackup, Offer, RecoveryKey, Secret};
use reqwest::Method;
use uuid::Uuid;

use crate::{Error, Session};

/// Only administrators may do any of this.
impl Session {
    pub async fn backups(&self) -> Result<BackupOverview, Error> {
        self.get("/backups").await
    }

    /// Keeps the files themselves in another place from now on. Everybody can go on using them while they move.
    pub async fn move_files(&self, to: &MoveFiles) -> Result<(), Error> {
        self.send(Method::PUT, "/backups/home", |request| request.json(to)).await.map(drop)
    }

    /// Calls off a move that is not over yet. What has arrived goes back.
    pub async fn turn_files_around(&self) -> Result<(), Error> {
        self.send(Method::DELETE, "/backups/home", |request| request).await.map(drop)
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

    /// What copies in different places would cost, cheapest first. For as much as there is now, or for so many `bytes`.
    pub async fn backup_offers(&self, bytes: Option<u64>) -> Result<Vec<Offer>, Error> {
        match bytes {
            Some(bytes) => self.get(&format!("/backups/offers?bytes={bytes}")).await,
            None => self.get("/backups/offers").await,
        }
    }

    /// Disks of the computer the hub runs on.
    pub async fn backup_disks(&self) -> Result<Vec<Disk>, Error> {
        self.get("/backups/disks").await
    }

    pub async fn recovery_key(&self) -> Result<RecoveryKey, Error> {
        self.get("/backups/recovery-key").await
    }

    /// Shows that the owner has a copy of the recovery key, with the last group of it.
    pub async fn check_recovery_key(&self, ending: Secret) -> Result<(), Error> {
        let check = KeyCheck { ending };
        self.send(Method::PUT, "/backups/recovery-key", |request| request.json(&check)).await.map(drop)
    }
}
