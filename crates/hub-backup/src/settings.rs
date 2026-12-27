use std::{collections::HashMap, fs, io::Write, path::Path};

use anyhow::{Context, ensure};
use hub_blobs::BlobId;
use hub_protocol::{Backup, BackupState, PlaceConfig};
use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use uuid::Uuid;

use crate::recovery_key::Saved;

/// In the folder with the hub's secrets, because it holds the logins of storage services. It is part of the snapshots,
/// so a hub that is brought back knows its other places.
const FILE: &str = "secrets/backups.json";
/// Lies in the folder of a backup. A disk that is not connected must not be mistaken for an empty one.
const MARK: &str = "private-home-hub-backup";

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub targets: Vec<Target>,
    /// Files that are broken at home and in every place that is quick to read.
    pub lost: u64,
    /// The last day, counted from 1970, on which some of the files were read to see if they are still good.
    pub checked_on: i64,
    /// `None` until the owner has shown that they have a copy of the recovery key.
    pub saved: Option<Saved>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Target {
    pub id: Uuid,
    pub name: String,
    pub place: PlaceConfig,
    #[serde(default)]
    pub beside_the_hub: bool,
    #[serde(default)]
    pub state: BackupState,
    /// The files the last snapshot knows about.
    #[serde(default)]
    pub revision: String,
    /// The owner agreed to pay for getting lost files out of this frozen place.
    #[serde(default)]
    pub bring_back: bool,
    /// The owner has just chosen this place for this hub. Whoever wrote there before has to stop.
    #[serde(default)]
    pub is_chosen: bool,
    /// The newest snapshot that came back whole in a test. It stays until another one does.
    #[serde(default)]
    pub proven: Option<Timestamp>,
    /// How many tests in a row have failed.
    #[serde(default)]
    pub failed_tests: u32,
}

impl Settings {
    pub fn load(data: &Path) -> anyhow::Result<Self> {
        load(data, FILE)
    }

    pub fn save(&self, data: &Path) -> anyhow::Result<()> {
        save(self, data, FILE)
    }
}

pub fn load<T: Default + DeserializeOwned>(data: &Path, file: &str) -> anyhow::Result<T> {
    if data.join(file).exists() { read(data, file) } else { Ok(T::default()) }
}

pub fn read<T: DeserializeOwned>(data: &Path, file: &str) -> anyhow::Result<T> {
    let path = data.join(file);
    serde_json::from_slice(&fs::read(&path)?).with_context(|| format!("{} is damaged", path.display()))
}

pub fn save(settings: &impl Serialize, data: &Path, file: &str) -> anyhow::Result<()> {
    let path = data.join(file);
    let folder = path.parent().context("the file is in a folder")?;
    // Appears complete or not at all, and only for the hub's own user.
    let mut file = tempfile::NamedTempFile::new_in(folder)?;
    file.write_all(&serde_json::to_vec_pretty(settings)?)?;
    file.as_file().sync_all()?;
    file.persist(&path)?;
    Ok(())
}

impl Target {
    pub fn new(name: String, place: PlaceConfig) -> Self {
        Self {
            id: Uuid::now_v7(),
            name,
            place,
            beside_the_hub: false,
            state: BackupState::default(),
            revision: String::new(),
            bring_back: false,
            is_chosen: true,
            proven: None,
            failed_tests: 0,
        }
    }

    /// Its id says that.
    pub fn added(&self) -> Option<Timestamp> {
        let (seconds, _) = self.id.get_timestamp()?.to_unix();
        Timestamp::from_second(seconds as i64).ok()
    }

    /// Something can keep a run from ever coming to an end, such as a disk that no longer answers. Then nothing says that
    /// there is a problem, but there would have been a snapshot.
    pub fn is_stuck(&self, now: Timestamp) -> bool {
        const LONG: SignedDuration = SignedDuration::from_hours(48);
        let last = self.state.databases_at.max(self.added());
        last.is_some_and(|last| now.duration_since(last) > LONG) && self.state.waits_until.is_none()
    }

    pub fn show(&self) -> Backup {
        Backup {
            id: self.id,
            name: self.name.clone(),
            place: self.place.to_string(),
            frozen: self.place.is_frozen(),
            on_a_disk: matches!(self.place, PlaceConfig::Folder(_)),
            beside_the_hub: self.beside_the_hub,
            state: self.state.clone(),
        }
    }

    /// Says which files are there, with their sizes, and how many are not.
    pub fn count(&mut self, copies: &HashMap<BlobId, u64>, waiting: u64) {
        let state = &mut self.state;
        (state.files, state.bytes, state.waiting) = (copies.len() as u64, copies.values().sum(), waiting);
    }

    /// Marks a folder as the place of this backup.
    pub async fn claim(&self) -> anyhow::Result<()> {
        if let PlaceConfig::Folder(folder) = &self.place {
            tokio::fs::write(folder.path.join(MARK), self.id.to_string()).await?;
        }
        Ok(())
    }

    pub fn ensure_connected(&self) -> anyhow::Result<()> {
        if let PlaceConfig::Folder(folder) = &self.place {
            let mark = mark(&folder.path);
            ensure!(mark.is_some(), "The disk isn't connected");
            ensure!(mark == Some(self.id), "This folder now has a different backup");
        }
        Ok(())
    }
}

/// What is stored is sealed before it is sent, but over plain HTTP anybody on the way could read the login.
pub fn ensure_secure(place: &PlaceConfig) -> anyhow::Result<()> {
    let address = match place {
        PlaceConfig::Folder(_) => return Ok(()),
        PlaceConfig::S3(s3) => s3.endpoint.as_deref().unwrap_or("https://amazonaws.com"),
        PlaceConfig::WebDav(dav) => &dav.url,
    };
    let is_secure = address.trim_start().to_ascii_lowercase().starts_with("https://");
    ensure!(
        is_secure || hub_internet::is_at_home(address),
        "This address isn't secure. Use one that starts with https://"
    );
    Ok(())
}

/// Which backup a folder belongs to.
pub fn mark(folder: &Path) -> Option<Uuid> {
    fs::read_to_string(folder.join(MARK)).ok()?.trim().parse().ok()
}

#[cfg(test)]
mod tests {
    use hub_protocol::Folder;

    use super::*;

    #[test]
    fn a_backup_without_a_snapshot_for_days_is_stuck() {
        let mut target = Target::new("Disk".into(), PlaceConfig::Folder(Folder { path: "/media/disk".into() }));
        let now = Timestamp::now();
        let later = |hours| now + SignedDuration::from_hours(hours);
        assert!(!target.is_stuck(later(24)) && target.is_stuck(later(72)));
        target.state.databases_at = Some(later(48));
        assert!(!target.is_stuck(later(72)) && target.is_stuck(later(120)));
        // It says itself what it waits for.
        target.state.waits_until = Some(later(125));
        assert!(!target.is_stuck(later(120)));
    }
}
