//! How files were before the AI changed them, so that everything can be undone.
//!
//! What the tools for files change is known exactly. Commands can change anything, so the folder is looked at before
//! and after them: whatever differs in between was the command. The contents are kept in a file of the app, not in the
//! folder, each only once and packed.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant, UNIX_EPOCH},
};

use hub_client::protocol::ai::{
    computer::{ChangeKind, FileChange},
    computers::{Step, Undone},
};
use jiff::{SignedDuration, Timestamp};
use parking_lot::Mutex;
use redb::{Database, ReadableDatabase, ReadableTable, TableDefinition, WriteTransaction};
use serde::{Deserialize, Serialize};

use crate::{
    diff::{self, Changes},
    files,
    place::{inside, name, to_change, walk},
};

/// Packed, by their hash.
const CONTENTS: TableDefinition<&[u8; 32], &[u8]> = TableDefinition::new("contents");
/// How each file of a folder was when it was looked at the last time.
const KNOWN: TableDefinition<(&str, &str), (u64, u64, &[u8; 32])> = TableDefinition::new("known");
const STEPS: TableDefinition<&str, &[u8]> = TableDefinition::new("steps");

/// In a folder with more files than this, only what the tools for files do can be undone.
const MOST_FILES: usize = 30_000;
/// Larger files are not kept, so they cannot be brought back.
pub const LARGEST_FILE: u64 = 8 * 1024 * 1024;
const TOO_LARGE: Hash = [0; 32];
/// What some steps can say together about what they changed, in characters.
const LONGEST_OF_ALL_STEPS: usize = 2_000_000;
const KEPT_FOR: SignedDuration = SignedDuration::from_hours(30 * 24);

type Hash = [u8; 32];

fn key(step: &Step) -> String {
    format!("{}/{}", step.conversation, step.call)
}

#[derive(Serialize, Deserialize)]
struct Kept {
    at: Timestamp,
    /// Where the files are. Empty for what was kept before this was written down.
    #[serde(default)]
    folder: PathBuf,
    files: Vec<KeptFile>,
    #[serde(default)]
    undone: bool,
}

#[derive(Serialize, Deserialize)]
struct KeptFile {
    path: String,
    /// Nothing when it was not there.
    before: Option<Hash>,
    after: Option<Hash>,
}

/// What is in a file.
#[derive(Debug, Clone, Copy)]
pub enum Content<'a> {
    Known(&'a [u8]),
    /// It is not kept, so it cannot be brought back.
    TooLarge,
}

struct Difference {
    path: String,
    before: Option<Hash>,
    /// With the content, unless it is too large.
    after: Option<(Hash, Vec<u8>)>,
}

/// What a command has done.
#[derive(Debug)]
pub struct Changed {
    pub folder: PathBuf,
    /// By their paths in there.
    pub changes: Vec<FileChange>,
    /// Something was changed there as well, which nobody can undo.
    pub lost: Vec<PathBuf>,
}

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct Trouble(String);

/// The innermost folder that both are in.
fn around(one: &Path, other: &Path) -> Option<PathBuf> {
    one.ancestors().find(|folder| other.starts_with(folder)).map(ToOwned::to_owned)
}

macro_rules! from {
    ($($error:ty),*) => {
        $(impl From<$error> for Trouble {
            fn from(error: $error) -> Self {
                Self(error.to_string())
            }
        })*
    };
}
from!(
    redb::DatabaseError,
    redb::TransactionError,
    redb::TableError,
    redb::StorageError,
    redb::CommitError,
    serde_json::Error,
    std::io::Error,
    String
);

type Result<T> = std::result::Result<T, Trouble>;

/// An app that has just been closed may still hold its book for a moment.
const WAITS_FOR_BOOK: Duration = Duration::from_secs(2);

/// Opens a book of the app, and makes it if there is none.
pub(crate) fn open_book(file: &Path) -> Result<Database> {
    if let Some(folder) = file.parent() {
        fs::create_dir_all(folder)?;
    }
    let until = Instant::now() + WAITS_FOR_BOOK;
    loop {
        match Database::create(file) {
            Err(redb::DatabaseError::DatabaseAlreadyOpen) if Instant::now() < until => {
                std::thread::sleep(Duration::from_millis(20));
            }
            book => return Ok(book?),
        }
    }
}

