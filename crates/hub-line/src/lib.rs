//! The way of a call through the network. Everything that travels here is sealed already, so none of this knows what
//! people say or look like.
//!
//! - [`line`] is the way between two devices, or between a device and the hub.
//! - [`browser`] is the way between the hub and a guest's browser, and [`disguise`] is how sealed pictures get through it.
//! - [`again`] brings lost sound back on a short way.
//! - [`jam`] notices within a moment that a line became too narrow.
//! - [`pieces`] cuts pictures into packets and puts them together again.
//! - [`spare`] sends a little more on lines that lose things all the time, so that nothing is missing.
//! - [`relay`] is the hub in the middle of a group: it passes on what each device needs, as far as it fits through.
//! - [`pretend`] is a bad network that behaves the same every time, for tests and measurements.
//!
//! Nothing in here opens a socket, looks at a clock or waits.

pub mod again;
pub mod browser;
pub mod disguise;
mod end;
pub mod jam;
pub mod line;
pub mod pieces;
pub mod pretend;
pub mod relay;
pub mod spare;

use serde::{Deserialize, Serialize};

/// Somebody's part in a call: a random number, new every time a device joins, also when it joins the same call again.
pub type Part = [u8; 16];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[repr(u8)]
pub enum Kind {
    Voice = 0,
    Camera = 1,
    Screen = 2,
    /// What a shared screen plays.
    ScreenSound = 3,
    /// The camera once more, small. In a group, not everybody has room for everybody's large picture.
    Small = 4,
    /// What a device and the hub tell each other about the call itself. The only thing that is not sealed for the group.
    Word = 5,
}

impl Kind {
    pub const ALL: [Self; 6] = [Self::Voice, Self::Camera, Self::Screen, Self::ScreenSound, Self::Small, Self::Word];
    pub const PICTURES: [Self; 3] = [Self::Camera, Self::Screen, Self::Small];

    pub const fn is_picture(self) -> bool {
        matches!(self, Self::Camera | Self::Screen | Self::Small)
    }

    pub const fn is_sound(self) -> bool {
        matches!(self, Self::Voice | Self::ScreenSound)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum LineError {
    #[error("the other device asks for something impossible: {0}")]
    Terms(&'static str),
    #[error("the connection failed: {0}")]
    Line(#[from] str0m::RtcError),
}

pub type Result<T> = std::result::Result<T, LineError>;
