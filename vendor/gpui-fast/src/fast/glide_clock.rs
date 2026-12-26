// Added for Private Home Hub.
//! The clock that everything in a window glides by: [`crate::fast::pose`], [`crate::fast::hover_look`], springs, and
//! whatever asks [`Window::glided`].
//!
//! The first picture of something that opens takes the longest, because all of it has to be built. By the usual clock that
//! time belongs to the animation, which is then a good part further in the second picture: it jumps where it should begin to
//! grow. macOS starts the clock once the first picture is there. This one does the same, because it never goes on by much
//! more from one picture to the next than it did before. If every picture takes long, it runs as fast as the usual one
//! again after a few, so nothing takes longer on a slow computer.

use crate::{App, Window};
use gpui_scheduler::Instant;
use std::{collections::VecDeque, time::Duration};

/// A picture on a screen with 60 of them each second, and a little more, because they don't come evenly.
const PICTURE: Duration = Duration::from_millis(20);
/// How much longer a step can be than the one before.
const MORE: f32 = 1.5;
/// Nothing moved before a picture that comes this long after the last one.
const REST: Duration = Duration::from_millis(400);
/// It remembers so many pictures. Before those, it goes as the usual one.
const KNOWN: usize = 256;

#[derive(Default)]
pub(crate) struct GlideClock {
    pictures: VecDeque<Picture>,
    /// How far it went with the last picture.
    step: Duration,
}

struct Picture {
    /// By the usual clock.
    began: Instant,
    drawn: Option<Instant>,
    /// What this one said.
    time: Instant,
}

impl GlideClock {
    /// What time it is on this clock, for a picture that begins `now`.
    pub(crate) fn go(&mut self, now: Instant) -> Instant {
        let time = match self.pictures.back() {
            Some(last) => {
                let gone = now.saturating_duration_since(last.began);
                let step = gone.min(PICTURE.max(self.step.mul_f32(MORE)));
                // How long nothing was drawn says nothing about how long a picture takes.
                self.step = if gone > REST { Duration::ZERO } else { step };
                last.time + step
            }
            None => now,
        };
        if self.pictures.len() == KNOWN {
            self.pictures.pop_front();
        }
        self.pictures.push_back(Picture {
            began: now,
            drawn: None,
            time,
        });
        time
    }

    /// The last picture is drawn.
    pub(crate) fn drawn(&mut self, now: Instant) {
        if let Some(last) = self.pictures.back_mut() {
            last.drawn = Some(now);
        }
    }

    /// What this clock said at some moment of the usual one. While a picture is drawn, it stands still.
    fn at(&self, moment: Instant) -> Instant {
        let next = self
            .pictures
            .partition_point(|picture| picture.began <= moment);
        let Some(last) = next.checked_sub(1).map(|at| &self.pictures[at]) else {
            // It was before all that it knows.
            return self.pictures.front().map_or(moment, |first| {
                let before = first.began.saturating_duration_since(moment);
                first.time.checked_sub(before).unwrap_or(first.time)
            });
        };
        if last.drawn.is_none_or(|drawn| moment <= drawn) {
            return last.time;
        }
        // It never went further than to what it said for the next one.
        let most = self
            .pictures
            .get(next)
            .map_or(PICTURE, |next| next.time.duration_since(last.time));
        last.time + moment.duration_since(last.began).min(most)
    }
}

impl Window {
    /// How far something is that began to move so long ago. It is a little less than that if a picture took long in the
    /// meantime, so that nothing jumps ahead. See `fast/glide_clock.rs`.
    pub fn glided(&self, gone: Duration, cx: &App) -> Duration {
        let now = cx.background_executor().now();
        let clock = &self.retained_state.glide_clock;
        let began = now.checked_sub(gone).unwrap_or(now);
        clock.at(now).saturating_duration_since(clock.at(began))
    }

    /// What time it is on the clock that everything in this window glides by, for what is worked out while drawing. It is
    /// the same until the picture is done, and is only good for comparing with what it said before.
    pub fn glide_time(&self, cx: &App) -> Instant {
        let now = cx.background_executor().now();
        self.retained_state.glide_clock.at(now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn ms(time: u64) -> Duration {
        Duration::from_millis(time)
    }

    /// How far the clock goes for pictures that take this long.
    fn steps(pictures: &[u64]) -> Vec<u128> {
        let mut clock = GlideClock::default();
        let mut now = Instant::now();
        let mut last = clock.go(now);
        let mut step = |takes: &u64| {
            now += ms(*takes);
            let before = std::mem::replace(&mut last, clock.go(now));
            last.duration_since(before).as_millis()
        };
        pictures.iter().map(&mut step).collect()
    }

    #[test]
    fn it_does_not_jump_after_a_picture_that_took_long() {
        assert_eq!(steps(&[16, 17, 90, 16, 7, 7]), [16, 17, 25, 16, 7, 7]);
        assert_eq!(steps(&[5000, 80, 16, 80]), [20, 20, 16, 24]);
    }

    #[test]
    fn it_is_as_fast_as_any_other_on_a_slow_computer() {
        assert_eq!(steps(&[33; 4]), [20, 30, 33, 33]);
        assert_eq!(steps(&[50; 5]), [20, 30, 45, 50, 50]);
    }

    #[test]
    fn something_begins_with_the_first_picture_after_a_click_or_with_the_one_that_it_is_built_in() {
        let mut clock = GlideClock::default();
        let start = Instant::now();
        clock.go(start);
        clock.drawn(start + ms(5));
        // Nothing moves for a while. Then a click opens something, and its first picture takes 80 ms.
        let click = start + ms(3000);
        let first = clock.go(start + ms(3002));
        assert_eq!(first - clock.at(click), ms(0));
        let built = start + ms(3050);
        assert_eq!(clock.at(built), first, "it stands still meanwhile");
        clock.drawn(start + ms(3082));
        let second = clock.go(start + ms(3084));
        assert_eq!(second - clock.at(click), ms(20));
        assert_eq!(second - clock.at(built), ms(20));
        clock.drawn(start + ms(3088));
        // Another click between two pictures.
        assert_eq!(clock.at(start + ms(3092)) - second, ms(8));
        let third = clock.go(start + ms(3100));
        assert_eq!(third - clock.at(start + ms(3092)), ms(8));
        // What began before all that it knows.
        assert_eq!(start - clock.at(start - ms(500)), ms(500));
    }
}
