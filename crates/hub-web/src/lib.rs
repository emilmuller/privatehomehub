//! What every part of the server's web interface shares.
//!
//! A feature lives in its own crate and exports an axum `Router`. It takes [`SignedIn`] or [`Administrator`] as a handler
//! argument to require a signed-in user of our own apps, or [`OutsideApp`] for apps that somebody else made, and returns [`ApiError`] when something goes wrong. It never depends on the
//! server crate, so features can be built and changed on their own.

mod body;
mod error;
mod gate;
mod outside;
pub mod visitors;

pub use body::Body;
pub use error::{ApiError, Result};
pub use gate::{
    Administrator, Confirmed, FromWithin, Gate, Owner, SignedIn, add_nonce, is_lasting, only_looks, remember_who, wish,
};
pub use hub_vault::Wish;
pub use outside::{AppUser, Area, OutsideApp, Permission};
