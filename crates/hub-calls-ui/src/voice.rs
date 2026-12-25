//! Voice messages use the microphone and the speakers that are chosen for calls.

use std::sync::Arc;

pub use hub_calls::{Playing, Recorder, Recording, Trouble, VoiceFile, VoiceMessage, VoicePlayer};

pub use crate::devices::{system_settings, trouble_in_words};
use crate::{chosen, pretends};

pub fn record() -> Recorder {
    Recorder::start(chosen::devices(), pretends().is_some())
}

/// From so many seconds on, so many times as fast as it was said.
pub fn play(file: Arc<VoiceFile>, from: f32, speed: f32) -> VoicePlayer {
    VoicePlayer::start(file, from, speed, chosen::devices(), pretends().is_some())
}
