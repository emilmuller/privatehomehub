//! Calls between devices.
//!
//! - [`voice`] carries sound through a network that loses things.

mod opus;
pub mod voice;

#[derive(Debug, thiserror::Error)]
pub enum CallError {
    #[error("Opus says {0}")]
    Opus(i32),
    #[error("the sound cannot be played: {0}")]
    Sound(String),
}

pub type Result<T> = std::result::Result<T, CallError>;
