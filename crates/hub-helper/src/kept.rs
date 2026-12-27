use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

use anyhow::Context;
use hub_client::{SavedWorker, Worker};

/// Of the folder with everything the helper keeps, and of the program in the settings of the computer.
pub const NAME: &str = "private-home-hub-helper";
/// What the helper remembers. It contains the key with which this computer is somebody's, so only they can read it.
pub struct Kept {
    folder: PathBuf,
    /// Whether this is only to try something out, beside the helper that really works here.
    pub is_trial: bool,
}

impl Kept {
    pub fn open(elsewhere: Option<PathBuf>) -> anyhow::Result<Self> {
        let is_trial = elsewhere.is_some();
        let folder = match elsewhere {
            Some(folder) => std::path::absolute(folder)?,
            None => dirs::data_local_dir().context("this user has no folder for programs")?.join(NAME),
        };
        fs::create_dir_all(&folder).with_context(|| format!("Couldn't create {}", folder.display()))?;
        #[cfg(unix)]
        fs::set_permissions(&folder, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
        Ok(Self { folder, is_trial })
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    fn file(&self) -> PathBuf {
        self.folder.join("computer.json")
    }

    /// Nothing if this computer is nobody's.
    pub fn worker(&self) -> anyhow::Result<Option<Worker>> {
        Ok(self.saved()?.map(Worker::restore).transpose()?)
    }

    fn saved(&self) -> anyhow::Result<Option<SavedWorker>> {
        match fs::read(self.file()) {
            Ok(saved) => Ok(Some(serde_json::from_slice(&saved).context("The saved connection is damaged")?)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    pub fn save(&self, worker: &Worker) -> anyhow::Result<()> {
        let new = worker.save();
        if self.saved().ok().flatten().as_ref() == Some(&new) {
            return Ok(());
        }
        // Nobody else can read a new file of this kind, and it is there as a whole or not at all.
        let mut file = tempfile::NamedTempFile::new_in(&self.folder)?;
        file.write_all(&serde_json::to_vec(&new)?)?;
        file.as_file().sync_all()?;
        file.persist(self.file())?;
        Ok(())
    }

    pub fn forget(&self) -> anyhow::Result<()> {
        match fs::remove_file(self.file()) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.into()),
            _ => Ok(()),
        }
    }
}
