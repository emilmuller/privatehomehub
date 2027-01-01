//! What is kept.

use std::sync::Arc;

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

/// One value of a device, over all the time in which it is recorded.
///
/// The unit belongs to it: a value that comes in another unit is another series, so the two can't get mixed up.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Series {
    /// Which device, by something that never changes, unlike its name.
    pub device: String,
    /// Which of its values.
    pub name: String,
    pub unit: Option<String>,
    pub kind: Kind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// It is so until the next one, such as a temperature. When the device is gone, nobody knows.
    Holds,
    /// It happened at that moment and is over, such as a press of a button.
    Happens,
    /// It is so until the next one, also while the device is gone, such as its version or a setting.
    Stays,
}

/// What a device said.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reading {
    /// Nobody knows, because the device is gone or the hub was off.
    Silence,
    /// The device is there and doesn't know it itself.
    Nothing,
    YesOrNo(bool),
    Whole(i64),
    Number(f64),
    Text(Arc<str>),
    /// Something with parts, as JSON.
    Parts(Arc<str>),
}

impl Reading {
    /// Any number, and 1 for yes and 0 for no: the average of that is the share of the time.
    pub fn as_number(&self) -> Option<f64> {
        match self {
            Self::YesOrNo(value) => Some(f64::from(u8::from(*value))),
            Self::Whole(value) => Some(*value as f64),
            Self::Number(value) => Some(*value),
            Self::Silence | Self::Nothing | Self::Text(_) | Self::Parts(_) => None,
        }
    }
}

/// A value with its time.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Moment {
    /// To the thousandth of a second.
    pub at: Timestamp,
    pub reading: Reading,
}
