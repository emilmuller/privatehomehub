//! What the AI has in front of it in one conversation.

use std::{
    collections::{HashMap, HashSet, VecDeque},
    ops::Range,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use tokio::sync::RwLock;
use uuid::Uuid;

use crate::{
    diff::{Hunk, moved, moved_by},
    lock,
};

/// The AI may still count in what it saw this many changes ago.
const VERSIONS: usize = 12;
const MOST_FILES: usize = 200;
/// Remembering larger files is not worth the room.
const LARGEST: usize = 2 * 1024 * 1024;

/// A text that a file had.
#[derive(Clone)]
struct Version {
    text: Arc<str>,
    /// The answer that brought it up. While the AI wrote that one, it did not know this text yet.
    answer: Uuid,
    known: Known,
    /// What is different from the version before, when that is known exactly.
    change: Option<Hunk>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Known {
    /// It does not count in anything older once it has seen all of it.
    Read,
    /// The AI has made it out of the one before.
    Made,
    /// Somebody else has made it, and the AI has not looked.
    No,
}

/// What the AI may have counted in while it wrote an answer.
pub struct Seen {
    /// The newest first.
    versions: Vec<Version>,
    answer: Uuid,
    /// The same answer has changed the file already, so nobody can have counted in how it is now.
    pub is_changed: bool,
}

impl Seen {
    /// The versions from before the answer that the AI may still count in, with their places in the list.
    pub fn texts(&self) -> impl Iterator<Item = (usize, &str)> {
        known(&self.versions, self.answer).map(|(at, version)| (at, &*version.text))
    }

    /// Where lines of one of these versions are in the text the file has now.
    pub fn moved(&self, version: usize, now: &str, mut lines: Range<usize>) -> Option<Range<usize>> {
        if *self.versions[version].text == *now {
            return Some(lines);
        }
        for pair in self.versions[..=version].windows(2).rev() {
            lines = match &pair[0].change {
                Some(change) => moved_by([change.clone()], lines)?,
                None => moved(&pair[1].text, &pair[0].text, lines)?,
            };
        }
        let newest = &self.versions[0].text;
        if **newest == *now { Some(lines) } else { moved(newest, now, lines) }
    }
}

fn known<'a>(
    versions: impl IntoIterator<Item = &'a Version>,
    answer: Uuid,
) -> impl Iterator<Item = (usize, &'a Version)> {
    let before = versions.into_iter().enumerate();
    let mut before = before.filter(move |(_, version)| version.answer != answer && version.known != Known::No);
    let mut is_done = false;
    let until_read = std::iter::from_fn(move || {
        let next = before.next().filter(|_| !is_done)?;
        is_done = next.1.known == Known::Read;
        Some(next)
    });
    until_read.take(VERSIONS)
}

#[derive(Default)]
pub struct Desk {
    /// Whoever changes something is alone, in the order in which the hub has asked. The others can go side by side.
    pub turn: Arc<RwLock<()>>,
    /// The newest first.
    seen: Mutex<HashMap<PathBuf, VecDeque<Version>>>,
    /// The files with rules that the AI has got.
    told: Mutex<HashSet<PathBuf>>,
}

/// Without the invisible mark at the beginning, which says nothing and would only confuse.
fn plain(text: &str) -> Arc<str> {
    text.strip_prefix('\u{feff}').unwrap_or(text).into()
}

impl Desk {
    pub fn has_read(&self, place: &Path, answer: Uuid, text: &str) {
        self.remember(place, Version { text: plain(text), answer, known: Known::Read, change: None });
    }

    /// `old` is how the file was before, if there was one. `change` is what is different, when that is known exactly.
    pub fn has_changed(&self, place: &Path, answer: Uuid, old: Option<&str>, new: &str, change: Option<Hunk>) {
        if let Some(old) = old.map(plain) {
            match self.newest(place) {
                Some(newest) if newest == old => {}
                Some(_) => self.remember(place, Version { text: old, answer, known: Known::No, change: None }),
                // The AI knows it from somewhere else, such as a search.
                None => {
                    self.remember(place, Version { text: old, answer: Uuid::nil(), known: Known::Read, change: None });
                }
            }
        }
        self.remember(place, Version { text: plain(new), answer, known: Known::Made, change });
    }

    fn remember(&self, place: &Path, version: Version) {
        let mut seen = lock(&self.seen);
        if version.text.len() > LARGEST {
            seen.remove(place);
            return;
        }
        if seen.len() >= MOST_FILES && !seen.contains_key(place) {
            seen.clear();
        }
        let versions = seen.entry(place.to_owned()).or_default();
        let answer = version.answer;
        versions.push_front(version);
        let of_this_answer = versions.iter().take_while(|version| version.answer == answer).count();
        let oldest = known(&*versions, answer).last().map_or(0, |(at, _)| at + 1);
        versions.truncate(of_this_answer.max(oldest));
    }

    pub fn newest(&self, place: &Path) -> Option<Arc<str>> {
        lock(&self.seen).get(place)?.front().map(|version| version.text.clone())
    }

    /// What the AI knew of the file while it wrote this answer. `now` is what the file says.
    pub fn seen(&self, place: &Path, answer: Uuid, now: &str) -> Seen {
        let versions: Vec<Version> =
            lock(&self.seen).get(place).map(|versions| versions.iter().cloned().collect()).unwrap_or_default();
        let is_changed = versions.first().is_some_and(|newest| newest.answer == answer && newest.text == plain(now));
        Seen { versions, answer, is_changed }
    }

    /// Whether the AI has not got these rules yet.
    pub fn is_news(&self, rules: &Path) -> bool {
        lock(&self.told).insert(rules.to_owned())
    }
}
