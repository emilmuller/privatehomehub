//! Moving a home from Home Assistant to the hub, with a backup of it that an administrator uploads.
//!
//! The backup has every password that Home Assistant knew. So it is on the hub only for as long as somebody looks at it,
//! next to the keys of the smart home, and nobody gets to see anything of it but what [`InBackup`] says.

use std::{
    io::{self, SeekFrom},
    path::PathBuf,
    time::Duration,
};

use axum::body::BodyDataStream;
use futures::StreamExt;
use hub_house_line::Ask;
use hub_protocol::house::{ImportState, InBackup, OtherSystem};
use tokio::{
    fs::{self, File},
    io::{AsyncSeekExt, AsyncWriteExt},
    time::{Instant, sleep_until},
};
use uuid::Uuid;

use crate::{Automations, Result, RulesError};

/// One of a large home with years of history is smaller.
const LARGEST: u64 = 32 * 1024 * 1024 * 1024;
/// Whoever does nothing with it for so long has closed the app.
const PATIENCE: Duration = Duration::from_secs(60 * 60);
/// Where the backup is meanwhile, in the folder of the smart home.
const FOLDER: &str = "import";
/// What the hub is connected with through a plugin of its own, by what Home Assistant calls it.
const PLUGINS: &[(&str, &str)] =
    &[("melcloud", "melcloud"), ("melcloud_home", "melcloud-home"), ("melcloudhome", "melcloud-home")];

/// The one backup that is on the hub right now.
pub struct Import {
    id: Uuid,
    size: u64,
    offset: u64,
    /// What there is in it, once somebody has looked.
    found: Option<InBackup>,
    used_at: Instant,
}

fn disk(error: io::Error) -> RulesError {
    tracing::warn!("A backup of Home Assistant can't be saved: {error}");
    RulesError::Refused("The hub couldn't save the backup. Check whether its disk is full.".into())
}

impl Automations {
    fn import_folder(&self) -> PathBuf {
        self.0.plugins.smart_home_folder().join(FOLDER)
    }

    fn import_file(&self, id: Uuid) -> PathBuf {
        self.import_folder().join(format!("{id}.tar"))
    }

    /// Takes the place of an earlier one.
    pub(crate) async fn begin_import(&self, size: u64) -> Result<ImportState> {
        if !self.0.plugins.is_smart_home_there() {
            return Err(RulesError::Refused("The smart home isn't running on this hub".into()));
        }
        if !(1..=LARGEST).contains(&size) {
            return Err(RulesError::Refused("This isn't a backup of Home Assistant".into()));
        }
        let mut import = self.0.import.lock().await;
        self.clear_imports().await;
        fs::create_dir_all(self.import_folder()).await.map_err(disk)?;
        let id = Uuid::now_v7();
        File::create_new(self.import_file(id)).await.map_err(disk)?;
        *import = Some(Import { id, size, offset: 0, found: None, used_at: Instant::now() });
        tokio::spawn(self.clone().forget_import(id));
        Ok(ImportState { id, offset: 0 })
    }

    /// Deletes it when nobody goes on with it.
    async fn forget_import(self, id: Uuid) {
        loop {
            let used_at = self.0.import.lock().await.as_ref().filter(|import| import.id == id).map(|one| one.used_at);
            match used_at {
                None => return,
                Some(at) if at.elapsed() >= PATIENCE => return self.cancel_import(id).await,
                Some(at) => sleep_until(at + PATIENCE).await,
            }
        }
    }

    /// Nothing of a backup stays on the disk, also not after the hub was gone in the middle of it.
    pub(crate) async fn clear_imports(&self) {
        match fs::remove_dir_all(self.import_folder()).await {
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                tracing::warn!("A backup of Home Assistant can't be deleted: {error}");
            }
            _ => {}
        }
    }

    /// The next piece of it. Says how much is there, also if the piece isn't the next one.
    pub(crate) async fn receive_import(&self, id: Uuid, offset: u64, mut piece: BodyDataStream) -> Result<ImportState> {
        let mut import = self.0.import.lock().await;
        let import = import.as_mut().filter(|import| import.id == id).ok_or(RulesError::NotFound)?;
        import.used_at = Instant::now();
        if offset == import.offset {
            let mut file = File::options().write(true).open(self.import_file(id)).await.map_err(disk)?;
            file.seek(SeekFrom::Start(offset)).await.map_err(disk)?;
            // Whoever loses the connection goes on after what has arrived.
            while let Some(Ok(bytes)) = piece.next().await {
                if import.offset + bytes.len() as u64 > import.size {
                    return Err(RulesError::Refused("The backup has changed during the upload. Try again.".into()));
                }
                file.write_all(&bytes).await.map_err(disk)?;
                import.offset += bytes.len() as u64;
            }
            file.flush().await.map_err(disk)?;
        }
        Ok(ImportState { id, offset: import.offset })
    }

    /// What there is in it.
    pub(crate) async fn look_into_import(&self, id: Uuid) -> Result<InBackup> {
        let mut import = self.0.import.lock().await;
        let import = import.as_mut().filter(|import| import.id == id).ok_or(RulesError::NotFound)?;
        if import.offset != import.size {
            return Err(RulesError::Refused("The upload isn't finished".into()));
        }
        let mut found: InBackup = self.0.plugins.ask_smart_home(&Ask::LookInto { backup: self.import_file(id) }).await?;
        for other in &mut found.others {
            other.plugin = plugin_for(other);
        }
        (import.found, import.used_at) = (Some(found.clone()), Instant::now());
        Ok(found)
    }

    /// Takes over everything that can be.
    pub(crate) async fn finish_import(&self, id: Uuid) -> Result<()> {
        let mut import = self.0.import.lock().await;
        let found = import.as_ref().filter(|import| import.id == id).and_then(|import| import.found.clone());
        let found = found.ok_or(RulesError::NotFound)?;
        if found.problem.is_none() {
            self.0.plugins.ask_smart_home::<serde_json::Value>(&Ask::Import { backup: self.import_file(id) }).await?;
        }
        self.add_old(&found.automations).await?;
        *import = None;
        self.clear_imports().await;
        Ok(())
    }

    pub(crate) async fn cancel_import(&self, id: Uuid) {
        let mut import = self.0.import.lock().await;
        if import.as_ref().is_some_and(|import| import.id == id) {
            *import = None;
            self.clear_imports().await;
        }
    }
}

fn plugin_for(other: &OtherSystem) -> Option<String> {
    PLUGINS.iter().find(|(theirs, _)| *theirs == other.key).map(|(_, plugin)| (*plugin).to_owned())
}
