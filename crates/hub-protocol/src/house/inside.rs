//! Everything that a device of the smart home says, for whoever looks for a fault or is curious, and what it said before.

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::Firmware;

/// All that is known about one device right now. Several [`Device`](super::Device)s can be parts of the same one, such as
/// the two sockets of a power strip.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Inside {
    pub name: String,
    /// What it says about itself, such as who made it and which version it has.
    #[serde(default)]
    pub about: Vec<Fact>,
    pub contact: Contact,
    /// None if it says nothing about it.
    #[serde(default)]
    pub firmware: Option<Firmware>,
    /// By part, and then by what belongs together.
    #[serde(default)]
    pub values: Vec<ValueNow>,
    /// What happened last, the newest first.
    #[serde(default)]
    pub happened: Vec<Happened>,
}

/// A name and what goes with it, both in words for people.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fact {
    pub name: String,
    pub value: String,
}

impl Fact {
    pub fn new(name: &str, value: impl Into<String>) -> Self {
        Self { name: name.into(), value: value.into() }
    }
}

/// How the smart home gets along with a device.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Contact {
    pub state: ContactState,
    /// Since when it is like this.
    pub since: Timestamp,
    /// When anything last came from it.
    #[serde(default)]
    pub heard: Option<Timestamp>,
    /// How many tries to reach it have failed since it was last connected.
    #[serde(default)]
    pub failed: u32,
    /// Why the last one did, in words for people.
    #[serde(default)]
    pub problem: Option<String>,
    /// How it is reached, such as its address and how often it wakes up.
    #[serde(default)]
    pub way: Vec<Fact>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContactState {
    /// It says by itself what changes.
    Connected,
    Connecting,
    /// It is known where it is, but it doesn't answer.
    Silent,
    /// It isn't in the network.
    #[default]
    #[serde(other)]
    Missing,
}

/// One value of a device.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ValueNow {
    /// Stays the same for good, so the history is asked with it.
    pub key: String,
    /// Which part of the device, such as one of two sockets. 0 is the device itself.
    #[serde(default)]
    pub part: u16,
    /// What it belongs to, such as `Thermostat`.
    pub group: String,
    pub name: String,
    /// Null if the device doesn't know it.
    #[serde(default)]
    pub value: Value,
    #[serde(default)]
    pub unit: Option<String>,
    /// When the device last said so.
    pub at: Timestamp,
    /// It is there to run the device or the network, and not for people.
    #[serde(default)]
    pub is_technical: bool,
    /// What people call no and yes here, such as `Locked` and `Unlocked`. Without them, it is `No` and `Yes`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sides: Option<[String; 2]>,
}

/// Something that happened at a device, such as a press of a button.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Happened {
    pub key: String,
    #[serde(default)]
    pub part: u16,
    pub group: String,
    pub name: String,
    /// More about it, by name.
    #[serde(default)]
    pub value: Value,
    pub at: Timestamp,
}

/// A stretch of the history of one value.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AskGraph {
    pub key: String,
    pub from: Timestamp,
    pub to: Timestamp,
    /// How many pieces to divide it into, such as one for each pixel.
    pub columns: u32,
}

/// The most columns that a graph can have.
pub const MOST_COLUMNS: u32 = 4096;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Graph {
    /// What the value is called.
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub shows: GraphKind,
    /// All of the same width. For yes and no, the average is the share of the time with yes.
    #[serde(default)]
    pub columns: Vec<GraphColumn>,
    /// The single values in this time, if there are few enough. It is what words have instead of a graph.
    #[serde(default)]
    pub moments: Vec<GraphMoment>,
    #[serde(default)]
    pub unit: Option<String>,
    /// The last value of all, also if it is not in this time.
    #[serde(default)]
    pub last: Option<GraphMoment>,
    /// As in [`ValueNow::sides`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sides: Option<[String; 2]>,
}

/// What kind of values there are.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GraphKind {
    #[default]
    Numbers,
    YesOrNo,
    /// Something that happens and is over, such as a press of a button. What counts is when.
    Events,
    /// Such as `Heating` and `Idle`, one after the other.
    #[serde(other)]
    Words,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct GraphColumn {
    /// The lowest, the highest and the average number. Nothing if the device was gone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub numbers: Option<[f64; 3]>,
    /// How many values came in this time.
    #[serde(default)]
    pub count: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GraphMoment {
    pub at: Timestamp,
    /// Null if the device didn't know it.
    pub value: Value,
    /// The device was gone from then on, or the smart home was off.
    #[serde(default)]
    pub is_gone: bool,
}
