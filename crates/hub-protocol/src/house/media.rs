//! TVs and speakers that the hub reaches over the network at home.

use jiff::Timestamp;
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
/// Gives a TV the code that it shows on its screen for that, see [`DeviceDetails::shows_code`].
///
/// [`DeviceDetails::shows_code`]: super::DeviceDetails::shows_code
pub const CODE: &str = "code";

/// What somebody does all the time with a remote control, and what nobody has to find in a history. Typed text could be a
/// password.
pub const IN_PASSING: [&str; 5] = [PRESS, HOLD, TYPE, PAIR, CODE];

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
    /// Somebody has said that the home doesn't need it. It can still be added.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dismissed: bool,
}

/// Whether one of them is still suggested.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChangeNearby {
    pub id: String,
    pub dismissed: bool,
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

/// The topic that says that there is another [`PhoneRemote`], or one less.
pub const PHONE_REMOTES: &str = "house/phone-remotes";

/// What a phone at home opens the remote control of a TV or a speaker with, in its browser and without an account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhoneRemote {
    /// Whoever has this can use the device at home, like with the remote control that came with it.
    pub address: String,
    pub since: Timestamp,
    /// When a phone opened it last.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub used_at: Option<Timestamp>,
}
