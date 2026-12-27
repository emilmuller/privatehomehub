//! Getting back into an account after somebody forgot the password or lost their devices.
//!
//! It takes a recovery code. Somebody makes one in advance and keeps it, or a contact whom they chose for this gives them
//! one. A code that anybody else could have asked for only works after a while, and until then the person can deny it on
//! every device where they are signed in. No code comes from an administrator, because what is private to somebody is
//! nobody else's.

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{Bytes, Proof};

/// Something about how whoever hears this gets back in has changed.
pub const RECOVERY: &str = "recovery";

/// After how many days the code of a contact can work.
pub const CONTACT_DAYS: [u16; 3] = [1, 3, 7];
/// How long a code takes that somebody made without showing that it is them.
pub const UNPROVEN_HOURS: u16 = 24;
/// The same for one that was made on the computer of the hub.
pub const ON_HUB_HOURS: u16 = 3 * 24;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Recovery {
    /// When they made the code that they keep, if there is one.
    pub code: Option<Timestamp>,
    /// Codes that somebody else could have asked for.
    pub requests: Vec<RecoveryRequest>,
    /// Whom whoever asks has chosen.
    pub contacts: Vec<RecoveryContact>,
    /// Who has chosen whoever asks.
    pub chosen_by: Vec<RecoveryContact>,
}

/// A code that works soon, or already does. Whoever has it can choose a new password for the account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoveryRequest {
    pub id: Uuid,
    pub from: RecoveryFrom,
    pub made_at: Timestamp,
    /// It works from then on if the hub stays on, because the time only counts while it is. Nothing if it does already.
    pub opens_at: Option<Timestamp>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "from", rename_all = "snake_case")]
pub enum RecoveryFrom {
    /// Somebody at a device of this person, without their password.
    Device {
        name: String,
    },
    Contact {
        person: Uuid,
    },
    /// Somebody at the computer of the hub.
    Hub,
    #[serde(other)]
    Unknown,
}

/// One person who trusts another with helping them back in, seen from either side.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoveryContact {
    /// The other one.
    pub person: Uuid,
    /// How long a code of the contact takes until it works.
    pub days: u16,
    /// What the contact has, sealed for the keys that they have in chats. Only the contact gets it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sealed_share: Option<Bytes>,
    /// The code that the contact has given.
    #[serde(default)]
    pub given: Option<RecoveryRequest>,
}

/// A code that somebody makes for themselves.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewRecoveryCode {
    /// What shows the hub later that somebody has the code. It cannot tell the code from it.
    pub proof: String,
    /// The account key, locked with the code.
    pub wrapped_account_key: Bytes,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChooseRecoveryContact {
    /// One of [`CONTACT_DAYS`].
    pub days: u16,
    pub sealed_share: Bytes,
    /// The account key, locked with the share. The contact never gets this.
    pub wrapped_account_key: Bytes,
}

/// A code that a contact makes for somebody.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GiveRecoveryCode {
    pub proof: String,
    /// The share of the contact, locked with the code.
    pub wrapped_share: Bytes,
}

/// What came of a new code.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecoveryCodeMade {
    /// When it works, as in [`RecoveryRequest::opens_at`].
    pub opens_at: Option<Timestamp>,
    /// The same as a link for somebody who is not at home, without the code itself.
    pub link: String,
}

/// What the hub says to whoever has a code.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoveryDetails {
    /// It does not work yet. As in [`RecoveryRequest::opens_at`].
    pub opens_at: Option<Timestamp>,
    /// The account key, once the code works. Locked with the share if there is one, and otherwise with the code. A code
    /// from the computer of the hub has none, because nobody there has the account key.
    pub wrapped_account_key: Option<Bytes>,
    /// The share of a contact, locked with the code.
    pub wrapped_share: Option<Bytes>,
}

/// Shows that it is still the person who signed in. It counts for a while, for whatever asks for it with
/// [`ConfirmFirst`](crate::ProblemCode::ConfirmFirst).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Confirm {
    pub proof: Proof,
}

/// Whether that still counts on this device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Confirmed {
    pub is_confirmed: bool,
}
