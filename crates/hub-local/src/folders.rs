//! Which folders of this computer the AI may work in, and how freely. It is written down here and nowhere else, so that
//! nobody can change it from outside unless the person has allowed that here.
//!
//! A conversation without such a folder gets one of its own when it makes something. Nothing of the person is in it, so
//! nobody has to choose it. It is only there while something is in it, because nobody needs an empty one.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs, io,
    ops::Deref,
    path::{Path, PathBuf},
    time::SystemTime,
};

use hub_client::protocol::ai::Freedom;
use jiff::{SignedDuration, Timestamp};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tokio::sync::Notify;
use uuid::Uuid;

use crate::place::{inside, is_in_a_hub};

/// What one account has chosen. Several people may use this computer.
pub struct Folders {
    file: PathBuf,
    account: Uuid,
    kept: Mutex<Kept>,
    changed: Notify,
    /// How much happens right now in the folders of conversations.
    inside: Mutex<HashMap<PathBuf, usize>>,
    /// Where new folders go when nobody says anything else.
    documents: PathBuf,
    whose: Whose,
}

/// Whose computer it is, for whoever has these folders.
enum Whose {
    TheirOwn,
    /// It belongs to somebody else at home. Everything of theirs is in this folder, and they can choose none outside of it.
    Borrowed(PathBuf),
    TheHub,
}

#[derive(Default, Serialize, Deserialize)]
struct Kept {
    /// The accounts whose other devices may use this computer.
    #[serde(default)]
    shared: HashSet<Uuid>,
    /// The accounts whose conversations do not get folders of their own here.
    #[serde(default)]
    only_chosen: HashSet<Uuid>,
    /// By account and conversation.
    #[serde(default)]
    own: HashMap<Uuid, BTreeMap<Uuid, Own>>,
    #[serde(flatten)]
    chosen: HashMap<Uuid, Vec<Chosen>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Chosen {
    pub folder: PathBuf,
    /// What the AI may do there without a question.
    pub freedom: Freedom,
}

/// The folder of one conversation.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Own {
    #[serde(flatten)]
    place: Chosen,
    /// Something in it may come from somewhere else than the conversation.
    #[serde(default)]
    has_others: bool,
    /// When something last happened there, to the hour. Only the hub itself keeps this, and the next one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    used: Option<Timestamp>,
    /// What came from the hub, by the way to it from the folder.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    copies: BTreeMap<String, Copied>,
}

/// How a copy looked when it came. If it still does, nobody has worked on it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Copied {
    size: u64,
    changed: SystemTime,
}

impl Copied {
    fn at(place: &Path) -> io::Result<Self> {
        let file = fs::symlink_metadata(place)?;
        Ok(Self { size: file.len(), changed: file.modified()? })
    }
}

/// A folder where the AI may work, for as long as something happens there.
pub(crate) struct Inside<'a> {
    folders: &'a Folders,
    folder: PathBuf,
    is_own: bool,
    /// Something goes on there that nobody waits for.
    pub stays: bool,
}

impl Deref for Inside<'_> {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.folder
    }
}

impl Drop for Inside<'_> {
    fn drop(&mut self) {
        if !self.is_own {
            return;
        }
        let mut inside = self.folders.inside.lock();
        let Some(count) = inside.get_mut(&self.folder) else { return };
        *count -= 1;
        if *count > 0 {
            return;
        }
        inside.remove(&self.folder);
        // Neither goes if there is anything in it.
        if !self.stays && fs::remove_dir(&self.folder).is_ok() {
            let _ = self.folder.parent().map(fs::remove_dir);
        }
    }
}

/// Every change to a file can be undone here, so nobody has to say yes to each of them unless they want to.
const AT_FIRST: Freedom = Freedom::Files;

/// Apple asks before a program gets into the documents, and nobody may be sitting there.
fn documents() -> PathBuf {
    let home = dirs::home_dir().unwrap_or_else(std::env::temp_dir);
    // A Linux without a desktop doesn't say where they are.
    let usual = Some(home.join("Documents")).filter(|usual| usual.is_dir());
    dirs::document_dir().or(usual).filter(|_| !cfg!(target_os = "macos")).unwrap_or(home)
}