pub struct History {
    book: Database,
    /// Looking at a folder and going back are one after another.
    turn: Mutex<()>,
}

impl History {
    pub fn open(file: &Path) -> Result<Self> {
        let book = open_book(file)?;
        let write = book.begin_write()?;
        write.open_table(CONTENTS)?;
        write.open_table(KNOWN)?;
        write.open_table(STEPS)?;
        write.commit()?;
        let history = Self { book, turn: Mutex::default() };
        history.forget_old(Timestamp::now() - KEPT_FOR)?;
        Ok(history)
    }

    /// Remembers one file that a step has changed.
    pub fn keep(&self, step: &Step, folder: &Path, path: &str, before: Option<&[u8]>, after: Option<&[u8]>) {
        self.keep_all(step, folder, &[(path, before.map(Content::Known), after.map(Content::Known))]);
    }

    /// The same for several files, each with how it was before and how it is now.
    pub fn keep_all(&self, step: &Step, folder: &Path, files: &[(&str, Option<Content>, Option<Content>)]) {
        let _turn = self.turn.lock();
        let keep = || -> Result<()> {
            let write = self.book.begin_write()?;
            let hash = |content: Option<Content>| match content {
                Some(Content::Known(bytes)) => put_away(&write, bytes).map(Some),
                Some(Content::TooLarge) => Ok(Some(TOO_LARGE)),
                None => Ok(None),
            };
            let kept = files.iter().map(|(path, before, after)| {
                Ok(KeptFile { path: (*path).into(), before: hash(*before)?, after: hash(*after)? })
            });
            let kept = kept.collect::<Result<Vec<_>>>()?;
            now_known(&write, folder, kept.iter().map(|file| (file.path.as_str(), file.after)))?;
            add(&write, step, folder, kept)?;
            write.commit()?;
            Ok(())
        };
        if let Err(error) = keep() {
            tracing::warn!("A change of the AI cannot be undone later: {error}");
        }
    }

    /// Before a command. What has changed since the last time was somebody else. Returns whether nothing has.
    pub fn look(&self, folder: &Path) -> bool {
        let _turn = self.turn.lock();
        match self.differences(folder) {
            Ok(differences) => differences.is_some_and(|differences| differences.is_empty()),
            Err(error) => {
                tracing::debug!("What commands change in this folder cannot be seen: {error}");
                false
            }
        }
    }

    /// After a command. Returns what it has changed in one of these folders, or in several, and then in the folder that
    /// all of them are in.
    pub fn look_again(&self, folders: &[PathBuf], step: &Step) -> Option<Changed> {
        let _turn = self.turn.lock();
        let look = || -> Result<Option<Changed>> {
            let mut found: Option<(PathBuf, Vec<Difference>)> = None;
            let mut lost = Vec::new();
            for folder in folders {
                let differences = match self.differences(folder) {
                    Ok(differences) => differences.unwrap_or_default(),
                    Err(error) => {
                        tracing::debug!("What a command changes in a folder cannot be seen: {error}");
                        continue;
                    }
                };
                if differences.is_empty() {
                    continue;
                }
                found = match found {
                    None => Some((folder.clone(), differences)),
                    Some((first, mut all)) => match around(&first, folder) {
                        Some(whole) => {
                            let named = |of: &Path, list: Vec<Difference>| {
                                let way = name(&whole, of);
                                let path =
                                    |path: &str| if way.is_empty() { path.into() } else { format!("{way}/{path}") };
                                list.into_iter()
                                    .map(|one| Difference { path: path(&one.path), ..one })
                                    .collect::<Vec<_>>()
                            };
                            all = named(&first, all);
                            all.extend(named(folder, differences));
                            Some((whole, all))
                        }
                        // Such as two drives of Windows.
                        None => {
                            lost.push(folder.clone());
                            Some((first, all))
                        }
                    },
                };
            }
            let Some((folder, differences)) = found else { return Ok(None) };
            let files = differences.iter().map(|now| KeptFile {
                path: now.path.clone(),
                before: now.before,
                after: now.after.as_ref().map(|(hash, _)| *hash),
            });
            let write = self.book.begin_write()?;
            add(&write, step, &folder, files.collect())?;
            write.commit()?;
            let mut changes = Changes::none();
            for now in differences {
                if changes.is_full() {
                    break;
                }
                let before = now.before.map(|hash| self.content(&hash)).transpose()?;
                let before = before.map(Option::unwrap_or_default);
                changes.add(now.path, before.as_deref(), now.after.as_ref().map(|(_, bytes)| &bytes[..]));
            }
            Ok(Some(Changed { folder, changes: changes.shown, lost }))
        };
        look().unwrap_or_else(|error| {
            tracing::warn!("What a command has changed cannot be seen: {error}");
            None
        })
    }

