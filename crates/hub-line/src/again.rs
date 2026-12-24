//! Sound that got lost, once more.
//!
//! On a short way, like the Wi-Fi at home, asking for a lost packet brings it back before anybody misses it. On a long
//! way it would come too late. So if things get lost there and a voice is only a small part of what fits, all of it is
//! sent a second time a moment later. On a slow line only what the packets after it tell about it is left.
//!
//! WebRTC could do the first part by itself, but then it would also fill every quiet line with packets that say nothing,
//! which leaves no room for a voice on a slow one.

use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

/// Longer ago is of no use to anybody.
const USEFUL: Duration = Duration::from_millis(80);
/// How long to wait before asking for the same packet again.
const PATIENCE: Duration = Duration::from_millis(40);
/// If so many are missing at once, more is wrong than a few lost packets.
const MOST: u16 = 12;

/// The end where sound arrives.
#[derive(Default)]
pub struct Gaps {
    newest: Option<u16>,
    missing: Vec<Gap>,
}

struct Gap {
    number: u16,
    since: Instant,
    asked: Option<Instant>,
}

impl Gaps {
    /// A packet came. Returns the numbers of those that should be sent once more. `shuffle` is how long after others
    /// packets still come by themselves.
    pub fn came(&mut self, now: Instant, number: u16, shuffle: Duration) -> Vec<u16> {
        let ahead = self.newest.map_or(1, |newest| number.wrapping_sub(newest));
        if ahead > 0x8000 {
            self.missing.retain(|gap| gap.number != number);
        } else if ahead > 0 {
            self.newest = Some(number);
            let missing = if ahead <= MOST { 1..ahead } else { 1..1 };
            self.missing.extend(missing.rev().map(|back| Gap {
                number: number.wrapping_sub(back),
                since: now,
                asked: None,
            }));
        }
        self.missing.retain(|gap| now < gap.since + USEFUL);
        let is_due = |gap: &&mut Gap| gap.asked.map_or(now >= gap.since + shuffle, |asked| now >= asked + PATIENCE);
        let due = self.missing.iter_mut().filter(is_due);
        due.map(|gap| {
            gap.asked = Some(now);
            gap.number
        })
        .collect()
    }
}

/// What was heard lately, by time. What comes twice is only passed on once.
#[derive(Default)]
pub struct Heard(VecDeque<u32>);

impl Heard {
    /// Whether this is new.
    pub fn came(&mut self, time: u32) -> bool {
        let is_new = !self.0.contains(&time);
        if is_new {
            if self.0.len() >= 100 {
                self.0.pop_front();
            }
            self.0.push_back(time);
        }
        is_new
    }
}

/// What was said a moment ago, by number, with the time when it was said.
#[derive(Default)]
pub struct Said(VecDeque<(u16, u32, Vec<u8>)>);

impl Said {
    pub fn keep(&mut self, number: u16, time: u32, data: &[u8]) {
        if self.0.len() >= 30 {
            self.0.pop_front();
        }
        self.0.push_back((number, time, data.to_vec()));
    }

    pub fn find(&self, number: u16) -> Option<(u32, Vec<u8>)> {
        self.0.iter().rfind(|(other, ..)| *other == number).map(|(_, time, data)| (*time, data.clone()))
    }
}

pub fn write(numbers: &[u16]) -> Vec<u8> {
    numbers.iter().flat_map(|number| number.to_be_bytes()).collect()
}

pub fn read(data: &[u8]) -> impl Iterator<Item = u16> {
    data.as_chunks::<2>().0.iter().take(usize::from(MOST)).map(|number| u16::from_be_bytes(*number))
}
