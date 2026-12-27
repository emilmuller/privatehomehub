//! The way from a page in a browser to its hub.
//!
//! The hub itself serves the page, at the address where the home is reached. Whatever leads from that address to the hub,
//! such as Tailscale Funnel, a tunnel or a proxy, passes on what it gets and may be able to read it. So the page and the
//! hub speak TLS with each other inside, with the key of the hub, as every app does. All that somebody on the way sees is
//! how much there is.
//!
//! A browser opens nothing but WebSockets, and one of them takes a moment to set up. So a [`Way`] is one WebSocket that
//! carries many [`Stream`]s:
//!
//! 1. The two agree on a key (`hub-tls`).
//! 2. The page says whether it wants to sign in, or which device it is, and proves that. See [`Who`].
//! 3. From then on it opens a stream for everything it asks.
//!
//! Either end notices when the other one is gone, because both say something every few seconds.

#[cfg_attr(target_family = "wasm", path = "browser.rs")]
#[cfg_attr(not(target_family = "wasm"), path = "elsewhere.rs")]
mod end;
mod greeting;
#[cfg(not(target_family = "wasm"))]
mod hub;
mod many;
mod socket;
mod way;

use std::io;

#[cfg(not(target_family = "wasm"))]
pub use end::Elsewhere;
#[cfg(target_family = "wasm")]
pub use end::Page;
pub use greeting::Who;
#[cfg(not(target_family = "wasm"))]
pub use hub::{Limits, receive};
pub use many::{Many, Stream};
pub use socket::Socket;
pub use way::{Open, Way};

/// Where the hub has its end, at the address that it serves the page at.
pub const PATH: &str = "/way";

#[derive(Debug, thiserror::Error)]
pub enum WayError {
    #[error("the hub does not answer: {0}")]
    Unreachable(#[from] io::Error),
    #[error("the hub does not know this device")]
    TurnedAway,
}

pub type Result<T, E = WayError> = std::result::Result<T, E>;