    /// Compares the folder with how it was the last time, and remembers how it is now. Nothing when it was never looked
    /// at before.
    fn differences(&self, folder: &Path) -> Result<Option<Vec<Difference>>> {
        let root = inside(folder, "")?;
        let place = root.to_string_lossy();
        let mut known: HashMap<String, (u64, u64, Hash)> = HashMap::new();
        for row in self.book.begin_read()?.open_table(KNOWN)?.range((&*place, "")..)? {
            let (key, value) = row?;
            if key.value().0 != place {
                break;
            }
            let (size, changed, hash) = value.value();
            known.insert(key.value().1.to_owned(), (size, changed, *hash));
        }
        // An empty name says that somebody was here before.
        let is_first = known.remove("").is_none();

        let mut now = Vec::new();
        for entry in walk(&root).build().flatten() {
            let Ok(about) = entry.metadata() else { continue };
            if !about.is_file() {
                continue;
            }
            if now.len() == MOST_FILES {
                return Err(Trouble("there are too many files in it".into()));
            }
            let changed = about.modified().ok().and_then(|time| time.duration_since(UNIX_EPOCH).ok());
            let changed = changed.map_or(0, |time| time.as_nanos() as u64);
            now.push((name(&root, entry.path()), entry.into_path(), about.len(), changed));
        }
        let mut differences = Vec::new();
        let write = self.book.begin_write()?;
        {
            let mut table = write.open_table(KNOWN)?;
            table.insert((&*place, ""), (0, 0, &TOO_LARGE))?;
            for (path, file, size, changed) in now {
                let before = known.remove(&path);
                if before.is_some_and(|(old_size, old_changed, _)| old_size == size && old_changed == changed) {
                    continue;
                }
                let bytes = if size > LARGEST_FILE { None } else { Some(fs::read(&file)) };
                let (hash, bytes) = match bytes {
                    // It may be gone again, or locked by another program.
                    Some(Err(_)) => continue,
                    Some(Ok(bytes)) => (put_away(&write, &bytes)?, bytes),
                    None => (TOO_LARGE, Vec::new()),
                };
                table.insert((&*place, &*path), (size, changed, &hash))?;
                let before = before.map(|(_, _, hash)| hash);
                if before != Some(hash) || hash == TOO_LARGE {
                    differences.push(Difference { path, before, after: Some((hash, bytes)) });
                }
            }
            for (path, (_, _, hash)) in known {
                table.remove((&*place, &*path))?;
                differences.push(Difference { path, before: Some(hash), after: None });
            }
        }
        write.commit()?;
        differences.sort_by(|one, other| one.path.cmp(&other.path));
        Ok((!is_first).then_some(differences))
    }

    fn content(&self, hash: &Hash) -> Result<Option<Vec<u8>>> {
        let table = self.book.begin_read()?.open_table(CONTENTS)?;
        let packed = table.get(hash)?;
        Ok(packed.map(|packed| zstd::decode_all(packed.value())).transpose()?)
    }

    /// Whether these steps have something to undo, and whether that has happened already.
    pub fn is_undone(&self, step: &Step) -> Option<bool> {
        self.kept(step).ok().flatten().map(|kept| kept.undone)
    }

