//! How a computer without the app becomes one of somebody's: its helper asks the hub, and the owner allows it in an app
//! where they are signed in. What the numbers and the code are for stands in `hub_crypto::arrival`.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{Bytes, HubInfo, NewDevice};

/// The topic of [`Changed`](crate::Changed) that says that there are other computers to choose from.
pub const ARRIVING: &str = "arriving";

/// A computer asks to be somebody's.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Arrive {
    pub device: NewDevice,
    pub promise: Bytes,
}

/// Where a computer hears how it goes on.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Arrived {
    pub id: Uuid,
    /// So that nobody else can ask.
    pub secret: String,
}

/// The computer waits for something else than what it has `heard`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WaitToArrive {
    pub secret: String,
    #[serde(default)]
    pub is_chosen: bool,
}

/// How far a computer is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "is", rename_all = "snake_case")]
pub enum Arrival {
    /// Nobody has chosen it yet.
    Waiting,
    /// Somebody wants to have it, and the computer shows the code.
    Chosen { by: String, number: Bytes },
    /// It belongs to them. From now on it signs its requests with its key and this token.
    Allowed { token: String, device_id: Uuid, hub: HubInfo },
    /// They have changed their mind, or it has taken too long. The computer has to begin again.
    Over,
}

/// The computer shows its number, after it has got the one of the app.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShowNumber {
    pub secret: String,
    pub number: Bytes,
}

/// A computer that asks to be somebody's, for everybody who can sign in to the hub.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArrivingComputer {
    pub id: Uuid,
    pub name: String,
    /// Such as `macos`.
    pub platform: String,
}

/// Somebody wants to have it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChooseComputer {
    pub number: Bytes,
}

/// What an app needs to know which code is right.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChosenComputer {
    pub public_key: Bytes,
    pub promise: Bytes,
    pub number: Bytes,
}
