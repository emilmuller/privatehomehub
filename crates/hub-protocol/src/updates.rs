//! New versions of the hub and its apps.

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

/// Said when there is news about new versions.
pub const UPDATES: &str = "updates";

/// What the owner sees about the version of the hub. The apps follow the hub by themselves.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Updates {
    /// The one that runs.
    pub version: String,
    /// What was new in it. One line for each thing.
    pub news: Vec<String>,
    /// Why this hub cannot replace itself, in words for people. It may still know that there is a new version.
    pub obstacle: Option<String>,
    /// Whether the hub gets and installs new versions by itself, at night.
    pub automatic: bool,
    /// The newest version, if it is newer than the one that runs.
    pub next: Option<NewVersion>,
    pub doing: Doing,
    /// When the hub last looked and got an answer.
    pub looked_at: Option<Timestamp>,
    /// What went wrong the last time it did something about this.
    pub trouble: Option<String>,
    /// How the last update went.
    pub last: Option<LastUpdate>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NewVersion {
    pub version: String,
    pub made: Timestamp,
    pub news: Vec<String>,
    pub bytes: u64,
    /// The hub has tried it, and it did not work. It is not tried again by itself.
    pub failed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "what")]
pub enum Doing {
    Nothing,
    Looking,
    /// On its way. `done` goes from 0 to 1.
    Getting {
        done: f32,
    },
    /// It is here and checked. If the hub does the rest by itself, this says when.
    Ready {
        at: Option<Timestamp>,
    },
    /// The hub is about to stop, and comes back within a few minutes.
    Installing,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LastUpdate {
    pub from: String,
    pub to: String,
    pub at: Timestamp,
    /// Why the hub went back to the version before. Nothing if the update worked.
    pub went_back: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutomaticUpdates {
    pub on: bool,
}
