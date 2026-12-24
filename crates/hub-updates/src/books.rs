use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::Mutex,
};

use hub_release::{Release, Sealed, Version, version};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};

/// What the hub remembers about new versions. In files, because it has nothing to do with the family.
pub struct Books {
    folder: PathBuf,
    known: Mutex<Known>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Known {
    #[serde(default = "yes")]
    pub automatic: bool,
    #[serde(default)]
    pub looked_at: Option<Timestamp>,
    /// This version is unpacked and checked.
    #[serde(default)]
    pub ready: Option<Version>,
    #[serde(default)]
    pub ready_at: Option<Timestamp>,
}

fn yes() -> bool {
    true
}

const BOOK: &str = "book.json";
/// The newest release that the hub knows of.
const NEWEST: &str = "newest.json";
/// The release that this hub comes from. Apps get theirs with it.
const THIS: &str = "this.json";

impl Books {
    pub fn open(folder: &Path) -> io::Result<Self> {
        fs::create_dir_all(folder)?;
        let known = read(&folder.join(BOOK)).unwrap_or_else(|| serde_json::from_str("{}").expect("all have defaults"));
        let this = Self { folder: folder.to_owned(), known: Mutex::new(known) };
        // This hub is what was new until a moment ago.
        if this.newest().is_some_and(|release| release.version == version()) {
            fs::rename(folder.join(NEWEST), folder.join(THIS))?;
        }
        Ok(this)
    }

    pub fn read(&self) -> Known {
        self.known.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn change(&self, change: impl FnOnce(&mut Known)) -> anyhow::Result<()> {
        let mut known = self.known.lock().unwrap_or_else(|e| e.into_inner());
        change(&mut known);
        Ok(write(&self.folder.join(BOOK), &*known)?)
    }

    pub fn newest(&self) -> Option<Release> {
        read::<Sealed>(&self.folder.join(NEWEST))?.open().ok()
    }

    pub fn set_newest(&self, sealed: &Sealed) -> io::Result<()> {
        write(&self.folder.join(NEWEST), sealed)
    }

    pub fn this(&self) -> Option<Release> {
        self.this_sealed()?.open().ok()
    }

    pub fn this_sealed(&self) -> Option<Sealed> {
        let sealed: Sealed = read(&self.folder.join(THIS))?;
        sealed.open().ok().filter(|release| release.version == version())?;
        Some(sealed)
    }

    pub fn set_this(&self, sealed: &Sealed) -> io::Result<()> {
        write(&self.folder.join(THIS), sealed)
    }

    /// Where the apps are that devices at home have asked for.
    pub fn packages(&self) -> PathBuf {
        self.folder.join("packages")
    }
}

fn read<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

fn write(path: &Path, content: &impl Serialize) -> io::Result<()> {
    let new = path.with_extension("new");
    fs::write(&new, serde_json::to_vec_pretty(content)?)?;
    fs::rename(new, path)
}
