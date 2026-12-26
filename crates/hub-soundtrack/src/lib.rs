//! Takes the sound out of videos, and plays that of short ones.

#[cfg_attr(target_family = "wasm", path = "in_browser.rs")]
mod heard;

pub use heard::*;
