//! The Thread network of a home, in which devices pass messages on for each other. Each of them only hears those that are
//! near, and this is what they say of that, put together. There are no keys in here.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// The topic for [`ThreadNetwork`]. Whoever has looked hears of it once, and looks again.
pub const NETWORK: &str = "house/network";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ThreadNetwork {
    pub state: ThreadState,
    pub name: String,
    /// From 11 to 26, in the same part of the air as Wi-Fi.
    pub channel: u8,
    /// Everyone in the network has been asked, or is being asked again. Until then, some may be missing.
    pub is_complete: bool,
    pub members: Vec<ThreadMember>,
    /// The devices of this home with Thread, whether they are in the network or not.
    pub devices: Vec<ThreadDevice>,
    /// What the antenna of the hub has had to do with. None until it has sent enough to say so.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub air: Option<ThreadAir>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThreadState {
    Joined,
    /// The antenna is there, and the hub isn't in the network yet.
    Searching,
    /// The home has a network, but the hub has no antenna for it right now.
    NoAntenna,
    /// The home has no such network.
    #[default]
    #[serde(other)]
    None,
}

/// Somebody in the network. That can also be something that belongs to another system, such as a speaker.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ThreadMember {
    /// Where it is in the network. It can have another one later.
    pub address: u16,
    /// The long one of its radio, which stays the same, in hexadecimal.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub radio_address: Option<String>,
    pub is_hub: bool,
    pub kind: ThreadKind,
    /// It connects the network with another one, such as the Wi-Fi at home.
    pub is_border_router: bool,
    /// What it says about itself. Few do.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub maker: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub product: Option<String>,
    /// A router has one to each router that it hears, and everyone else has one to its parent.
    pub links: Vec<ThreadLink>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThreadKind {
    /// It passes messages on for others.
    Router,
    /// It only talks with its parent, and only listens now and then, because it has a battery.
    Sleeping,
    /// It only talks with its parent, and listens all the time.
    #[default]
    #[serde(other)]
    Awake,
}

/// How well two members hear each other, as the one says to whom the link belongs.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ThreadLink {
    pub to: u16,
    /// 1 is weak, 2 is medium, 3 is strong, in the direction that is worse. None if nobody has said it yet.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quality: Option<u8>,
    /// How strong the signal is on average, in dBm. −40 is strong, −90 is almost nothing.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub signal: Option<i8>,
    /// How many of a hundred messages are lost after all tries.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lost: Option<u8>,
}

/// A device of this home that uses Thread.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ThreadDevice {
    /// What [`DeviceDetails::inside`](super::DeviceDetails) of its parts is.
    pub device: Uuid,
    /// The name of the device as a whole.
    pub name: String,
    /// Where it is in the network. None if it isn't there, or if nobody has said so yet.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub address: Option<u16>,
    /// The hub talks with it.
    pub is_connected: bool,
    /// How often the hub has lost it in the last 24 hours, while the rest of the network was there.
    pub drops: u32,
    /// How many messages the hub has sent to it and heard from it since the hub is in the network.
    pub sent: u64,
    pub heard: u64,
}

/// How hard it is for the antenna of the hub to get its messages through, over the last hour at most.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ThreadAir {
    /// How many of a hundred transmissions had to wait, because somebody else was on the same channel.
    pub busy: u8,
    /// How many of a hundred were sent again, because nobody confirmed them.
    pub again: u8,
}
