//! Plays videos of any length, from anywhere, without having them as a whole.
//!
//! - [`Source`] is where a video comes from. `Lines` reads it in chunks, a little ahead of what is needed.
//! - Threads decode the parts that come next, each another one. Where the graphics card can do that, one is enough.
//! - The sound is the clock, because ears notice what eyes do not. Without a sound it is the clock of the computer.
//!
//! [`Player`] is all that others see. Everything stops when it is dropped.

#[cfg(not(target_family = "wasm"))]
mod decoding;
#[cfg(windows)]
mod graphics;
#[cfg(not(target_family = "wasm"))]
mod lines;
#[cfg_attr(target_family = "wasm", path = "player_in_browser.rs")]
mod player;
#[cfg(not(target_family = "wasm"))]
mod sound;
#[cfg(not(target_family = "wasm"))]
mod stage;

#[cfg(not(target_family = "wasm"))]
pub use lines::Source;
pub use player::Player;

/// One picture for the screen, the right way up.
pub struct Image {
    pub width: u32,
    pub height: u32,
    /// Four bytes for each point: blue, green, red, and one that is always full.
    pub data: Vec<u8>,
    /// Its place in the video, in seconds.
    pub at: f64,
}

/// How it goes at the moment.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Status {
    /// Where it is, in seconds.
    pub at: f64,
    /// How long it is. 0 until that is known.
    pub seconds: f64,
    /// Up to where it can be played without the hub.
    pub loaded: f64,
    /// Somebody wants it to play. It may still have to wait for something.
    pub playing: bool,
    pub waiting: bool,
    pub ended: bool,
    /// The graphics card decodes it.
    pub graphics: bool,
    /// It cannot be played here. Another program may be able to.
    pub refused: bool,
    /// It does not arrive at the moment.
    pub trouble: Option<String>,
}