impl Folders {
    pub fn open(file: PathBuf, account: Uuid) -> Self {
        let text = fs::read_to_string(&file).unwrap_or_default();
        let kept = Mutex::new(serde_json::from_str(&text).unwrap_or_default());
        let (changed, inside) = (Notify::new(), Mutex::default());
        Self { file, account, kept, changed, inside, documents: documents(), whose: Whose::TheirOwn }
    }

    /// For somebody who only borrows this computer. It is as open to their devices as it can be, because there is nothing
    /// in this space besides what is theirs.
    pub fn of_somebody_else(file: PathBuf, person: Uuid, space: PathBuf) -> Self {
        Self { documents: space.clone(), whose: Whose::Borrowed(space), ..Self::open(file, person) }
    }

    /// The folders of an account on the hub itself. Nobody sits there, and everything else on it belongs to the hub or to
    /// others. So there are only the folders of conversations, and each one is gone together with its conversation.
    pub fn on_the_hub(place: &Path, account: Uuid) -> Self {
        let folders = Self::open(place.join("folders.json"), account).with_documents(place.to_owned());
        Self { whose: Whose::TheHub, ..folders }
    }

    pub(crate) fn is_the_hub(&self) -> bool {
        matches!(self.whose, Whose::TheHub)
    }

    /// The only folder that they can get to, for somebody who only borrows this computer.
    pub(crate) fn space(&self) -> Option<&Path> {
        match &self.whose {
            Whose::Borrowed(space) => Some(space),
            _ => None,
        }
    }

    /// Whether whoever this is may get to a folder at all.
    pub(crate) fn is_in_reach(&self, folder: &Path) -> bool {
        self.space().is_none_or(|space| inside(space, &folder.to_string_lossy()).is_ok())
    }

    /// Makes new folders in another place than where people keep their documents.
    pub fn with_documents(self, documents: PathBuf) -> Self {
        Self { documents, ..self }
    }

    pub(crate) fn documents(&self) -> &Path {
        &self.documents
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
        let mut kept = self.kept.lock();
        kept.chosen.entry(self.account).or_default().retain(|other| other.folder != folder);
        self.write(&kept)
    }

    /// Whether the other devices of this person may choose folders here, and say how freely the AI works in them.
    pub fn is_shared(&self) -> bool {
        self.space().is_some() || self.kept.lock().shared.contains(&self.account)
    }

    /// Only for somebody who sits at this computer.
    pub fn share(&self, is_shared: bool) -> io::Result<()> {
        let mut kept = self.kept.lock();
        if is_shared {
            kept.shared.insert(self.account)
        } else {
            kept.shared.remove(&self.account)
        };
        self.write(&kept)
    }

    /// Whether every conversation can get a folder here, not only those for which the person has chosen one.
    pub fn is_for_every_chat(&self) -> bool {
        self.space().is_some() || !self.kept.lock().only_chosen.contains(&self.account)
    }

    /// Only for somebody who sits at this computer.
    pub fn let_every_chat(&self, work_here: bool) -> io::Result<()> {
        let mut kept = self.kept.lock();
        if work_here {
            kept.only_chosen.remove(&self.account)
        } else {
            kept.only_chosen.insert(self.account)
        };
        self.write(&kept)
    }

