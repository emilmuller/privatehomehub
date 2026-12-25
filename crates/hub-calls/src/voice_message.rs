//! Voice messages: recording one to send, and playing those that came.

use std::{
    sync::{
        Arc,
        mpsc::{self, TryRecvError},
    },
    thread,
};

use hub_sound::Frame;
use tokio::sync::{oneshot, watch};

use crate::{
    Devices, Trouble,
    alone::{PIECES_SHOWN, loudness, play, record},
    voice_file::{Faster, VoiceFile, Writer},
};

/// How many pieces of 10 ms fit into one. It ends by itself after an hour, in case somebody forgets that it still goes on.
const LONGEST: usize = 100 * 60 * 60;
/// How many bars show how loud it is.
const BARS: usize = 48;

/// What a [`Recorder`] does at the moment.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Recording {
    /// The microphone takes a moment to open.
    Starting,
    On {
        seconds: f32,
        /// From 0 to 1.
        level: f32,
    },
    /// The longest that one can be. It can still be sent.
    Full,
    Failed(Trouble),
}

/// Something that somebody said.
#[derive(Debug, Clone)]
pub struct VoiceMessage {
    /// Opus in an Ogg file.
    pub file: Vec<u8>,
    pub seconds: f32,
    /// How loud it is over time, to be drawn.
    pub waves: Vec<u8>,
}

/// Records until it is finished. When it is dropped, what was recorded is forgotten.
pub struct Recorder {
    enough: mpsc::Sender<()>,
    now: watch::Receiver<Recording>,
    message: oneshot::Receiver<VoiceMessage>,
}

impl Recorder {
    pub fn start(devices: Devices, pretend: bool) -> Self {
        let ((enough, stop), (tell, now)) = (mpsc::channel(), watch::channel(Recording::Starting));
        let (done, message) = oneshot::channel();
        thread::spawn(move || {
            let mut writer = match Writer::new(devices.wanted()) {
                Ok(writer) => writer,
                Err(error) => {
                    tracing::warn!("Nothing can be recorded: {error}");
                    tell.send_replace(Recording::Failed(Trouble::NoMicrophone));
                    return;
                }
            };
            let mut levels = Vec::new();
            let hear = |sound: Frame| {
                // Only fails for sound of a length that Opus does not know.
                if levels.len() < LONGEST && writer.push(&sound).is_ok() {
                    levels.push(loudness(&sound));
                }
                if levels.len() == LONGEST {
                    tell.send_replace(Recording::Full);
                } else if levels.len().is_multiple_of(PIECES_SHOWN) {
                    let level = levels.iter().rev().take(PIECES_SHOWN).copied().fold(0., f32::max);
                    tell.send_replace(Recording::On { seconds: levels.len() as f32 / 100., level });
                }
            };
            // Whoever waits for it asks once, whoever does not want it any more drops the other side.
            let is_wanted = std::cell::Cell::new(true);
            let goes_on = || match stop.try_recv() {
                Err(TryRecvError::Empty) => true,
                Ok(()) => false,
                Err(TryRecvError::Disconnected) => {
                    is_wanted.set(false);
                    false
                }
            };
            if let Err(trouble) = record(&devices, pretend, goes_on, hear) {
                tell.send_replace(Recording::Failed(trouble));
                return;
            }
            if is_wanted.get()
                && let Some(file) = writer.finish()
            {
                let message = VoiceMessage { file, seconds: levels.len() as f32 / 100., waves: waves(&levels) };
                _ = done.send(message);
            }
        });
        Self { enough, now, message }
    }

    pub fn now(&self) -> watch::Receiver<Recording> {
        self.now.clone()
    }

    /// `None` when nothing was recorded.
    pub async fn finish(self) -> Option<VoiceMessage> {
        _ = self.enough.send(());
        self.message.await.ok()
    }
}

