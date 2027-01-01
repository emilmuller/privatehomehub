//! New software for the devices of the hub's own smart home, from the makers of the devices.

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

/// The software of a device.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Firmware {
    /// The version that it has now, such as `3.2.1`.
    pub version: String,
    /// A newer one that it can get.
    pub new: Option<NewFirmware>,
    /// When the hub last looked for a newer one.
    pub checked: Option<Timestamp>,
    /// Somebody has asked for the new one.
    pub updating: Option<Updating>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NewFirmware {
    pub version: String,
    /// Where the maker says what is new.
    pub notes: Option<String>,
    /// In bytes.
    pub size: Option<u64>,
}

/// How far an update is.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Updating {
    pub stage: UpdateStage,
    /// How much of this stage is done, from 0 to 1, if that is known.
    pub done: Option<f64>,
    /// Why it didn't work, in words for people.
    pub problem: Option<String>,
    pub since: Timestamp,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdateStage {
    /// Another device comes first.
    #[default]
    Waits,
    /// The hub gets the file from the maker.
    Downloads,
    /// The device hears that it's there.
    Asks,
    /// The device gets it from the hub.
    Fetches,
    /// The device starts again with it.
    Installs,
    Failed,
    #[serde(other)]
    Other,
}

impl UpdateStage {
    pub fn is_over(self) -> bool {
        self == Self::Failed
    }

    /// Whether it can still be stopped. Later, the device has everything and does the rest by itself.
    pub fn can_stop(self) -> bool {
        self < Self::Installs
    }
}
