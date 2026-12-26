//! Clean sound from a microphone, for calls and for talking to the AI. Everything happens on the person's own device.
//!
//! - [`Cleaner`] takes what the microphone hears and what the speakers play, and gives back two versions: one without
//!   echo for computers that listen, and one without echo and noise and with even volume for people.
//! - [`Noise`] is the part that tells a voice from everything else.
//! - [`Timeline`] finds out what the speakers played at the moment when the microphone heard something.
//!
//! Sound travels through the hub's programs in pieces of 10 ms, 48 000 numbers a second, one channel for a microphone and
//! two for what the computer plays.

mod cleaner;
mod noise;
mod timeline;

pub use cleaner::{Clean, Cleaner, Wanted};
pub use noise::Noise;
pub use timeline::Timeline;

/// Numbers per second. Enough for everything a person can hear.
pub const RATE: usize = 48_000;

/// Numbers in one piece of sound, 10 ms.
pub const FRAME: usize = RATE / 100;

pub type Frame = [f32; FRAME];

pub const SILENCE: Frame = [0.; FRAME];

/// The same for something that sounds different on the left and on the right, such as a film.
pub type Stereo = [[f32; 2]; FRAME];

#[derive(Debug, thiserror::Error)]
pub enum SoundError {
    #[error("the noise filter does not work: {0}")]
    Noise(String),
    #[error("the echo filter does not work: {0}")]
    Echo(String),
}

pub type Result<T> = std::result::Result<T, SoundError>;
