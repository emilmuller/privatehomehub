//! What the rules need from a disk. Each system has its own way to show files that are not there yet.

use std::{io, time::SystemTime};

use crate::place::{Tag, is_litter};

/// A path below the folder, with `/` between the names. The folder itself is empty.
pub type Rel = str;

/// Something on the disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub is_dir: bool,
    /// Stays the same when it is renamed or moved, for as long as it exists.
    pub key: u64,
    /// `None` for what a person or a program put there and the hub does not know yet.
    pub tag: Option<Tag>,
    /// Somebody changed the content since the hub had the same.
    pub changed: bool,
    /// Whether all of the content is on this computer.
    pub whole: bool,
    pub size: u64,
    pub modified: SystemTime,
}

/// Tells whether a file is still what it was when it was opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Version {
    /// Another file may be at the same place by now.
    pub key: u64,
    /// Is another one after each change of the content.
    pub change: i64,
}

/// What is known about a file whose content is still on the hub.
#[derive(Debug, Clone, Copy)]
pub struct Facts {
    pub size: u64,
    pub modified: SystemTime,
}

/// Nothing here replaces or removes what somebody changed. If something is in the way, it fails and is tried again.
///
/// People and programs move things at any time, so another one may be at a path by now. Whatever changes something that
/// is there already takes its key too, and fails with [`io::ErrorKind::NotFound`] if it is not the one that was meant.
pub trait Disk: Send + Sync + 'static {
    /// The key of the folder itself. Another one if somebody deleted it and it was made again.
    fn key(&self) -> io::Result<u64>;

    fn list(&self, folder: &Rel) -> io::Result<Vec<Entry>>;

    /// Where something with this key is by now. `None` if it is not in the folder any more. Folders are read one after
    /// the other, so what somebody moves meanwhile can be missing in all of them, and is still there.
    fn find(&self, key: u64) -> io::Result<Option<String>>;

    fn make_folder(&self, at: &Rel, tag: &Tag) -> io::Result<()>;

    /// Shows files that come from the hub when somebody opens them.
    fn make_files(&self, folder: &Rel, files: &[(String, Tag, Facts)]) -> Vec<io::Result<()>>;

    /// The hub has a newer content. Fails if the one on the disk was changed or is in use.
    fn renew(&self, at: &Rel, key: u64, tag: &Tag, facts: Facts) -> io::Result<()>;

    /// Writes on something what it is. If it still is the version given, the hub has the same content. Without a
    /// version it stays as it is in that respect.
    fn put_tag(&self, at: &Rel, key: u64, tag: &Tag, same_as: Option<Version>) -> io::Result<()>;

    /// Makes it something that the hub does not know.
    fn take_tag(&self, at: &Rel, key: u64) -> io::Result<()>;

    /// Fails if there is something already.
    fn rename(&self, from: &Rel, key: u64, to: &Rel) -> io::Result<()>;

    /// Fails if somebody changed it.
    fn remove_file(&self, at: &Rel, key: u64) -> io::Result<()>;

    /// Fails if there is anything in it but what the system put there.
    fn remove_folder(&self, at: &Rel, key: u64) -> io::Result<()>;

    /// To read all of a file. Fails while another program is still writing it.
    fn open(&self, at: &Rel) -> io::Result<(std::fs::File, Version)>;

    fn version(&self, at: &Rel) -> io::Result<Version>;

    /// Does one thing that somebody asked the system for, such as to keep a file on this computer. `false` if there is
    /// nothing to do. It may take long.
    fn tend(&self) -> bool {
        false
    }
}

/// Another one is at the path by now than the one that was meant.
pub fn moved() -> io::Error {
    io::Error::new(io::ErrorKind::NotFound, "Someone moved it.")
}

/// Somebody changed it, so it stays as it is.
pub fn changed() -> io::Error {
    io::Error::other("Someone changed it.")
}

pub fn join(folder: &Rel, name: &str) -> String {
    if folder.is_empty() { name.into() } else { format!("{folder}/{name}") }
}

pub fn parent(path: &Rel) -> &Rel {
    path.rsplit_once('/').map_or("", |(folder, _)| folder)
}

pub fn name(path: &Rel) -> &str {
    path.rsplit_once('/').map_or(path, |(_, name)| name)
}

/// Takes everything away that the hub has as well. What it does not know stays. `true` if nothing is left.
pub fn clear(disk: &impl Disk, folder: &Rel) -> io::Result<bool> {
    let mut empty = true;
    for entry in disk.list(folder)? {
        let at = join(folder, &entry.name);
        let gone = if entry.is_dir {
            clear(disk, &at)? && disk.remove_folder(&at, entry.key).is_ok()
        } else {
            entry.tag.is_some() && disk.remove_file(&at, entry.key).is_ok()
        };
        empty &= gone || is_litter(&entry.name);
    }
    Ok(empty)
}