    /// Goes into a folder for as long as something happens there. The one of a conversation is made for that if it is not
    /// there.
    pub(crate) fn enter(&self, folder: PathBuf) -> io::Result<Inside<'_>> {
        if !self.is_in_reach(&folder) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        // On the hub itself there are only folders that it has made for conversations.
        if !self.is_the_hub() && is_in_a_hub(&folder) {
            return Err(io::Error::other("This folder belongs to the hub itself"));
        }
        let is_own = self.is_own(&folder);
        if is_own {
            let mut inside = self.inside.lock();
            fs::create_dir_all(&folder)?;
            *inside.entry(folder.clone()).or_default() += 1;
        }
        if self.is_the_hub() {
            self.is_used(&folder, Timestamp::now());
        }
        Ok(Inside { folders: self, folder, is_own, stays: false })
    }

    /// The folder of a conversation, which `make` creates if it has none yet. That gets to know which folders belong to
    /// other ones, because those are not always there.
    pub(crate) fn own(
        &self,
        conversation: Uuid,
        make: impl FnOnce(&HashSet<PathBuf>) -> io::Result<PathBuf>,
    ) -> io::Result<PathBuf> {
        let mut kept = self.kept.lock();
        if let Some(own) = kept.own.get(&self.account).and_then(|own| own.get(&conversation)) {
            return Ok(own.place.folder.clone());
        }
        let taken = kept.own.values().flat_map(BTreeMap::values).map(|own| own.place.folder.clone()).collect();
        let folder = {
            let _nobody_leaves = self.inside.lock();
            make(&taken)?
        };
        let own = kept.own.entry(self.account).or_default();
        let place = Chosen { folder: folder.clone(), freedom: AT_FIRST };
        own.insert(conversation, Own { place, has_others: false, used: None, copies: BTreeMap::new() });
        self.write(&kept)?;
        Ok(folder)
    }

    /// Whether a folder belongs to a conversation, and nothing in it comes from anywhere else.
    pub(crate) fn is_all_own(&self, folder: &Path) -> bool {
        self.with_own(folder, |own| !own.has_others).unwrap_or(false)
    }

    pub(crate) fn is_own(&self, folder: &Path) -> bool {
        self.with_own(folder, |_| ()).is_some()
    }

    pub(crate) fn has_others(&self, folder: &Path) {
        let is_new = self.with_own(folder, |own| !std::mem::replace(&mut own.has_others, true));
        if is_new == Some(true)
            && let Err(error) = self.write(&self.kept.lock())
        {
            tracing::warn!("What is in a folder of a conversation cannot be written down: {error}");
        }
    }

    fn is_used(&self, folder: &Path, now: Timestamp) {
        const PRECISELY: SignedDuration = SignedDuration::from_hours(1);
        let is_known = |own: &mut Own| {
            let is_known = own.used.is_some_and(|used| now.duration_since(used) < PRECISELY);
            if !is_known {
                own.used = Some(now);
            }
            is_known
        };
        if self.with_own(folder, is_known) == Some(false) {
            self.keep_copies();
        }
    }

    /// The hub has put a copy of something into the folder of a conversation.
    pub(crate) fn has_copy(&self, folder: &Path, path: &str) {
        let Ok(copied) = Copied::at(&folder.join(path)) else { return };
        self.with_own(folder, |own| own.copies.insert(path.to_owned(), copied));
        self.keep_copies();
    }

    fn keep_copies(&self) {
        if let Err(error) = self.write(&self.kept.lock()) {
            tracing::warn!("Which copies are in the folders of conversations cannot be written down: {error}");
        }
    }

    /// Deletes copies in folders where nothing has happened since then. The hub still has what they are copies of, and a
    /// small one would be full of them at some point.
    pub(crate) fn delete_copies(&self, unused_since: Timestamp) {
        let mut kept = self.kept.lock();
        // Whoever goes into a folder waits until this is over.
        let inside = self.inside.lock();
        let own = kept.own.get_mut(&self.account).into_iter().flat_map(BTreeMap::values_mut);
        let mut are_gone = false;
        for own in own.filter(|own| !own.copies.is_empty() && own.used.is_none_or(|used| used < unused_since)) {
            let folder = &own.place.folder;
            if inside.contains_key(folder) {
                continue;
            }
            own.copies.retain(|path, copied| {
                let place = folder.join(path);
                let is_as_it_came = Copied::at(&place).is_ok_and(|now| now == *copied);
                is_as_it_came
                    && fs::remove_file(&place)
                        .inspect_err(|error| tracing::warn!("A copy on the hub cannot be deleted: {error}"))
                        .is_err()
            });
            are_gone = true;
        }
        drop(inside);
        if are_gone && let Err(error) = self.write(&kept) {
            tracing::warn!("Which copies are left in the folders of conversations cannot be written down: {error}");
        }
    }

    fn with_own<T>(&self, folder: &Path, act: impl FnOnce(&mut Own) -> T) -> Option<T> {
        let mut kept = self.kept.lock();
        kept.own.get_mut(&self.account)?.values_mut().find(|own| own.place.folder == folder).map(act)
    }

    /// The conversation is gone. What it has made stays where people can find it, but nobody needs an empty folder.
    pub(crate) fn forget_own(&self, conversation: Uuid) {
        let mut kept = self.kept.lock();
        let Some(own) = kept.own.get_mut(&self.account).and_then(|own| own.remove(&conversation)) else { return };
        let folder = own.place.folder;
        let removed = if self.is_the_hub() { fs::remove_dir_all(&folder) } else { fs::remove_dir(&folder) };
        if let Err(error) = removed.or_else(|error| if folder.exists() { Err(error) } else { Ok(()) })
            && self.is_the_hub()
        {
            tracing::error!("What a deleted conversation has made cannot be deleted: {error}");
        }
        if let Err(error) = self.write(&kept) {
            tracing::warn!("A folder of a conversation cannot be forgotten: {error}");
        }
    }

    fn change(&self, folder: &Path, freedom: impl FnOnce(Option<&Chosen>) -> Freedom) -> io::Result<Chosen> {
        if !self.is_in_reach(folder) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let freedom = |known: Option<&Chosen>| match freedom(known) {
            // That is up to whoever owns the computer.
            Freedom::Everything if self.space().is_some() => Freedom::Files,
            freedom => freedom,
        };
        let mut kept = self.kept.lock();
        let mut own = kept.own.get_mut(&self.account).into_iter().flat_map(BTreeMap::values_mut);
        if let Some(own) = own.find(|own| own.place.folder == folder) {
            own.place.freedom = freedom(Some(&own.place));
            let one = own.place.clone();
            self.write(&kept)?;
            return Ok(one);
        }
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
        self.kept.lock().chosen.get(&self.account).cloned().unwrap_or_default()
    }

    /// Every folder where the AI may work, also those of single conversations.
    pub(crate) fn all(&self) -> Vec<PathBuf> {
        let kept = self.kept.lock();
        let chosen = kept.chosen.get(&self.account).into_iter().flatten();
        let own = kept.own.get(&self.account).into_iter().flat_map(BTreeMap::values).map(|own| &own.place);
        chosen.chain(own).map(|one| one.folder.clone()).collect()
    }

    /// Nothing if the AI may not work there.
    pub fn freedom(&self, folder: &Path) -> Option<Freedom> {
        if let Some(freedom) = self.with_own(folder, |own| own.place.freedom) {
            return Some(freedom);
        }
        let kept = self.kept.lock();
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

    #[test]
    fn somebody_else_never_gets_out_of_their_space() {
        let place = tempfile::tempdir().unwrap();
        let (space, elsewhere) = (place.path().join("space"), place.path().join("elsewhere"));
        for folder in [space.join("a"), elsewhere.join("b")] {
            fs::create_dir_all(folder).unwrap();
        }
        let theirs = Folders::of_somebody_else(place.path().join("folders.json"), Uuid::now_v7(), space.clone());
        assert!(theirs.is_shared() && theirs.is_for_every_chat() && theirs.documents() == space);
        assert_eq!(theirs.set_freedom(&space.join("a"), Freedom::Everything).unwrap().freedom, Freedom::Files);
        for outside in [elsewhere.clone(), elsewhere.join("b"), space.join("../elsewhere"), "/".into(), "".into()] {
            let is_space = outside.as_os_str().is_empty();
            assert_eq!(theirs.choose(&outside).is_ok(), is_space, "{outside:?}");
            assert_eq!(theirs.enter(outside.clone()).is_ok(), is_space, "{outside:?}");
        }
        #[cfg(unix)]
        {
            // Not even when a folder that they had chosen leads elsewhere by now.
            fs::remove_dir(space.join("a")).unwrap();
            std::os::unix::fs::symlink(&elsewhere, space.join("a")).unwrap();
            assert!(theirs.freedom(&space.join("a")).is_some() && theirs.enter(space.join("a")).is_err());
        }
    }

    #[test]
    fn a_conversation_keeps_its_folder() {
        let place = tempfile::tempdir().unwrap();
        let (bob, chat, folder) = (Uuid::now_v7(), Uuid::now_v7(), place.path().join("Drawing"));
        let of = |account| Folders::open(place.path().join("folders.json"), account);
        let make = |_: &_| fs::create_dir(&folder).map(|()| folder.clone());
        assert_eq!(of(bob).own(chat, make).unwrap(), folder);
        assert_eq!(of(bob).own(chat, |_| unreachable!()).unwrap(), folder);
        assert!(of(bob).is_all_own(&folder) && of(bob).mine().is_empty() && !of(Uuid::now_v7()).is_own(&folder));
        of(bob).set_freedom(&folder, Freedom::Everything).unwrap();
        of(bob).has_others(&folder);
        assert!(of(bob).freedom(&folder) == Some(Freedom::Everything) && !of(bob).is_all_own(&folder));
        // Nobody misses an empty folder, but what is in one stays.
        let folders = of(bob);
        let (first, second) = (folders.enter(folder.clone()).unwrap(), folders.enter(folder.clone()).unwrap());
        drop(first);
        assert!(folder.exists());
        drop(second);
        assert!(!folder.exists());
        let new = |taken: &HashSet<PathBuf>| {
            Ok(place.path().join(if taken.contains(&folder) { "Drawing (2)" } else { "Drawing" }))
        };
        assert_eq!(folders.own(Uuid::now_v7(), new).unwrap(), place.path().join("Drawing (2)"));
        drop(folders.enter(folder.clone()).unwrap());
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("a.txt"), "a").unwrap();
        of(bob).forget_own(chat);
        assert!(folder.exists() && !of(bob).is_own(&folder));
        of(bob).let_every_chat(false).unwrap();
        assert!(!of(bob).is_for_every_chat() && of(Uuid::now_v7()).is_for_every_chat());
    }

    #[test]
    fn on_the_hub_everything_goes_with_the_conversation() {
        let place = tempfile::tempdir().unwrap();
        let (chat, folder) = (Uuid::now_v7(), place.path().join("Drawing"));
        let folders = Folders::on_the_hub(place.path(), Uuid::now_v7());
        folders.own(chat, |_| fs::create_dir(&folder).map(|()| folder.clone())).unwrap();
        fs::write(folder.join("a.txt"), "a").unwrap();
        folders.forget_own(Uuid::now_v7());
        assert!(folder.join("a.txt").exists());
        folders.forget_own(chat);
        assert!(!folder.exists() && !folders.is_own(&folder));
    }

    #[test]
    fn copies_on_the_hub_go_when_nobody_uses_them() {
        let place = tempfile::tempdir().unwrap();
        let (bob, chat, folder) = (Uuid::now_v7(), Uuid::now_v7(), place.path().join("Drawing"));
        let folders = Folders::on_the_hub(place.path(), bob);
        folders.own(chat, |_| fs::create_dir(&folder).map(|()| folder.clone())).unwrap();
        let inside = folders.enter(folder.clone()).unwrap();
        for name in ["survey.dta", "bills.csv", "sum.txt"] {
            fs::write(folder.join(name), name).unwrap();
        }
        folders.has_copy(&folder, "survey.dta");
        folders.has_copy(&folder, "bills.csv");
        // Somebody works on this one.
        fs::write(folder.join("bills.csv"), "only the ones of June").unwrap();
        let left = || ["survey.dta", "bills.csv", "sum.txt"].map(|name| folder.join(name).exists());
        let later = Timestamp::now() + SignedDuration::from_secs(1);
        folders.delete_copies(later);
        assert_eq!(left(), [true; 3]);
        drop(inside);
        folders.delete_copies(Timestamp::now() - SignedDuration::from_hours(2));
        assert_eq!(left(), [true; 3]);
        Folders::on_the_hub(place.path(), bob).delete_copies(later);
        assert_eq!(left(), [false, true, true]);
    }

    #[test]
    fn nobody_gets_into_what_belongs_to_a_hub() {
        let place = tempfile::tempdir().unwrap();
        let files = place.path().join("hub/files");
        fs::create_dir_all(&files).unwrap();
        let folders = Folders::open(place.path().join("folders.json"), Uuid::now_v7());
        folders.choose(&files).unwrap();
        assert!(folders.enter(files.clone()).is_ok());
        fs::create_dir(place.path().join("hub/secrets")).unwrap();
        fs::write(place.path().join("hub/secrets/identity"), "secret").unwrap();
        assert!(folders.enter(files).is_err());
        assert!(folders.enter(place.path().join("hub")).is_err());
        assert!(folders.enter(place.path().to_owned()).is_ok());
    }
}
