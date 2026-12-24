//! What the AI has in front of it in one conversation.

use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use tokio::sync::RwLock;

use crate::lock;

/// The AI may still count in what it saw this many changes ago.
const VERSIONS: usize = 6;
const MOST_FILES: usize = 200;
/// Remembering larger files is not worth the room.
const LARGEST: usize = 2 * 1024 * 1024;

#[derive(Default)]
pub struct Desk {
    /// Whoever changes something is alone, in the order in which the hub has asked. The others can go side by side.
    pub turn: Arc<RwLock<()>>,
    seen: Mutex<HashMap<PathBuf, VecDeque<Arc<str>>>>,
    /// The files with rules that the AI has got.
    told: Mutex<HashSet<PathBuf>>,
}

/// Without the invisible mark at the beginning, which says nothing and would only confuse.
fn plain(text: &str) -> Arc<str> {
    text.strip_prefix('\u{feff}').unwrap_or(text).into()
}

impl Desk {
    pub fn has_read(&self, place: &Path, text: &str) {
        self.remember(place, text, true);
    }

    pub fn has_changed(&self, place: &Path, text: &str) {
        self.remember(place, text, false);
    }

    fn remember(&self, place: &Path, text: &str, forget_older: bool) {
        let mut seen = lock(&self.seen);
        if text.len() > LARGEST {
            seen.remove(place);
            return;
        }
        if seen.len() >= MOST_FILES && !seen.contains_key(place) {
            seen.clear();
        }
        let versions = seen.entry(place.to_owned()).or_default();
        if forget_older {
            versions.clear();
        }
        versions.push_front(plain(text));
        versions.truncate(VERSIONS);
    }

    /// The newest first.
    pub fn versions(&self, place: &Path) -> Vec<Arc<str>> {
        lock(&self.seen).get(place).map(|versions| versions.iter().cloned().collect()).unwrap_or_default()
    }

    /// Whether the AI has not got these rules yet.
    pub fn is_news(&self, rules: &Path) -> bool {
        lock(&self.told).insert(rules.to_owned())
    }
}
