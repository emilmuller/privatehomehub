//! Turns what a device records into pieces of 10 ms with one channel.

use hub_sound::{FRAME, Frame, RATE};
use rubato::{Fft, FixedSync, Resampler, audioadapter_buffers::direct::SequentialSlice};

use crate::{AudioError, Result};

pub struct Pieces {
    rate: usize,
    channels: usize,
    /// None if the device has the right speed already.
    resampler: Option<Fft<f32>>,
    raw: Vec<f32>,
    ready: Vec<f32>,
}

impl Pieces {
    pub fn new(rate: u32, channels: u16) -> Result<Self> {
        let rate = rate as usize;
        let make = || Fft::new(rate, RATE, rate / 100, 1, FixedSync::Input);
        let resampler = (rate != RATE).then(make).transpose().map_err(|error| AudioError::Device(error.to_string()))?;
        Ok(Self { rate, channels: usize::from(channels).max(1), resampler, raw: Vec::new(), ready: Vec::new() })
    }

    /// How many seconds before the sound that comes next the next piece begins.
    pub fn waiting(&self) -> f64 {
        let ready = self.ready.len() + self.resampler.as_ref().map_or(0, Resampler::output_delay);
        self.raw.len() as f64 / self.rate as f64 + ready as f64 / RATE as f64
    }

    /// Takes sound as it comes from the device, one sample of every channel after the other.
    pub fn push(&mut self, sound: &[f32], mut each: impl FnMut(Frame)) {
        let share = 1. / self.channels as f32;
        let mono = sound.chunks_exact(self.channels).map(|all| all.iter().sum::<f32>() * share);
        let Some(resampler) = &mut self.resampler else {
            self.ready.extend(mono);
            return self.pop(&mut each);
        };
        self.raw.extend(mono);
        loop {
            let need = resampler.input_frames_next();
            if self.raw.len() < need {
                break;
            }
            let made = SequentialSlice::new(&self.raw[..need], 1, need).ok().and_then(|from| {
                let made = resampler.process(&from, None).ok()?;
                Some(made.take_data())
            });
            self.raw.drain(..need);
            self.ready.extend(made.unwrap_or_default());
        }
        self.pop(&mut each);
    }

    fn pop(&mut self, each: &mut impl FnMut(Frame)) {
        let (pieces, _) = self.ready.as_chunks::<FRAME>();
        pieces.iter().for_each(|piece| each(*piece));
        let used = pieces.len() * FRAME;
        self.ready.drain(..used);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn any_microphone_gives_the_same_tone() {
        for (rate, channels) in [(48_000, 1), (48_000, 2), (44_100, 2), (16_000, 1), (96_000, 4)] {
            let mut pieces = Pieces::new(rate, channels).unwrap();
            let sample = |n: u32| (n as f32 / rate as f32 * 440. * std::f32::consts::TAU).sin() * 0.5;
            let sound: Vec<f32> = (0..rate).flat_map(|n| (0..channels).map(move |_| sample(n))).collect();
            let mut made = Vec::new();
            for (n, part) in sound.chunks(usize::from(channels) * 333).enumerate() {
                let begins = n as f64 * 333. / f64::from(rate) - pieces.waiting();
                // One sample is 0.02 ms.
                assert!((begins - made.len() as f64 / 48_000.).abs() < 0.000_03 || rate != 48_000, "{rate}: {begins}");
                pieces.push(part, |piece| made.extend(piece));
            }
            assert!(made.len() > 45_000 && made.len() <= 48_000, "{rate}: {}", made.len());
            let middle = &made[10_000..40_000];
            let power = middle.iter().map(|x| x * x).sum::<f32>() / middle.len() as f32;
            let crossings = middle.windows(2).filter(|two| two[0] < 0. && two[1] >= 0.).count();
            assert!((power - 0.125).abs() < 0.005 && crossings.abs_diff(275) <= 1, "{rate}: {power} {crossings}");
        }
    }
}
