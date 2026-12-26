//! Other systems with photos that the hub is connected to, such as Immich.

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// The topic that changes whenever a connection does.
pub const SOURCES: &str = "sources";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Service {
    Immich,
}

impl Service {
    pub fn name(self) -> &'static str {
        match self {
            Self::Immich => "Immich",
        }
    }
}

/// Everything that comes from there is private to whoever connects it, until that person shares it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewSource {
    pub service: Service,
    /// As people type it, such as `192.168.1.20:2283` or `photos.example.com`.
    pub address: String,
    pub key: String,
    /// Whether new photos come over by themselves from now on. Otherwise, everything comes over once.
    pub stay_connected: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Source {
    pub id: Uuid,
    pub service: Service,
    pub address: String,
    /// What the account there is called.
    pub account: String,
    pub stay_connected: bool,
    pub paused: bool,
    pub state: SourceState,
    /// Photos and videos of it that are here.
    pub here: u64,
    /// Those that are known to be on their way.
    pub waiting: u64,
    /// Those that did not work.
    pub failed: u64,
    /// When the hub last heard of everything new there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub looked_at: Option<Timestamp>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "is", rename_all = "snake_case")]
pub enum SourceState {
    /// It asks what there is, or brings it here.
    Working,
    /// Everything is here.
    Done,
    /// The hub tries again by itself, but somebody may have to help.
    Trouble { why: String },
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ChangeSource {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stay_connected: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub paused: Option<bool>,
    /// A new one, if the old one does not work any more.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
}