/// A few bars for something of any length, where the loudest is as high as it gets.
fn waves(levels: &[f32]) -> Vec<u8> {
    let average = |part: &[f32]| part.iter().sum::<f32>() / part.len().max(1) as f32;
    let bars = (0..BARS).map(|bar| {
        let begin = bar * levels.len() / BARS;
        let end = ((bar + 1) * levels.len() / BARS).max(begin + 1).min(levels.len());
        average(&levels[begin.min(end)..end])
    });
    let bars: Vec<f32> = bars.collect();
    let loudest = bars.iter().copied().fold(0.05, f32::max);
    bars.iter().map(|bar| (bar / loudest * 255.) as u8).collect()
}

impl VoiceFile {
    /// For one that came without waves, from another app.
    pub fn waves(&self) -> Vec<u8> {
        let levels: Vec<f32> =
            self.from(0.).map(|sound| sound.map(|piece| loudness(&piece)).collect()).unwrap_or_default();
        waves(&levels)
    }
}

/// How far a [`VoicePlayer`] is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Playing {
    /// In seconds of the message, no matter how fast it plays.
    At(f32),
    Over(Option<Trouble>),
}

/// Plays a voice message until it is over or dropped.
pub struct VoicePlayer {
    _stop: mpsc::Sender<()>,
    now: watch::Receiver<Playing>,
}

impl VoicePlayer {
    /// From so many seconds on, so many times as fast as it was said.
    pub fn start(file: Arc<VoiceFile>, from: f32, speed: f32, devices: Devices, pretend: bool) -> Self {
        let ((stop, stopped), (tell, now)) = (mpsc::channel(), watch::channel(Playing::At(from)));
        thread::spawn(move || {
            let goes_on = |played: usize| {
                tell.send_replace(Playing::At(from + played as f32 / 100. * speed));
                stopped.try_recv() == Err(TryRecvError::Empty)
            };
            let ended = match file.from(from) {
                Ok(sound) if speed > 1. => play(&devices, pretend, Faster::new(sound, speed), goes_on),
                Ok(sound) => play(&devices, pretend, sound, goes_on),
                Err(error) => {
                    tracing::warn!("A voice message cannot be played: {error}");
                    Err(Trouble::NoSpeakers)
                }
            };
            tell.send_replace(Playing::Over(ended.err()));
        });
        Self { _stop: stop, now }
    }

    pub fn now(&self) -> watch::Receiver<Playing> {
        self.now.clone()
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    #[tokio::test]
    async fn a_message_is_recorded_and_played() {
        let recorder = Recorder::start(Devices::default(), true);
        let mut now = recorder.now();
        now.wait_for(|now| matches!(now, Recording::On { seconds, .. } if *seconds > 0.4)).await.unwrap();
        let message = recorder.finish().await.unwrap();
        assert!((0.4..2.).contains(&message.seconds), "{}", message.seconds);
        assert_eq!((message.waves.len(), message.waves.iter().max()), (BARS, Some(&255)));
        let file = Arc::new(VoiceFile::open(message.file).unwrap());
        assert!((file.seconds() - message.seconds).abs() < 0.001);
        assert_eq!(file.waves().len(), BARS);

        let began = Instant::now();
        let player = VoicePlayer::start(file, 0.1, 2., Devices::default(), true);
        let mut now = player.now();
        now.wait_for(|now| matches!(now, Playing::At(at) if *at > 0.2)).await.unwrap();
        now.wait_for(|now| *now == Playing::Over(None)).await.unwrap();
        assert!(began.elapsed() < Duration::from_secs_f32(message.seconds + 0.3));
    }

    #[tokio::test]
    async fn nothing_stays_of_one_that_was_dropped() {
        let recorder = Recorder::start(Devices::default(), true);
        let mut now = recorder.now();
        drop(recorder);
        // The other side goes away without a message.
        while now.changed().await.is_ok() {}
        assert!(!matches!(*now.borrow(), Recording::Failed(_)));
    }

    #[test]
    fn waves_of_any_length() {
        assert_eq!(waves(&[]), [0; BARS]);
        assert_eq!(waves(&[0.5]).len(), BARS);
        let half: Vec<f32> = (0..1000).map(|n| if n < 500 { 0.2 } else { 0.4 }).collect();
        let bars = waves(&half);
        assert_eq!((bars[0], bars[BARS - 1]), (127, 255));
    }
}
