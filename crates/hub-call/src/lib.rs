//! Calls between devices.
//!
//! - [`voice`] carries sound through a network that loses things.
//! - [`pieces`] cuts pictures into packets and puts them together again.
//! - [`keys`] seals both on one device, to be opened on the others.
//! - [`line`] is the way between two devices, or between a device and a hub that passes calls on.
//! - [`budget`] splits what fits through between the voice and the pictures.
//! - [`ring`] is how a call begins and ends.
//! - [`talk`] is a call between two people, made of all of these.
//! - [`pretend`] is a bad network that behaves the same every time, for tests and measurements.
//!
//! Nothing in here opens a socket, looks at a clock or waits. Whoever uses it does that, so a minute of a call can be
//! tried in less than a second.

pub mod budget;
pub mod keys;
pub mod line;
mod opus;
pub mod pieces;
pub mod pretend;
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
    #[error("the other device asks for something impossible: {0}")]
    Terms(&'static str),
    #[error("the connection failed: {0}")]
    Line(#[from] str0m::RtcError),
}

pub type Result<T> = std::result::Result<T, CallError>;
