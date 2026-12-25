//! Which folders of this computer the AI may work in, and how freely. It is written down here and nowhere else, so that
//! nobody can change it from outside unless the person has allowed that here.

use std::{
    collections::{HashMap, HashSet},
    fs, io,
    path::{Path, PathBuf},
    sync::Mutex,
};

use hub_client::protocol::ai::Freedom;
use serde::{Deserialize, Serialize};
use tokio::sync::Notify;
use uuid::Uuid;

use crate::lock;

/// What one account has chosen. Several people may use this computer.
pub struct Folders {
    file: PathBuf,
    account: Uuid,
    kept: Mutex<Kept>,
    changed: Notify,
}

#[derive(Default, Serialize, Deserialize)]
struct Kept {
    /// The accounts whose other devices may use this computer.
    #[serde(default)]
    shared: HashSet<Uuid>,
    #[serde(flatten)]
    chosen: HashMap<Uuid, Vec<Chosen>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Chosen {
    pub folder: PathBuf,
    /// What the AI may do there without a question.
    pub freedom: Freedom,
}

/// Every change to a file can be undone here, so nobody has to say yes to each of them unless they want to.
const AT_FIRST: Freedom = Freedom::Files;

impl Folders {
    pub fn open(file: PathBuf, account: Uuid) -> Self {
        let text = fs::read_to_string(&file).unwrap_or_default();
        let kept = Mutex::new(serde_json::from_str(&text).unwrap_or_default());
        Self { file, account, kept, changed: Notify::new() }
    }

    /// Only for a folder that the person has picked just now.
    pub fn choose(&self, folder: &Path) -> io::Result<Chosen> {
        self.change(folder, |known| known.map_or(AT_FIRST, |known| known.freedom))
    }

    pub fn set_freedom(&self, folder: &Path, freedom: Freedom) -> io::Result<Chosen> {
        self.change(folder, |_| freedom)
    }

    /// The AI may not work there any more. Nothing happens to the folder itself.
    pub fn forget(&self, folder: &Path) -> io::Result<()> {
        let mut kept = lock(&self.kept);
        kept.chosen.entry(self.account).or_default().retain(|other| other.folder != folder);
        self.write(&kept)
    }

    /// Whether the other devices of this person may choose folders here, and say how freely the AI works in them.
    pub fn is_shared(&self) -> bool {
        lock(&self.kept).shared.contains(&self.account)
    }

    /// Only for somebody who sits at this computer.
    pub fn share(&self, is_shared: bool) -> io::Result<()> {
        let mut kept = lock(&self.kept);
        if is_shared {
            kept.shared.insert(self.account)
        } else {
            kept.shared.remove(&self.account)
        };
        self.write(&kept)
    }

    fn change(&self, folder: &Path, freedom: impl FnOnce(Option<&Chosen>) -> Freedom) -> io::Result<Chosen> {
        let mut kept = lock(&self.kept);
        let mine = kept.chosen.entry(self.account).or_default();
        let known = mine.iter().position(|other| other.folder == folder).map(|at| mine.remove(at));
        let one = Chosen { folder: folder.to_owned(), freedom: freedom(known.as_ref()) };
        mine.insert(0, one.clone());
        self.write(&kept)?;
        Ok(one)
    }

    fn write(&self, kept: &Kept) -> io::Result<()> {
        if let Some(parent) = self.file.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&self.file, serde_json::to_vec_pretty(kept)?)?;
        self.changed.notify_one();
        Ok(())
    }

    /// Returns once something is different than it was the last time.
    pub(crate) async fn changed(&self) {
        self.changed.notified().await;
    }

    /// The last one that was chosen comes first.
    pub fn mine(&self) -> Vec<Chosen> {
        lock(&self.kept).chosen.get(&self.account).cloned().unwrap_or_default()
    }

    /// Nothing if the person has not chosen this folder.
    pub fn freedom(&self, folder: &Path) -> Option<Freedom> {
        let kept = lock(&self.kept);
        kept.chosen.get(&self.account)?.iter().find(|other| other.folder == folder).map(|one| one.freedom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everybody_has_their_own_folders() {
        let place = tempfile::tempdir().unwrap();
        let (file, [bob, ann]) = (place.path().join("config/folders.json"), [Uuid::now_v7(), Uuid::now_v7()]);
        let of = |account| Folders::open(file.clone(), account);
        of(bob).choose(Path::new("/shop")).unwrap();
        of(bob).set_freedom(Path::new("/shop"), Freedom::Everything).unwrap();
        of(bob).share(true).unwrap();
        of(ann).choose(Path::new("/garden")).unwrap();
        assert_eq!(of(bob).choose(Path::new("/shop")).unwrap().freedom, Freedom::Everything);
        assert!(of(bob).is_shared() && !of(ann).is_shared());
        assert_eq!(of(ann).freedom(Path::new("/shop")), None);
        of(bob).forget(Path::new("/shop")).unwrap();
        of(bob).share(false).unwrap();
        assert!(of(bob).mine().is_empty() && !of(bob).is_shared() && of(ann).mine().len() == 1);
    }
}
