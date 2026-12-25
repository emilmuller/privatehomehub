use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

use anyhow::Context;
use hub_client::{SavedWorker, Worker};

/// Of the folder with everything the helper keeps, and of the program in the settings of the computer.
pub const NAME: &str = "private-home-hub-helper";
/// Names another folder, to try something out.
const ELSEWHERE: &str = "HOMEHUB_HELPER_DATA";

/// What the helper remembers. It contains the key with which this computer is somebody's, so only they can read it.
pub struct Kept {
    folder: PathBuf,
}

impl Kept {
    pub fn open() -> anyhow::Result<Self> {
        let folder = match std::env::var_os(ELSEWHERE) {
            Some(folder) => folder.into(),
            None => dirs::data_local_dir().context("this user has no folder for programs")?.join(NAME),
        };
        fs::create_dir_all(&folder).with_context(|| format!("Couldn't create {}", folder.display()))?;
        #[cfg(unix)]
        fs::set_permissions(&folder, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
        Ok(Self { folder })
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
