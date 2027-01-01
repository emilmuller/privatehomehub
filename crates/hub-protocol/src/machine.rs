//! The computer that the hub runs on, for whoever looks after it. Often it is a small box that nobody sits at.

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

/// What it is, how it is now, and how it was during the last day.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Machine {
    /// Such as `Raspberry Pi 5 Model B`. Empty when it doesn't say.
    pub model: String,
    /// Such as `Linux (Debian GNU/Linux 13)`.
    pub system: String,
    /// Such as `Intel Core i7-14700K`. Empty when it doesn't say.
    pub processor: String,
    pub cores: usize,
    /// In bytes.
    pub memory: u64,
    /// Where the hub keeps its data.
    pub storage: Option<Space>,
    /// The storage is a memory card, which is slower than others and doesn't last as long.
    pub on_card: bool,
    /// When the computer was turned on.
    pub on_since: Option<Timestamp>,
    /// When the hub started.
    pub hub_since: Option<Timestamp>,
    pub now: Option<Moment>,
    /// One for every quarter of an hour that the hub has run, oldest first.
    pub day: Vec<Moment>,
}

/// In bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Space {
    pub total: u64,
    pub free: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Moment {
    pub at: Timestamp,
    /// How much of the processor is in use, from 0 to 1.
    pub busy: f32,
    /// How much memory is in use, in bytes.
    pub memory: u64,
    /// The warmest place at the processor, in °C. Many computers don't say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub celsius: Option<f32>,
}
