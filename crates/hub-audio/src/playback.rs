//! What the computer plays, before it gets to the speakers. So it is as clear as the original, and nobody has to choose
//! which speakers it is taken from.

use std::{collections::VecDeque, fmt::Display};

use hub_sound::{FRAME, RATE, Stereo};
use wasapi::{AudioCaptureClient, AudioClient, Direction, Handle, SampleType, StreamMode, WaveFormat, initialize_mta};

use crate::{AudioError, Result};

/// Which part of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Plays {
    /// All programs but this one. Otherwise people in a call would hear themselves.
    AllOthers,
    /// One program, by the number of its process, and those it started.
    Program(u32),
}

/// Records for as long as it exists. Belongs to the thread that opened it.
pub struct Playback {
    client: AudioClient,
    capture: AudioCaptureClient,
    ready: Handle,
    waiting: VecDeque<u8>,
}

/// Two channels of numbers with 32 bits.
const EACH: usize = 8;
/// More than this never waits. If the computer is that busy, old sound is worth nothing. A fifth of a second.
const MOST: usize = 20 * FRAME * EACH;
/// How long to wait for more, in milliseconds.
const PATIENCE: u32 = 20;

fn failed(error: impl Display) -> AudioError {
    AudioError::Device(error.to_string())
}

impl Playback {
    pub fn open(plays: Plays) -> Result<Self> {
        initialize_mta().ok().map_err(failed)?;
        let (program, is_it) = match plays {
            Plays::AllOthers => (std::process::id(), false),
            Plays::Program(program) => (program, true),
        };
        let mut client = AudioClient::new_application_loopback_client(program, is_it).map_err(failed)?;
        let format = WaveFormat::new(32, 32, SampleType::Float, RATE, 2, None);
        // The system makes this out of whatever each program plays.
        let mode = StreamMode::EventsShared { autoconvert: true, buffer_duration_hns: 200_000 };
        client.initialize_client(&format, Direction::Capture, mode, None).map_err(failed)?;
        let ready = client.set_get_eventhandle().map_err(failed)?;
        let capture = client.get_audiocaptureclient().map_err(failed)?;
        client.start_stream().map_err(failed)?;
        Ok(Self { client, capture, ready, waiting: VecDeque::new() })
    }

    /// The next 10 ms, or `None` if nothing came for a moment.
    pub fn next(&mut self) -> Result<Option<Stereo>> {
        if self.waiting.len() < FRAME * EACH {
            // Nothing comes while nothing plays, so waiting in vain is no failure.
            _ = self.ready.wait_for_event(PATIENCE);
            while self.capture.get_next_packet_size().map_err(failed)?.is_some_and(|frames| frames > 0) {
                self.capture.read_from_device_to_deque(&mut self.waiting).map_err(failed)?;
            }
            let old = self.waiting.len().saturating_sub(MOST);
            self.waiting.drain(..old);
        }
        if self.waiting.len() < FRAME * EACH {
            return Ok(None);
        }
        let mut bytes = self.waiting.drain(..FRAME * EACH);
        let mut number = || f32::from_le_bytes(std::array::from_fn(|_| bytes.next().unwrap_or_default()));
        Ok(Some(std::array::from_fn(|_| [number(), number()])))
    }
}

impl Drop for Playback {
    fn drop(&mut self) {
        if let Err(error) = self.client.stop_stream() {
            tracing::debug!("What the computer plays is still recorded: {error}");
        }
    }
}
