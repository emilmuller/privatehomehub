//! What it sounds like when somebody calls. Made here, note by note, so there are no files to load.

use std::f32::consts::TAU;

use hub_sound::{FRAME, Frame, RATE, SILENCE};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    /// It rings here.
    Ringing,
    /// It rings at the others.
    Calling,
    /// A guest asks to join. Only once.
    Knock,
}

/// When a note begins, in seconds, how high it is, and how loud.
type Note = (f32, f32, f32);

/// Like a small set of bells, twice in a row and then a break.
const RINGING: &[Note] = &[
    (0.00, 659.26, 0.8),
    (0.14, 830.61, 0.8),
    (0.28, 987.77, 0.9),
    (0.42, 1318.51, 1.0),
    (0.84, 987.77, 0.7),
    (0.98, 1318.51, 0.9),
];
const RINGING_LASTS: f32 = 2.6;

/// Two soft notes, far apart.
const CALLING: &[Note] = &[(0.0, 440.0, 0.5), (0.22, 554.37, 0.5)];
const CALLING_LASTS: f32 = 2.8;

/// Short and up, so that it is not taken for a message, and soft enough for the middle of a conversation.
const KNOCK: &[Note] = &[(0.0, 587.33, 0.7), (0.13, 880.0, 0.9)];
pub const KNOCK_LASTS: f32 = 1.2;

/// A bell: a tone and two thinner ones above it that fade sooner.
fn bell(time: f32, pitch: f32) -> f32 {
    if time < 0.0 {
        return 0.0;
    }
    let begin = (time * 250.0).min(1.0);
    let part = |times: f32, loud: f32, fades: f32| (TAU * pitch * times * time).sin() * loud * (-time * fades).exp();
    begin * (part(1.0, 0.7, 4.5) + part(2.0, 0.2, 7.0) + part(3.01, 0.08, 11.0))
}

impl Tone {
    fn lasts(self) -> f32 {
        match self {
            Self::Ringing => RINGING_LASTS,
            Self::Calling => CALLING_LASTS,
            Self::Knock => KNOCK_LASTS,
        }
    }

    /// How many pieces of 10 ms there are before it starts over.
    pub fn pieces(self) -> usize {
        (self.lasts() * (RATE / FRAME) as f32) as usize
    }

    /// The `n`th 10 ms of it.
    pub fn piece(self, n: usize) -> Frame {
        let (notes, loud) = match self {
            Self::Ringing => (RINGING, 0.35),
            Self::Calling => (CALLING, 0.22),
            Self::Knock => (KNOCK, 0.2),
        };
        let mut sound = SILENCE;
        if self == Self::Knock && (n * FRAME) as f32 >= KNOCK_LASTS * RATE as f32 {
            return sound;
        }
        for (at, x) in sound.iter_mut().enumerate() {
            let samples = (n * FRAME + at) % (self.lasts() * RATE as f32) as usize;
            let time = samples as f32 / RATE as f32;
            *x = notes.iter().map(|(begins, pitch, louder)| bell(time - begins, *pitch) * louder).sum::<f32>() * loud;
        }
        sound
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_heard_but_never_too_loud() {
        for tone in [Tone::Ringing, Tone::Calling, Tone::Knock] {
            let sound: Vec<f32> = (0..600).flat_map(|n| tone.piece(n)).collect();
            let loudest = sound.iter().fold(0_f32, |most, x| most.max(x.abs()));
            assert!((0.05..0.8).contains(&loudest), "{tone:?}: {loudest}");
            // Nothing jumps, not even where it starts over.
            assert!(sound.windows(2).all(|two| (two[1] - two[0]).abs() < 0.12), "{tone:?}");
        }
    }
}
