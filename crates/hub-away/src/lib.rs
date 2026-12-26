//! The way from a device to its hub when it is not at home.
//!
//! It carries bytes and knows nothing about them. The device speaks to its hub through it exactly as it does at home,
//! with the same TLS inside, so nothing about who is who depends on this crate, and no relay on the way can read or
//! change anything.
//!
//! - The hub opens a [`Door`]. Only devices that a [`Porter`] knows get as far as sending bytes, so strangers on the
//!   internet do not even see a sign-in.
//! - A browser on somebody else's computer is a stranger too. While people of the home may sign in with one, the hub has
//!   a door of its own for them, and what comes in there can do nothing else.
//! - The device opens a [`Way`], which looks like an address on the device itself. A [`Network`] tells it when it is
//!   somewhere else.
//! - For calls, both can open a [`Flow`] of packets that may get lost.

#[cfg(not(target_family = "wasm"))]
mod door;
mod line;
#[cfg(not(target_family = "wasm"))]
mod local;
#[cfg_attr(target_family = "wasm", path = "network_in_browser.rs")]
mod network;
mod way;

use std::{fmt, time::Duration};

use iroh::{
    Endpoint,
    endpoint::{QuicTransportConfig, RecvStream, SendStream, VarInt},
};
use tokio::io::Join;

#[cfg(not(target_family = "wasm"))]
pub use door::{Door, Porter, Visit};
pub use hub_reach::{Flow, FlowsWith, Reach, Relays, stand_in};
pub use network::Network;
pub use way::Way;

/// What devices speak that the hub knows.
const PROTOCOL: &[u8] = b"homehub/device/1";
/// What browsers speak that nobody knows yet.
const SIGN_IN: &[u8] = b"homehub/sign-in/1";

/// What the network layer calls a device.
pub type DeviceName = [u8; 32];

/// Bytes in both directions.
pub type Stream = Join<RecvStream, SendStream>;

/// Long enough for the other side of the world through a relay.
const PATIENCE: Duration = Duration::from_secs(15);

/// After this much silence, the other end is gone. The device says something before that.
const SILENCE: Duration = Duration::from_secs(20);
const STILL_HERE: Duration = Duration::from_secs(8);

#[derive(Debug, thiserror::Error)]
pub enum AwayError {
    #[error("the hub cannot be reached from here at the moment")]
    Unreachable,
    #[error("the hub does not know this device")]
    TurnedAway,
    #[error("the way to the hub cannot be opened: {0}")]
    Setup(String),
}

impl AwayError {
    fn setup(error: impl fmt::Display) -> Self {
        Self::Setup(error.to_string())
    }
}

pub type Result<T, E = AwayError> = std::result::Result<T, E>;

/// Says goodbye to everybody.
fn close(endpoint: &Endpoint) {
    let endpoint = endpoint.clone();
    let closed = async move { endpoint.close().await };
    #[cfg(target_family = "wasm")]
    n0_future::task::spawn(closed);
    #[cfg(not(target_family = "wasm"))]
    if let Ok(runtime) = tokio::runtime::Handle::try_current() {
        runtime.spawn(closed);
    }
}

/// Why a connection was ended.
const GOODBYE: u32 = 0;
const NOT_KNOWN: u32 = 1;

fn transport() -> QuicTransportConfig {
    // Photos and videos come from far away, where a lot of bytes are on their way at the same time.
    const WINDOW: u32 = 16 << 20;
    hub_reach::with_calls(QuicTransportConfig::builder())
        .max_concurrent_bidi_streams(VarInt::from_u32(64))
        .max_concurrent_uni_streams(VarInt::from_u32(0))
        .stream_receive_window(VarInt::from_u32(WINDOW))
        .receive_window(VarInt::from_u32(2 * WINDOW))
        // What waits here holds up everything that comes after it.
        .send_window(4 << 20)
        .max_idle_timeout(SILENCE.try_into().ok())
        .keep_alive_interval(STILL_HERE)
        .build()
}
