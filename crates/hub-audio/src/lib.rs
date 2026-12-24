//! Microphones and loudspeakers.
//!
//! [`Speakers`] mix any number of [`Player`]s. [`Microphone`] gives sound without echo and noise, see `hub-sound`. It is
//! off until somebody opens one, and that may only happen after a person asked for it. [`Playback`] is what the computer
//! plays, for whoever shares a screen.

mod microphone;
mod pieces;
#[cfg(windows)]
mod playback;
#[cfg(not(windows))]
#[path = "no_playback.rs"]
mod playback;
mod speakers;

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use cpal::{
    Device, ErrorKind,
    traits::{DeviceTrait, HostTrait},
};

pub use microphone::Microphone;
pub use pieces::Pieces;
pub use playback::{Playback, Plays};
pub use speakers::{Player, Speakers};

#[derive(Debug, thiserror::Error)]
pub enum AudioError {
    #[error("there is none")]
    None,
    /// The settings of the system keep apps from using it.
    #[error("the system does not allow it")]
    NotAllowed,
    #[error("{0}")]
    Device(String),
}

pub type Result<T> = std::result::Result<T, AudioError>;

impl From<cpal::Error> for AudioError {
    fn from(error: cpal::Error) -> Self {
        match error.kind() {
            ErrorKind::PermissionDenied => Self::NotAllowed,
            ErrorKind::DeviceNotAvailable => Self::None,
            _ => Self::Device(error.to_string()),
        }
    }
}

/// A microphone or speakers, to choose from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub id: String,
    pub name: String,
    pub is_usual: bool,
}

fn choices(devices: impl Iterator<Item = Device>, usual: Option<Device>) -> Vec<Choice> {
    let usual = usual.and_then(|usual| usual.id().ok());
    let choice = |device: Device| {
        let id = device.id().ok()?;
        let name = device.description().ok()?.name().to_owned();
        Some(Choice { name, is_usual: Some(&id) == usual.as_ref(), id: id.to_string() })
    };
    devices.filter_map(choice).collect()
}

/// Only looks at names. Nothing is recorded.
pub fn microphones() -> Vec<Choice> {
    let host = cpal::default_host();
    host.input_devices().map(|all| choices(all, host.default_input_device())).unwrap_or_default()
}

pub fn speakers() -> Vec<Choice> {
    let host = cpal::default_host();
    host.output_devices().map(|all| choices(all, host.default_output_device())).unwrap_or_default()
}

/// The device with this id, or the usual one if it is not there at the moment.
fn device(id: Option<&str>, input: bool) -> Result<Device> {
    let host = cpal::default_host();
    let chosen = id.and_then(|id| host.device_by_id(&id.parse().ok()?));
    let usual = || if input { host.default_input_device() } else { host.default_output_device() };
    chosen.or_else(usual).ok_or(AudioError::None)
}

/// The device that [`device`] finds, by its id.
fn in_use(id: Option<&str>, input: bool) -> Option<String> {
    Some(device(id, input).ok()?.id().ok()?.to_string())
}

/// A microphone and speakers, by their ids. `None` if there are none.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Pair {
    pub microphone: Option<String>,
    pub speakers: Option<String>,
}

impl Pair {
    /// What would open now for these choices. That changes when somebody connects something or turns it off.
    pub fn now(microphone: Option<&str>, speakers: Option<&str>) -> Self {
        Self { microphone: in_use(microphone, true), speakers: in_use(speakers, false) }
    }
}

/// A stream says so when something is wrong with it. Most of it passes.
fn failed(broken: &AtomicBool, error: &cpal::Error) {
    match error.kind() {
        ErrorKind::Xrun | ErrorKind::RealtimeDenied | ErrorKind::DeviceChanged => tracing::debug!("Sound: {error}"),
        _ => {
            tracing::warn!("Sound stopped: {error}");
            broken.store(true, Relaxed);
        }
    }
}
