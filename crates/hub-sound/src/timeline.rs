//! What the speakers play, in the time of the microphone.
//!
//! Both are devices with clocks of their own, and the computer hands their sound over whenever it gets around to it. The
//! part that takes out the echo needs both side by side and always equally far apart. If one comes 10 ms earlier or
//! later than before, it has to learn the room again, and until then the others hear themselves. So what counts here is
//! when something was recorded, and never when it arrived.

use std::{array, collections::VecDeque, f64::consts::PI, iter};

use crate::{FRAME, Frame, RATE, SILENCE};

/// Samples in a second, and in a piece.
const SECOND: f64 = RATE as f64;
const PIECE: f64 = FRAME as f64;

/// How many samples of what was played stay here: half a second.
const KEEP: usize = RATE / 2;
/// Seconds without a sound after which nothing plays. Before that, the next piece is only late.
const PAUSE: f64 = 0.015;

/// So many samples off, and something was lost, instead of a clock that is a bit slow. 5 ms.
const LOST: f64 = 240.;
/// It has to be off so many times in a row, because a clock can also be wrong once.
const SURE: u32 = 5;
/// Whatever is so many samples away is another place, and not the same one by a better clock. 0.5 ms.
const ELSEWHERE: f64 = 24.;

/// The most that what is played may stay behind, in seconds.
const FAR_BEHIND: f64 = 0.04;
/// More than what the first pieces needed, so that later ones are there in time as well.
const SPARE: f64 = 0.003;
/// After so many pieces it is clear how late the system hands them over. Half a second.
const CLEAR: usize = 50;
/// Of these, so many may be later than all others by chance.
const BY_CHANCE: usize = 2;
/// If of the last hundred pieces so many were not here in time, it was not clear after all.
const TOO_MANY: f64 = 25.;

/// Samples on each side that make up the sound between two of them.
const REACH: usize = 16;

#[derive(Default)]
pub struct Timeline {
    /// The newest samples. `end` counts all of them, so that is the number of the next one.
    played: VecDeque<f32>,
    end: f64,
    /// When the next piece begins, if nothing is lost.
    next: Option<f64>,
    /// How fast the clock of the speakers goes, which is needed while nothing plays.
    speakers: Follow,
    /// Where the microphone is in what is played.
    microphone: Follow,
    /// Seconds. As few as possible, because what is played has to come before its echo, and less than none if the system
    /// hands it over before it is heard. But whenever this changes, the echo filter has to learn the room again, and that
    /// takes seconds. So it stays the same.
    behind: f64,
    /// How old the first pieces were when they came.
    ages: Vec<f64>,
    /// How often something was not here in time, a while ago and now.
    missed: f64,
    /// Where the last piece ended.
    at: Option<f64>,
}

impl Timeline {
    /// Something that the speakers play. `began` is when, and `came` is when the system handed it over, both in seconds
    /// and by the clock that also tells about the microphone.
    pub fn played(&mut self, sound: &Frame, began: f64, came: f64) {
        if self.ages.len() < CLEAR {
            self.ages.push(came - began);
        }
        let pause = self.next.map_or(0., |next| began - next);
        if pause > PAUSE {
            let samples = (pause * self.samples_a_second()).round();
            self.speakers.pieces = 0;
            // When it began and when it ended are both only what the clock says.
            self.microphone.doubt[0] += 2. * self.speakers.noise;
            self.end += samples;
            self.played.extend(iter::repeat_n(0., KEEP.min(samples as usize)));
        }
        self.speakers.next(began * SECOND);
        self.played.extend(sound);
        self.end += PIECE;
        self.next = Some(began + PIECE / SECOND);
        self.played.drain(..self.played.len().saturating_sub(KEEP));
    }

    fn samples_a_second(&self) -> f64 {
        SECOND * PIECE / (PIECE + self.speakers.drift)
    }

    /// What was played when the microphone heard the piece that began and came at these times, or a little before.
    pub fn during(&mut self, began: f64, came: f64) -> Frame {
        let Some(next) = self.next else { return SILENCE };
        let (from, to) = self.microphone.next(self.end + (began - next) * self.samples_a_second());
        self.stay_behind(came - began, (to - self.end + REACH as f64) / SECOND);
        let behind = self.behind * SECOND;
        let end = to - behind;
        let from = self.at.filter(|at| (end - at - PIECE).abs() < ELSEWHERE).unwrap_or(from - behind);
        // No clock is off by more than this. If a guess got better, it comes slowly.
        let off = (end - from - PIECE).clamp(-0.15, 0.15);
        self.at = Some(from + PIECE + off);
        self.read(from, off)
    }

