//! The photos on Home.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::WallPhoto;

/// The hub chooses them: the best ones the household shares, and memories of this day. Never a private one, because
/// others see the screen.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HomePhotos {
    /// The one that somebody chose for themselves, which can be a private one. It is the only one then.
    #[serde(default)]
    pub kept: Option<Uuid>,
    /// The best one for today comes first. Tomorrow they come in another order.
    pub photos: Vec<HomePhoto>,
}

/// Which photo stays on the Home of whoever says so. Without one, the hub chooses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeepPhoto {
    pub photo: Option<Uuid>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HomePhoto {
    #[serde(flatten)]
    pub photo: WallPhoto,
    /// Why it is there today, if there is something to say about it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<HomeReason>,
    /// How far down in it the faces are, from 0 to 1, so that they stay in view in a window of another shape.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub faces: Option<f32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HomeReason {
    /// Taken around this day, so many years ago.
    YearsAgo(u16),
    /// Taken at this time of the year.
    Season,
}
