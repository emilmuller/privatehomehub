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
use hub_house_line::{Ask, Imported, OldDevice};
use hub_protocol::house::{FinishImport, ImportState, InBackup, Link, OldAppliance};
use serde_json::{Map, Value};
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
        let mut found: InBackup =
            self.0.plugins.ask_smart_home(&Ask::LookInto { backup: self.import_file(id) }).await?;
        // Whoever has removed one here doesn't want it back.
        let known = self.0.plugins.known_old_appliances().await?;
        found.appliances.retain(|one| !known.contains(&one.key));
        self.without_done(&mut found.automations).await?;
        for other in &mut found.others {
            other.link = self.0.plugins.link(&other.key, &self.saved_for(id, &other.key).await);
            tracing::info!(link = ?other.link, "{} is in a backup of Home Assistant", other.name);
        }
        (import.found, import.used_at) = (Some(found.clone()), Instant::now());
        Ok(found)
    }

    /// What Home Assistant has saved to connect with something, if a plugin can connect with the same.
    async fn saved_for(&self, id: Uuid, service: &str) -> Vec<Map<String, Value>> {
        if self.0.plugins.link(service, &[]) == Link::Unknown {
            return Vec::new();
        }
        let ask = Ask::Saved { backup: self.import_file(id), service: service.to_owned() };
        // A smart home of an older version doesn't know the question, and then somebody signs in again.
        self.0.plugins.ask_smart_home(&ask).await.unwrap_or_default()
    }

    /// What people called the devices of a service there. A smart home of an older version doesn't know it.
    async fn called_in(&self, id: Uuid, service: &str) -> Vec<OldDevice> {
        let ask = Ask::Called { backup: self.import_file(id), service: service.to_owned() };
        self.0.plugins.ask_smart_home(&ask).await.unwrap_or_default()
    }

    /// Takes over everything that can be, in the name of `by`. Says how it went with the other connections, and which lamps
    /// and appliances were `chosen`.
    pub(crate) async fn finish_import(&self, id: Uuid, by: Uuid, chosen: FinishImport) -> Result<InBackup> {
        let mut import = self.0.import.lock().await;
        let found = import.as_ref().filter(|import| import.id == id).and_then(|import| import.found.clone());
        let mut found = found.ok_or(RulesError::NotFound)?;
        let mut connections = Vec::new();
        for other in found.others.iter_mut().filter(|other| other.link == Link::SignIn) {
            let saved = self.saved_for(id, &other.key).await;
            let called = self.called_in(id, &other.key).await;
            connections.push((other, saved, called));
        }
        found.appliances.retain(|one| match &chosen.appliances {
            Some(chosen) => chosen.contains(&one.key),
            None => one.is_sure,
        });
        if found.problem.is_none() {
            let import = Ask::Import { backup: self.import_file(id), all: true };
            // An older smart home doesn't say it.
            if let Some(imported) = self.0.plugins.ask_smart_home::<Option<Imported>>(&import).await? {
                let (automations, mut appliances) = imported.into_parts();
                found.automations = automations;
                // One that still waits for its parts since an earlier import learns what they are called now.
                let known = self.0.plugins.known_old_appliances().await?;
                let is_wanted =
                    |key: &String| known.contains(key) || found.appliances.iter().any(|one| one.key == *key);
                appliances.retain(|one| is_wanted(&one.key));
                self.0.plugins.add_old_appliances(&appliances).await?;
                let has_parts = |one: &OldAppliance| one.parts.iter().any(|part| part.part.is_some());
                found.appliances.retain(|one| appliances.iter().any(|new| new.key == one.key && has_parts(new)));
            }
        }
        self.add_old(&found.automations).await?;
        self.without_done(&mut found.automations).await?;
        *import = None;
        self.clear_imports().await;
        drop(import);
        for (other, saved, called) in connections {
            other.link = self.0.plugins.move_in(by, &other.key, &saved, &called).await.unwrap_or_else(|error| {
                tracing::warn!("{} can't be connected after the import: {error}", other.name);
                Link::Plugin
            });
            match &other.link {
                Link::Failed { why } => tracing::warn!("{} doesn't accept the imported sign-in: {why}", other.name),
                link => tracing::info!(?link, "{} is imported", other.name),
            }
        }
        Ok(found)
    }

    pub(crate) async fn cancel_import(&self, id: Uuid) {
        let mut import = self.0.import.lock().await;
        if import.as_ref().is_some_and(|import| import.id == id) {
            *import = None;
            self.clear_imports().await;
        }
    }
}