    /// `age` is how old this piece of the microphone was when it came, and `late` how much too late the last sample came
    /// that belongs to it.
    fn stay_behind(&mut self, age: f64, late: f64) {
        let nothing_plays = late > FAR_BEHIND;
        self.missed = self.missed * 0.99 + f64::from(u8::from(late > self.behind && !nothing_plays));
        if self.missed > TOO_MANY {
            (self.ages, self.missed) = (Vec::new(), 0.);
        }
        if (1..CLEAR).contains(&self.ages.len()) {
            let mut ages = self.ages.clone();
            ages.sort_by(f64::total_cmp);
            let oldest = ages[ages.len().saturating_sub(BY_CHANCE + 1)];
            // In the worst case, the next one that is played comes right after this one of the microphone.
            let needed = oldest - age + (PIECE + REACH as f64) / SECOND + SPARE;
            // It only changes if that is worth it.
            if needed > self.behind || self.at.is_none() {
                self.behind = needed.clamp(-FAR_BEHIND, FAR_BEHIND);
            }
        }
    }

    /// One piece from this place on, which is a bit longer or shorter than what the speakers got.
    fn read(&self, from: f64, off: f64) -> Frame {
        let first = self.end - self.played.len() as f64;
        let whole = from.floor();
        let (begin, end) = (between(from - whole), between(from - whole + off));
        let start = (whole - first) as i64 - REACH as i64;
        let there = |n: i64| usize::try_from(n).ok().and_then(|n| self.played.get(n)).copied().unwrap_or(0.);
        let near: [f32; FRAME + 2 * REACH] = array::from_fn(|n| there(start + n as i64));
        array::from_fn(|n| {
            let along = n as f32 / PIECE as f32;
            let shares = begin.iter().zip(&end).map(|(begin, end)| begin + (end - begin) * along);
            near[n..].iter().zip(shares).map(|(x, share)| x * share).sum()
        })
    }
}

/// How much of each sample near a place goes into the sound at that place.
fn between(part: f64) -> [f32; 2 * REACH + 1] {
    array::from_fn(|n| {
        let away = PI * (n as f64 - REACH as f64 - part);
        if away.abs() < 1e-9 {
            return 1.;
        }
        let fade = 0.5 + 0.5 * (away / (REACH as f64 + 1.)).cos();
        (away.sin() / away * fade) as f32
    })
}

/// Finds out how two clocks go, from what they say, which is never exact: a Kalman filter.
struct Follow {
    /// Where the next piece begins, and by how much more than its length each one moves.
    place: f64,
    drift: f64,
    /// How wrong these two may be: the first, both together, the second.
    doubt: [f64; 3],
    /// How wrong what the clocks say usually is.
    noise: f64,
    pieces: u32,
    lost: u32,
}

impl Default for Follow {
    fn default() -> Self {
        // Up to 0.1 ms wrong, and clocks of sound cards are rarely off by more than 100 millionths.
        let drift = PIECE * 100e-6;
        Self { place: 0., drift: 0., doubt: [0., 0., drift * drift], noise: 25., pieces: 0, lost: 0 }
    }
}

impl Follow {
    /// Takes where a piece begins, by what the clocks say, and gives where it really begins and ends.
    fn next(&mut self, said: f64) -> (f64, f64) {
        self.lost = if (said - self.place).abs() > LOST { self.lost + 1 } else { 0 };
        if self.pieces == 0 || self.lost >= SURE {
            // What was found out about the clocks stays true.
            (self.place, self.doubt[0], self.doubt[1], self.pieces, self.lost) = (said, self.noise, 0., 0, 0);
        }
        self.pieces += 1;
        let mut begin = self.place;
        if self.lost == 0 {
            let [place, both, _] = self.doubt;
            let (off, expected) = (said - self.place, place + self.noise);
            let (now, later) = (place / expected, both / expected);
            begin += now * off;
            self.drift += later * off;
            self.doubt[2] -= later * both;
            self.doubt[1] -= now * both;
            self.doubt[0] -= now * place;
            let learn = if self.pieces < 100 { 0.05 } else { 0.005 };
            self.noise = (self.noise + (off * off - expected).max(-self.noise / 2.) * learn).clamp(0.01, 2000.);
        }
        self.place = begin + PIECE + self.drift;
        let [place, both, drift] = self.doubt;
        // Clocks change a little when they get warm.
        self.doubt = [place + 2. * both + drift + 1e-6, both + drift, drift + 1e-12];
        (begin, self.place)
    }
}