    /// Whether all of these steps have changed something in this folder.
    pub fn were_in(&self, folder: &Path, steps: &[Step]) -> bool {
        steps.iter().all(|step| self.kept(step).ok().flatten().is_some_and(|kept| kept.folder == folder))
    }

    fn kept(&self, step: &Step) -> Result<Option<Kept>> {
        let table = self.book.begin_read()?.open_table(STEPS)?;
        let kept = table.get(key(step).as_str())?;
        Ok(kept.map(|kept| serde_json::from_slice(kept.value())).transpose()?)
    }

    /// What these steps did together, as one change for each file. Nothing about files that are too large to be kept.
    pub fn together(&self, steps: &[Step]) -> Result<Vec<FileChange>> {
        let mut all = steps.iter().filter_map(|step| self.kept(step).transpose()).collect::<Result<Vec<_>>>()?;
        all.sort_by_key(|kept| kept.at);
        let mut files: BTreeMap<String, (Option<Hash>, Option<Hash>)> = BTreeMap::new();
        for file in all.into_iter().flat_map(|kept| kept.files) {
            files.entry(file.path).or_insert((file.before, file.after)).1 = file.after;
        }
        let content = |hash: Option<Hash>| hash.map(|hash| self.content(&hash)).transpose().map(Option::flatten);
        let mut changes = Vec::new();
        let mut room = LONGEST_OF_ALL_STEPS;
        for (path, (before, after)) in files {
            if before == after || [before, after].contains(&Some(TOO_LARGE)) {
                continue;
            }
            // Somebody who has copied a whole project wants to see which files came, not each line of them.
            if room == 0 {
                changes.push(diff::only_named(path, before.is_some(), after.is_some()));
                continue;
            }
            let change = diff::change(path, content(before)?.as_deref(), content(after)?.as_deref());
            room = room.saturating_sub(change.diff.len());
            changes.push(change);
        }
        Ok(changes)
    }

    /// Puts files back to how they were before these steps, or with `again` to how they were after them. Either all of
    /// it happens or nothing. `anyway` is for somebody who has seen what they would lose.
    pub fn undo(&self, folder: &Path, steps: &[Step], again: bool, anyway: bool) -> Result<Undone> {
        let _turn = self.turn.lock();
        let mut all = Vec::new();
        for step in steps {
            if let Some(kept) = self.kept(step)?.filter(|kept| kept.undone == again) {
                all.push((step, kept));
            }
        }
        all.sort_by_key(|(_, kept)| kept.at);
        // What each file should be now, and what it becomes.
        let mut files: HashMap<&str, (Option<Hash>, Option<Hash>)> = HashMap::new();
        for file in all.iter().flat_map(|(_, kept)| &kept.files) {
            let first = files.entry(&file.path).or_insert((file.before, file.after));
            first.1 = file.after;
        }
        let mut changed = Vec::new();
        let mut plan = Vec::new();
        for (path, (before, after)) in files {
            let (from, to) = if again { (before, after) } else { (after, before) };
            let place = to_change(folder, path)?;
            let now = match fs::read(&place) {
                Ok(bytes) => Some(hash_of(&bytes)),
                Err(_) => None,
            };
            if now == to {
                continue;
            }
            if now != from && from != Some(TOO_LARGE) {
                changed.push(path.to_owned());
            }
            let content = match to {
                None => None,
                Some(hash) => match self.content(&hash)? {
                    Some(content) => Some(content),
                    None => return Err(Trouble(format!("{path} is too large, so it wasn't backed up"))),
                },
            };
            plan.push((path.to_owned(), place, content));
        }
        if !changed.is_empty() && !anyway {
            changed.sort();
            return Ok(Undone::ChangedSince(changed));
        }
        for (path, place, content) in &plan {
            match content {
                Some(content) => files::put(place, path, content)?,
                None if place.exists() => fs::remove_file(place)?,
                None => {}
            }
        }
        let write = self.book.begin_write()?;
        let now = |content: &Option<Vec<u8>>| content.as_deref().map(hash_of);
        now_known(&write, folder, plan.iter().map(|(path, _, content)| (path.as_str(), now(content))))?;
        for (step, mut kept) in all {
            kept.undone = !again;
            write.open_table(STEPS)?.insert(key(step).as_str(), serde_json::to_vec(&kept)?.as_slice())?;
        }
        write.commit()?;
        let mut done: Vec<String> = plan.into_iter().map(|(path, ..)| path).collect();
        done.sort();
        Ok(Undone::Done(done))
    }

