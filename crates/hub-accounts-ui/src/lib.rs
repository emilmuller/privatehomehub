//! Signing in to accounts that people have at other services, such as iCloud or Google. Every service wants it in its own
//! way, and [`SignInForm`] knows all of them.
//!
//! What the hub does with an account is a [`Purpose`]. A page brings one, shows the form where it needs it, and hears of
//! the rest as [`Went`].

mod form;
mod look;

pub use form::{PlaceField, Purpose, SignInForm, Went};
pub use look::{help, service_head, service_tile, service_tiles};

/// The id of a service that people have to name themselves.
pub const OTHER: &str = "other";
