//! What the computer plays. Only Windows tells so far.

use hub_sound::Stereo;

use crate::{AudioError, Result};

/// Which part of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Plays {
    /// All programs but this one.
    AllOthers,
    /// One program, by the number of its process, and those it started.
    Program(u32),
}

pub struct Playback;

impl Playback {
    pub fn open(_: Plays) -> Result<Self> {
        Err(AudioError::None)
    }

    pub fn next(&mut self) -> Result<Option<Stereo>> {
        Ok(None)
    }
}