    fn forget_old(&self, before: Timestamp) -> Result<()> {
        let write = self.book.begin_write()?;
        {
            let mut steps = write.open_table(STEPS)?;
            let mut old = Vec::new();
            let mut needed: HashSet<Hash> = HashSet::new();
            for row in steps.iter()? {
                let (key, kept) = row?;
                match serde_json::from_slice::<Kept>(kept.value()) {
                    Ok(kept) if kept.at >= before => {
                        needed.extend(kept.files.iter().flat_map(|file| [file.before, file.after]).flatten());
                    }
                    _ => old.push(key.value().to_owned()),
                }
            }
            if old.is_empty() {
                return Ok(());
            }
            for key in old {
                steps.remove(key.as_str())?;
            }
            for row in write.open_table(KNOWN)?.iter()? {
                needed.insert(*row?.1.value().2);
            }
            write.open_table(CONTENTS)?.retain(|hash, _| needed.contains(hash))?;
        }
        write.commit()?;
        Ok(())
    }
}

fn hash_of(bytes: &[u8]) -> Hash {
    if bytes.len() as u64 > LARGEST_FILE { TOO_LARGE } else { *blake3::hash(bytes).as_bytes() }
}

fn put_away(write: &WriteTransaction, bytes: &[u8]) -> Result<Hash> {
    let hash = hash_of(bytes);
    let mut contents = write.open_table(CONTENTS)?;
    if hash != TOO_LARGE && contents.get(&hash)?.is_none() {
        contents.insert(&hash, zstd::encode_all(bytes, 3)?.as_slice())?;
    }
    Ok(hash)
}

/// These files are like this now, and nobody else has done that. Does nothing in a folder that was never looked at.
fn now_known<'a>(
    write: &WriteTransaction,
    folder: &Path,
    files: impl IntoIterator<Item = (&'a str, Option<Hash>)>,
) -> Result<()> {
    let root = inside(folder, "")?;
    let place = root.to_string_lossy();
    let mut known = write.open_table(KNOWN)?;
    if known.get((&*place, ""))?.is_none() {
        return Ok(());
    }
    for (path, hash) in files {
        // Without its size and time, the next look compares what is in it.
        match hash {
            Some(hash) => drop(known.insert((&*place, path), (0, 0, &hash))?),
            None => drop(known.remove((&*place, path))?),
        }
    }
    Ok(())
}

/// A command in the background can go on changing files after its step.
fn add(write: &WriteTransaction, step: &Step, folder: &Path, files: Vec<KeptFile>) -> Result<()> {
    let mut steps = write.open_table(STEPS)?;
    let key = key(step);
    let old = steps.get(key.as_str())?.map(|kept| serde_json::from_slice::<Kept>(kept.value())).transpose()?;
    let folder = folder.to_owned();
    let mut kept = old.unwrap_or(Kept { at: Timestamp::now(), folder, files: Vec::new(), undone: false });
    for file in files {
        match kept.files.iter_mut().find(|other| other.path == file.path) {
            Some(other) => other.after = file.after,
            None => kept.files.push(file),
        }
    }
    steps.insert(key.as_str(), serde_json::to_vec(&kept)?.as_slice())?;
    Ok(())
}

/// In a few words, for the AI: `Changed: a.rs (+3 −1), b.rs is new`.
pub fn in_words(changes: &[FileChange]) -> String {
    const MOST: usize = 30;
    let words = changes.iter().take(MOST).map(|change| match change.kind {
        ChangeKind::Created => format!("{} is new", change.path),
        ChangeKind::Deleted => format!("{} is gone", change.path),
        ChangeKind::Changed => format!("{} (+{} −{})", change.path, change.added, change.removed),
    });
    let mut words = words.collect::<Vec<_>>().join(", ");
    if changes.len() > MOST {
        words += &format!(" and {} more", changes.len() - MOST);
    }
    words
}
