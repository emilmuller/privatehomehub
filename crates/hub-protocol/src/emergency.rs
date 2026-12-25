//! Emergency access: people whom somebody trusts with a copy of what is private to them, for when they cannot be asked
//! any more. The contact has to request it, and gets it unless the person denies it in time.

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Something about emergency access changed for whoever hears this.
pub const EMERGENCY: &str = "emergency-access";

/// After how many days somebody can get access.
pub const WAITING_DAYS: [u16; 5] = [2, 7, 14, 30, 90];

/// Says on a request that it is for what is private to this person. It only works for a contact who has access, and only
/// for reading.
pub const EMERGENCY_HEADER: &str = "emergency-access-to";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmergencyAccess {
    /// Whom whoever asks has chosen.
    pub contacts: Vec<EmergencyContact>,
    /// Who has chosen whoever asks.
    pub chosen_by: Vec<EmergencyContact>,
}

/// One person who trusts another, seen from either side.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmergencyContact {
    /// The other one.
    pub person: Uuid,
    /// How long they have to wait.
    pub days: u16,
    pub state: EmergencyState,
    /// When the contact last made a copy, also if their access has ended since.
    #[serde(default)]
    pub exported_at: Option<Timestamp>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EmergencyState {
    /// Nobody has requested anything.
    Off,
    /// They get access at this time if the hub stays on, because the time only counts while it is.
    Requested {
        opens_at: Timestamp,
    },
    Open,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChooseContact {
    /// One of [`WAITING_DAYS`].
    pub days: u16,
}
