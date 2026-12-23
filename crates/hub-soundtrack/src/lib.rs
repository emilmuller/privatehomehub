//! Takes the sound out of short videos and plays it.

use std::{
    io::Cursor,
    sync::{Arc, mpsc},
    thread,
    time::Duration,
};

use hub_audio::{Pieces, Speakers};
use hub_sound::{Frame, RATE};
use rodio::{Decoder, Source};

/// A sound that is ready to be heard. Cheap to clone.
#[derive(Clone)]
pub struct Soundtrack(Arc<[Frame]>);

/// It is heard until this is dropped.
pub struct Playing(#[expect(dead_code, reason = "closes when it is dropped")] mpsc::Sender<()>);

impl Soundtrack {
    /// Takes the sound out of a video. `None` if it has none that we understand.
    pub fn of(video: Vec<u8>) -> Option<Self> {
        let len = video.len() as u64;
        let sound = Decoder::builder().with_data(Cursor::new(video)).with_byte_len(len).with_hint("mp4").build();
        let sound = sound.inspect_err(|error| tracing::debug!(%error, "a video without a sound")).ok()?;
        let mut pieces = Pieces::new(sound.sample_rate().get(), sound.channels().get()).ok()?;
        let samples: Vec<f32> = sound.collect();
        let mut frames = Vec::new();
        pieces.push(&samples, |frame| frames.push(frame));
        (!frames.is_empty()).then(|| Self(frames.into()))
    }

    pub fn seconds(&self) -> f64 {
        self.0.as_flattened().len() as f64 / RATE as f64
    }

    pub fn play(&self) -> Playing {
        let (playing, stop) = mpsc::channel();
        let sound = self.clone();
        // Opening the speakers can take a moment.
        let thread = thread::Builder::new().name("soundtrack".into()).spawn(move || {
            if let Err(error) = sound.heard(&stop) {
                tracing::warn!(%error, "a sound cannot be played");
            }
        });
        if let Err(error) = thread {
            tracing::warn!(%error, "a sound cannot be played");
        }
        Playing(playing)
    }

    fn heard(&self, stop: &mpsc::Receiver<()>) -> hub_audio::Result<()> {
        const PAUSE: Duration = Duration::from_millis(50);
        let speakers = Speakers::open(None)?;
        let mut player = speakers.player();
        let mut left = &self.0[..];
        while !speakers.is_broken() {
            while let Some((next, rest)) = left.split_first()
                && player.play(next)
            {
                left = rest;
            }
            let is_over = left.is_empty() && player.waiting().is_zero();
            let is_wanted = stop.recv_timeout(PAUSE) == Err(mpsc::RecvTimeoutError::Timeout);
            if is_over || !is_wanted {
                break;
            }
        }
        // It fades out in the last moment that the speakers are open.
        drop(player);
        thread::sleep(PAUSE);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sound_of_a_video() {
        let sound = Soundtrack::of(include_bytes!("../tests/beep.mov").to_vec()).unwrap();
        assert!((sound.seconds() - 0.5).abs() < 0.1, "{}", sound.seconds());
        // A tone, and not noise or silence.
        let samples = sound.0.as_flattened();
        let loud = samples.iter().fold(0_f32, |most, sample| most.max(sample.abs()));
        assert!((0.05..=1.).contains(&loud), "{loud}");
        let middle = &samples[samples.len() / 4..samples.len() / 4 + RATE / 5];
        let crossings = middle.windows(2).filter(|pair| pair[0] < 0. && pair[1] >= 0.).count();
        assert!(crossings.abs_diff(440 / 5) <= 1, "{crossings}");
        assert!(Soundtrack::of(b"nothing at all".to_vec()).is_none());
    }
}
