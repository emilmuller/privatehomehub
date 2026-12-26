//! Signing in on one device by approving it on another, where somebody is signed in already.
//!
//! The new device, such as a browser on somebody else's computer, knows no hub and no account. It shows a code, and
//! somebody types that into the app on a device of theirs. Then the two talk to each other directly:
//!
//! 1. Both make the same key from the [`code`]. Its public half is what the network layer calls the new device, so the
//!    app finds it at the relays, and nobody else can answer in its place. No server has to know which code is whose.
//! 2. The app proves that it knows the code, and the new device says what it is.
//! 3. Both show the same two digits. Somebody who has seen the code too could get in between, but then the digits are
//!    not the same: they follow from what each side said, and each was bound to its part before it saw the other.
//! 4. If the person allows it, the app gets the new device in at the hub, and tells it everything it needs.
//!
//! All of that is sealed from one device to the other. Relays pass it on and cannot open it, and the hub never sees the
//! key of the account.
//!
//! `hub_crypto::arrival` does the same for a computer that has found its hub already.

mod asks;
mod code;
mod finds;
mod says;

use std::{fmt, time::Duration};

pub use asks::{Asked, Waiting};
pub use finds::Request;
use hub_protocol::{Bytes, HubKey, Place, SignedIn};
use hub_reach::Reach;
use iroh::{
    Endpoint,
    endpoint::{QuicTransportConfig, VarInt},
};
use serde::{Deserialize, Serialize};
use zeroize::Zeroize;

/// What both ends speak.
const PROTOCOL: &[u8] = b"homehub/approval/1";

/// How long a code is good for.
pub const GOOD_FOR: Duration = Duration::from_secs(10 * 60);

/// Long enough for the other side of the world through a relay.
const PATIENCE: Duration = Duration::from_secs(15);

/// Everything that a device needs to go on as this person.
#[derive(Serialize, Deserialize)]
pub struct Allowed {
    pub hub: HubKey,
    pub place: Place,
    pub signed_in: SignedIn,
    /// In the clear, because the new device has nothing yet that could unlock it.
    pub account_key: Bytes,
}

impl Drop for Allowed {
    fn drop(&mut self) {
        self.account_key.0.zeroize();
        self.signed_in.token.zeroize();
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ApprovalError {
    #[error("this device has no connection to the internet")]
    Offline,
    /// It may also be too old.
    #[error("no device is waiting with this code")]
    WrongCode,
    #[error("the other device is gone")]
    Gone,
    #[error("the connection cannot be opened: {0}")]
    Setup(String),
}

impl ApprovalError {
    fn setup(error: impl fmt::Display) -> Self {
        Self::Setup(error.to_string())
    }
}

pub type Result<T, E = ApprovalError> = std::result::Result<T, E>;

/// Ends with a goodbye, so that the other end doesn't wait for this one.
struct End(Endpoint);

impl End {
    async fn open(secret: &[u8; 32], reach: &Reach) -> Result<Self> {
        hub_reach::bind(secret, reach, PROTOCOL, transport()).await.map(Self).map_err(ApprovalError::setup)
    }
}

impl Drop for End {
    fn drop(&mut self) {
        hub_reach::close(&self.0);
    }
}

fn transport() -> QuicTransportConfig {
    // Somebody looks at two screens and thinks about it meanwhile.
    QuicTransportConfig::builder()
        .max_concurrent_bidi_streams(VarInt::from_u32(1))
        .max_concurrent_uni_streams(VarInt::from_u32(0))
        .max_idle_timeout(Duration::from_secs(20).try_into().ok())
        .keep_alive_interval(Duration::from_secs(5))
        .build()
}
