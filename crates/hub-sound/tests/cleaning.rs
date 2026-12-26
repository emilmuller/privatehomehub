//! What can be said without recordings of people. `examples` has the programs that measure how good it sounds.

use hub_extras::Extra;
use hub_sound::{Cleaner, FRAME, Frame, Noise, SILENCE};

/// Noise that is the same every time.
struct Hiss(u32);

impl Hiss {
    fn next(&mut self, loud: f32) -> Frame {
        std::array::from_fn(|_| {
            self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (self.0 as f32 / u32::MAX as f32 * 2. - 1.) * loud
        })
    }
}

fn filter() -> Noise {
    Noise::new(Extra::NOISE_CANCELLATION.files().unwrap().read("noise.onnx").unwrap()).unwrap()
}

fn decibels(sound: &[Frame]) -> f32 {
    let power = sound.iter().flatten().map(|x| x * x).sum::<f32>() / (sound.len() * FRAME) as f32;
    10. * (power + 1e-12).log10()
}

#[test]
fn hiss_goes_away() {
    let (mut noise, mut hiss) = (filter(), Hiss(1));
    let heard: Vec<Frame> = (0..200).map(|_| hiss.next(0.05)).collect();
    let mut left = heard.clone();
    for piece in &mut left {
        noise.filter(piece).unwrap();
    }
    let (before, after) = (decibels(&heard[100..]), decibels(&left[100..]));
    assert!(after < before - 25., "{before} dB became {after} dB");
}

#[test]
fn silence_stays_silent_and_costs_nothing_new() {
    let mut noise = filter();
    for _ in 0..20 {
        let mut piece = SILENCE;
        noise.filter(&mut piece).unwrap();
        assert!(decibels(&[piece]) < -90.);
    }
}

/// The speakers play something that changes all the time, and the microphone hears it 30 ms later and quieter.
#[test]
fn echo_goes_away() {
    let (mut cleaner, mut hiss) = (Cleaner::new(), Hiss(2));
    let played: Vec<Frame> = (0_u16..500).map(|n| hiss.next(0.1 + 0.1 * (f32::from(n) / 7.).sin())).collect();
    let mut plain = Vec::new();
    for (n, piece) in played.iter().enumerate() {
        cleaner.played(piece).unwrap();
        let heard = n.checked_sub(3).map_or(SILENCE, |before| played[before].map(|x| x * 0.4));
        plain.push(cleaner.clean(&heard).unwrap().plain);
    }
    let (before, after) = (decibels(&played[300..497]) - 8., decibels(&plain[303..]));
    assert!(after < before - 30., "{before} dB became {after} dB");
}
