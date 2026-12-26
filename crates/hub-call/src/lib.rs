//! Calls between devices.
//!
//! - [`voice`] carries sound through a network that loses things.
//! - [`keys`] seals both on one device, to be opened on the others.
//! - [`moment`] says when to show a picture.
//! - [`budget`] splits what fits through between the voice and the pictures.
//! - [`ring`] is how a call begins and ends.
//! - [`guests`] is about people without an account, who join with a link.
//! - [`talk`] is a call between two people, made of all of these.
//!
//! The way through the network itself is in `hub-line`, because the hub needs that too.
//!
//! Nothing in here opens a socket, looks at a clock or waits. Whoever uses it does that, so a minute of a call can be
//! tried in less than a second.

pub use hub_line::{line, pieces, pretend, relay};

pub mod budget;
pub mod guests;
pub mod keys;
pub mod moment;
pub mod opus;
pub mod ring;
pub mod talk;
pub mod voice;

#[derive(Debug, thiserror::Error)]
pub enum CallError {
    #[error("Opus says {0}")]
    Opus(i32),
    #[error("the sound cannot be played: {0}")]
    Sound(String),
    #[error("a part of the call cannot be sealed or opened")]
    Sealing,
    #[error(transparent)]
    Line(#[from] hub_line::LineError),
}

pub type Result<T> = std::result::Result<T, CallError>;
