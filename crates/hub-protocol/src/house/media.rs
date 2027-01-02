//! TVs and speakers that the hub reaches over the network at home.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// The topic for what is in the network at home and could be added.
pub const NEARBY: &str = "house/nearby";
/// The topic for what devices play that comes from the hub, see [`Playing`].
pub const PLAYING: &str = "house/playing";
/// The command that presses a button of the remote control, by its name in [`DeviceDetails::buttons`].
///
/// [`DeviceDetails::buttons`]: super::DeviceDetails::buttons
pub const PRESS: &str = "press";
/// The same for the second meaning of a button, which takes a second.
pub const HOLD: &str = "hold";
/// Types into the field that is on the screen right now, in the place of what is there.
pub const TYPE: &str = "type";
/// Has a TV ask on its screen whether this home may control it.
pub const PAIR: &str = "pair";

/// What somebody does all the time with a remote control, and what nobody has to find in a history. Typed text could be a
/// password.
pub const IN_PASSING: [&str; 4] = [PRESS, HOLD, TYPE, PAIR];

/// A TV or a speaker in the network that isn't in the smart home yet.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Nearby {
    /// Stays the same for the device.
    pub id: String,
    /// What its owner has called it.
    pub name: String,
    pub maker: String,
    pub model: String,
    #[serde(default)]
    pub is_tv: bool,
    /// It asks on its screen whether this home may control it, so somebody has to be there.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub asks: bool,
}

/// One that is in the smart home now.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AddNearby {
    pub id: String,
}

/// The device that it has become.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AddedNearby {
    pub inside: Uuid,
}

/// What of the hub a device should play, one after the other: a photo, all photos of an album, a video or music.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Play {
    pub files: Vec<Uuid>,
    /// How long each photo stays. Without it, the hub chooses.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seconds: Option<u32>,
    /// Which one comes first, counted from 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<u32>,
    /// The first photo stays until somebody goes on.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_paused: bool,
}

/// What is different from now on while something plays.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangePlaying {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seconds: Option<u32>,
    /// The photo that is there now stays.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_paused: Option<bool>,
}

/// What of the hub a device plays right now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Playing {
    pub device: Uuid,
    /// The person who has started it.
    pub by: Uuid,
    /// Which one is there, counted from 0.
    pub at: u32,
    pub count: u32,
    /// How long each photo stays, in a slideshow.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seconds: Option<u32>,
    #[serde(default)]
    pub is_paused: bool,
    /// Which file is there now, for whoever has started it. Others may not be allowed to see it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<Uuid>,
}
