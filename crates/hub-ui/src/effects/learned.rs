//! What a graphics card has shown so far that it can do.

use std::time::Duration;

use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};

use super::{Card, Effects};

/// How long the graphics card worked on the usual frame of the last second, and how long it may.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub(super) struct Second {
    pub took: Duration,
    pub budget: Duration,
}

/// With fewer frames in a second nothing moves, and nobody sees whether they were slow.
const FEWEST: usize = 10;
/// Unless there were no more because the graphics card was busy with these for most of the time.
const FEWEST_SLOW: usize = 3;

/// How long the usual one of these frames took, which are all from the last `time`. Nothing if that says nothing.
pub(super) fn usual(mut times: Vec<Duration>, time: Duration) -> Option<Duration> {
    let fewest = if times.iter().sum::<Duration>() > time / 2 { FEWEST_SLOW } else { FEWEST };
    times.sort_unstable();
    times.get(times.len() / 2).copied().filter(|_| times.len() >= fewest)
}

/// The screen shows this many pictures in a second where nobody knows better.
const USUAL: Duration = Duration::from_micros(16_667);
/// More pictures than this in a second nobody misses, even if the screen could show them.
const FAST: Duration = Duration::from_micros(8_333);
/// The rest of the time is for other programs, and for the system, which puts all windows together.
const SHARE: f32 = 0.6;

impl Second {
    pub fn new(took: Duration, interval: Option<Duration>) -> Self {
        Self { took, budget: interval.unwrap_or(USUAL).max(FAST).mul_f32(SHARE) }
    }

