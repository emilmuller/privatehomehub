//! The address that leads to the hub from the internet.
//!
//! Everything that is not one of our own apps needs one: a browser on a borrowed computer, somebody who joins a meeting
//! with a link, an app that somebody else made. Our apps find the hub without it (`hub-away`).
//!
//! - [`WebAddress`] is the address, for every part of the hub that wants to know it.
//! - [`Funnel`] makes one with Tailscale, without anything that a person has to install. Its other half is `helper/`, a
//!   small program in Go, because Tailscale is.
//! - Somebody with a domain can also lead one of its names to the hub with whatever they like, such as a tunnel of
//!   Cloudflare.

mod funnel;

use std::sync::Arc;

use tokio::sync::watch;

pub use funnel::{Funnel, FunnelState, name_for};

/// The address of this home on the internet, such as `https://home.example.ts.net`. Cheap to clone, and all clones are the
/// same one.
#[derive(Clone, Default)]
pub struct WebAddress(Arc<watch::Sender<Option<String>>>);

impl WebAddress {
    pub fn now(&self) -> Option<String> {
        self.0.borrow().clone()
    }

    pub fn set(&self, address: Option<String>) {
        self.0.send_if_modified(|now| {
            let is_new = *now != address;
            *now = address;
            is_new
        });
    }

    pub fn follow(&self) -> watch::Receiver<Option<String>> {
        self.0.subscribe()
    }

    /// The address of something that the hub offers there, such as `/meet/`.
    pub fn of(&self, path: &str) -> Option<String> {
        self.0.borrow().as_ref().map(|address| format!("{address}{path}"))
    }
}
