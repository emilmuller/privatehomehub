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
    /// The programs whose logs can be read.
    pub logs: Vec<LogPart>,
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

/// A program on the computer of the hub that writes down what it does.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LogPart {
    #[default]
    Hub,
    SmartHome,
    /// The program that starts the other ones, and replaces them with a new version.
    Keeper,
    /// One that a newer hub has.
    #[serde(other)]
    Other,
}

impl LogPart {
    pub const ALL: [Self; 3] = [Self::Hub, Self::SmartHome, Self::Keeper];
}

/// Which lines of a log somebody wants, from the newest on.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LogQuery {
    pub part: LogPart,
    /// Only warnings and errors.
    pub problems: bool,
    /// Only lines with this, whether it is written in capitals or not.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub with: String,
    /// Only older ones.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before: Option<Timestamp>,
    /// How many at once. The hub decides without it, and never gives more than that.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub most: Option<usize>,
}

/// The newest lines of a log that somebody asked for.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LogPage {
    /// Oldest first.
    pub lines: Vec<LogLine>,
    /// There are more before these.
    pub has_earlier: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LogLine {
    pub at: Timestamp,
    #[serde(default)]
    pub level: LogLevel,
    /// Can have several lines of its own.
    pub words: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LogLevel {
    Error,
    Warning,
    /// Only for whoever develops the hub, and off unless they turn it on.
    Detail,
    #[default]
    #[serde(other)]
    Info,
}

impl LogLevel {
    pub fn is_problem(self) -> bool {
        matches!(self, Self::Error | Self::Warning)
    }
}
