//! Speakers and a microphone with clocks of their own, on a computer that hands sound over whenever it wants to.

use std::f64::consts::TAU;

use hub_sound::{FRAME, Frame, RATE, SILENCE, Timeline};

/// From -1 to 1, the same every time.
struct Chance(u32);

impl Chance {
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        f64::from(self.0) / f64::from(u32::MAX) * 2. - 1.
    }
}

/// A deep tone, of which one wave is as long as a piece.
fn tone(seconds: f64) -> f32 {
    (seconds * 100. * TAU).sin() as f32
}

/// How many milliseconds later than the microphone this piece is, if it has the tone. The same as 10 ms more or less.
fn behind(piece: &Frame, began: f64) -> f64 {
    let part = |shift: f64| -> f64 {
        let each = |(n, x): (usize, &f32)| f64::from(*x) * ((n as f64 / FRAME as f64 + shift) * TAU).sin();
        piece.iter().enumerate().map(each).sum()
    };
    (began * 100. - part(0.25).atan2(part(0.)) / TAU).rem_euclid(1.) * 10.
}

/// Plays the tone except in a pause, and gives for each piece of the microphone when it began and what was played.
/// Sound that is played comes `old` seconds after it began.
fn listen(faster: f64, old: f64, late: f64, wrong: f64, pause: std::ops::Range<f64>) -> Vec<(f64, Frame)> {
    let (mut timeline, mut chance) = (Timeline::default(), Chance(1));
    let mut waiting = Vec::new();
    for n in 0..4000 {
        // These speakers and this microphone never begin a piece at the same time.
        let began = 100.004 + 0.01 * f64::from(n) / faster;
        let sound = std::array::from_fn(|k| tone(began + k as f64 / RATE as f64 / faster));
        if !pause.contains(&began) {
            let came = began + old + (chance.next() + 1.) / 2. * late;
            waiting.push((sound, began + chance.next() * wrong, came));
        }
    }
    let mut waiting = waiting.into_iter().peekable();
    let mut hear = |n: i32| {
        let began = 100. + 0.01 * f64::from(n);
        let came = began + 0.011 + (chance.next() + 1.) / 2. * late;
        while let Some((sound, began, came)) = waiting.next_if(|(_, _, there)| *there <= came) {
            timeline.played(&sound, began, came);
        }
        (began, timeline.during(began + chance.next() * wrong, came))
    };
    (0..3900).map(&mut hear).collect()
}

/// The echo filter only has to learn a room again if this is off by more than a few samples. One is 0.02 ms.
fn stays_the_same(heard: &[(f64, Frame)], most: f64) {
    let first = behind(&heard[0].1, heard[0].0);
    for (began, piece) in heard {
        let off = (behind(piece, *began) - first + 5.).rem_euclid(10.) - 5.;
        assert!(off.abs() < most, "{off} ms off at {began}");
    }
}

#[test]
fn clocks_that_differ_do_not_matter() {
    let kinds = [
        (1., 0.011, 0., 0.),
        (1.0001, 0.011, 0.003, 0.),
        (0.9998, 0.011, 0.006, 0.0002),
        // As on Windows: it comes before it is heard.
        (1.00005, -0.01, 0.002, 0.),
    ];
    for (faster, old, late, wrong) in kinds {
        let heard = listen(faster, old, late, wrong, 0. ..0.);
        stays_the_same(&heard[500..], 0.03);
        let loud = |(_, piece): &(f64, Frame)| piece.iter().map(|x| x * x).sum::<f32>() / FRAME as f32;
        assert!(heard[100..].iter().all(|piece| (loud(piece) - 0.5).abs() < 0.05), "something was not there in time");
    }
}

#[test]
fn nothing_has_to_be_learned_again_after_a_pause() {
    let heard = listen(1.0001, 0.011, 0.003, 0.0001, 110. ..113.);
    assert!(heard[1050..1250].iter().all(|(_, piece)| *piece == SILENCE));
    stays_the_same(&[&heard[500..990], &heard[1310..]].concat(), 0.12);
    stays_the_same(&[&heard[500..990], &heard[1400..]].concat(), 0.03);
}
