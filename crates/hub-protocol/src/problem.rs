use serde::{Deserialize, Serialize};

/// Error reply from a hub, in the shape of RFC 9457 problem details.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[error("{title}")]
pub struct Problem {
    pub status: u16,
    pub code: ProblemCode,
    pub title: String,
}

/// What went wrong, for programs. Apps choose their own wording from this.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProblemCode {
    /// Username or password is wrong. Deliberately does not say which.
    WrongPassword,
    /// This device has no code for this user, or there were too many wrong ones. The password gets in.
    NoCode,
    /// The hub does not know this passkey, or not any more. The password gets in.
    NoPasskey,
    /// Too many attempts, try again later.
    SlowDown,
    /// The link was used already, has expired or was replaced.
    LinkNotValid,
    UsernameTaken,
    /// This recovery key does not open the backup.
    WrongKey,
    /// The device is not signed in any more.
    SignedOut,
    /// The request must be signed again with the nonce in the reply.
    NewNonce,
    NotAllowed,
    /// The account is a child's, and whoever manages it has not allowed this, or not yet. `title` says which of the two in
    /// words for people.
    NeedsPermission,
    /// Being signed in is not enough for this. The person has to show that it is them, with [`crate::recovery::Confirm`].
    ConfirmFirst,
    NotFound,
    /// This hub does not know what it was asked for, because it is older, newer or somebody's own version. That says
    /// nothing about whether the thing is there.
    NotSupported,
    /// Somebody else changed it in the meantime. Load it again.
    Conflict,
    BadRequest,
    /// It could not be done, and `title` says why in words for people.
    Refused,
    /// It needs another home whose hub does not answer at the moment. Later it may work.
    Away,
    #[serde(other)]
    Internal,
}