    fn is_too_slow(self) -> bool {
        self.took > self.budget
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Learned {
    /// The name of the graphics card. Another one starts over.
    card: String,
    effects: Effects,
    /// When it was too slow the last time.
    slow: Second,
    /// How often it was, and when to try more again.
    failed: u32,
    again: Option<Timestamp>,
    /// Seconds in a row in which it was too slow, or was not.
    #[serde(skip)]
    slow_for: u32,
    #[serde(skip)]
    good_for: u32,
}

/// One slow second can have any reason, such as a program that starts.
const PATIENCE: u32 = 2;
/// Another program may need the graphics card for a while. If it is slow again after that, it gets more time each time.
const PAUSE: SignedDuration = SignedDuration::from_mins(10);
const LONGEST: SignedDuration = SignedDuration::from_hours(24 * 30);
/// So many seconds with everything mean that it was another program, and not the graphics card.
const PROVEN: u32 = 600;

impl Learned {
    pub fn effects(&self, card: &Card) -> Effects {
        if self.is_about(card) { self.effects } else { Effects::All }
    }

    /// What it was like when it was too much, if some of it is left out now.
    pub fn too_slow(&self, card: &Card) -> Option<Second> {
        (self.effects(card) != Effects::All).then_some(self.slow)
    }

    fn is_about(&self, card: &Card) -> bool {
        card.name().is_some_and(|name| name == self.card)
    }

    /// Says whether there is something else to see from now on.
    pub fn hear(&mut self, card: &Card, second: Second, now: Timestamp) -> bool {
        if !self.is_about(card) {
            let Some(name) = card.name() else { return false };
            *self = Self { card: name.into(), ..Self::default() };
        }
        if second.is_too_slow() {
            (self.slow_for, self.good_for) = (self.slow_for + 1, 0);
            let Some(less) = less(self.effects).filter(|_| self.slow_for >= PATIENCE) else { return false };
            self.failed += 1;
            let pause = PAUSE.saturating_mul(6_i32.saturating_pow(self.failed - 1)).min(LONGEST);
            (self.effects, self.slow, self.slow_for) = (less, second, 0);
            self.again = now.checked_add(pause).ok();
            return true;
        }
        (self.slow_for, self.good_for) = (0, self.good_for.saturating_add(1));
        let Some(more) = more(self.effects) else {
            if self.good_for == PROVEN {
                (self.failed, self.again) = (0, None);
            }
            return false;
        };
        if self.again.is_none_or(|again| now < again) {
            return false;
        }
        (self.effects, self.good_for) = (more, 0);
        true
    }
}

fn less(effects: Effects) -> Option<Effects> {
    match effects {
        Effects::All => Some(Effects::Reduced),
        Effects::Reduced => Some(Effects::Off),
        Effects::Off => None,
    }
}

fn more(effects: Effects) -> Option<Effects> {
    match effects {
        Effects::Off => Some(Effects::Reduced),
        Effects::Reduced => Some(Effects::All),
        Effects::All => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OLD: &str = "An old one";

    fn card(name: &'static str) -> Card {
        Card::Real(name.into())
    }

    /// On a screen with 60 pictures a second.
    fn second(milliseconds: u64) -> Second {
        Second::new(Duration::from_millis(milliseconds), Some(USUAL))
    }

    /// Hears the same for this many seconds, and says how often something changed.
    fn hear(learned: &mut Learned, milliseconds: u64, seconds: i64, from: Timestamp) -> usize {
        let at = |passed| from + SignedDuration::from_secs(passed);
        (0..seconds).filter(|passed| learned.hear(&card(OLD), second(milliseconds), at(*passed))).count()
    }

    #[test]
    fn few_frames_say_something_only_if_the_card_got_no_further() {
        let usual = |milliseconds, frames| {
            let time = Duration::from_secs(1);
            usual(vec![Duration::from_millis(milliseconds); frames], time).map(|took| took.as_millis())
        };
        assert_eq!(usual(3, 60), Some(3));
        assert_eq!(usual(3, 4), None, "nothing has moved");
        assert_eq!(usual(300, 3), Some(300));
        assert_eq!(usual(600, 1), None, "the first frame has a lot to get ready");
        assert_eq!(usual(0, 0), None);
    }

    #[test]
    fn a_fast_card_keeps_everything() {
        let mut learned = Learned::default();
        assert_eq!(hear(&mut learned, 2, 1000, Timestamp::UNIX_EPOCH), 0);
        assert_eq!(learned.effects(&card(OLD)), Effects::All);
        assert_eq!(learned.too_slow(&card(OLD)), None);
    }

    #[test]
    fn a_slow_one_takes_a_step_back_at_a_time() {
        let mut learned = Learned::default();
        let start = Timestamp::UNIX_EPOCH;
        assert_eq!(hear(&mut learned, 30, 1, start), 0, "one second can have any reason");
        assert_eq!(hear(&mut learned, 30, 1, start), 1);
        assert_eq!(learned.effects(&card(OLD)), Effects::Reduced);
        assert_eq!(learned.too_slow(&card(OLD)).map(|slow| slow.took.as_millis()), Some(30));
        assert_eq!(hear(&mut learned, 30, 60, start), 1, "there is nothing left to leave out");
        assert_eq!(learned.effects(&card(OLD)), Effects::Off);
        assert_eq!(learned.effects(&card("A new one")), Effects::All);
    }

    #[test]
    fn it_tries_again_and_waits_longer_each_time() {
        let mut learned = Learned::default();
        let mut now = Timestamp::UNIX_EPOCH;
        let mut waits = Vec::new();
        for _ in 0..3 {
            hear(&mut learned, 30, 2, now);
            assert_eq!(learned.effects(&card(OLD)), Effects::Reduced);
            let before = now;
            while learned.effects(&card(OLD)) == Effects::Reduced {
                now += SignedDuration::from_mins(5);
                hear(&mut learned, 5, 1, now);
            }
            waits.push((now - before).as_mins());
        }
        assert!(waits[0] < waits[1] && waits[1] < waits[2], "{waits:?}");
    }

    #[test]
    fn a_program_that_is_gone_is_forgotten() {
        let mut learned = Learned::default();
        let start = Timestamp::UNIX_EPOCH;
        hear(&mut learned, 30, 2, start);
        let later = start + SignedDuration::from_mins(11);
        assert_eq!(hear(&mut learned, 5, i64::from(PROVEN) + 1, later), 1);
        assert_eq!((learned.effects, learned.failed), (Effects::All, 0));
    }

    #[test]
    fn a_very_fast_screen_does_not_ask_for_more() {
        let fast = Second::new(Duration::from_millis(4), Some(Duration::from_millis(4)));
        assert!(!fast.is_too_slow());
    }
}
