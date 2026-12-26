// Added for Private Home Hub.
//! The clock that everything in a window glides by ([`crate::fast::pose`] and [`crate::fast::hover_look`]).
//!
//! The first picture of something that opens takes the longest, because all of it has to be built. By the usual clock that
//! time belongs to the animation, which is then a good part further in the second picture: it jumps where it should begin to
//! grow. macOS starts the clock once the first picture is there. This one does the same, because it never goes on by much
//! more from one picture to the next than it did before. If every picture takes long, it runs as fast as the usual one
//! again after a few, so nothing takes longer on a slow computer.

use gpui_scheduler::Instant;
use std::time::Duration;

/// A picture on a screen with 60 of them each second, and a little more, because they don't come evenly.
const PICTURE: Duration = Duration::from_millis(20);
/// How much longer a step can be than the one before.
const MORE: f32 = 1.5;
/// Nothing moved before a picture that comes this long after the last one.
const REST: Duration = Duration::from_millis(400);

#[derive(Default)]
pub(crate) struct GlideClock {
    /// What the usual clock and this one said last, and how far this one went then.
    last: Option<(Instant, Instant, Duration)>,
}

impl GlideClock {
    /// What time it is on this clock, for a picture that begins `now`.
    pub(crate) fn go(&mut self, now: Instant) -> Instant {
        let (time, step) = match self.last {
            Some((before, time, step)) => {
                let most = PICTURE.max(step.mul_f32(MORE));
                let gone = now.saturating_duration_since(before);
                let step = gone.min(most);
                // How long nothing was drawn says nothing about how long a picture takes.
                (time + step, if gone > REST { Duration::ZERO } else { step })
            }
            None => (now, Duration::ZERO),
        };
        self.last = Some((now, time, step));
        time
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How far the clock goes for pictures that take this long.
    fn steps(pictures: &[u64]) -> Vec<u128> {
        let mut clock = GlideClock::default();
        let mut now = Instant::now();
        let mut last = clock.go(now);
        let mut step = |takes: &u64| {
            now += Duration::from_millis(*takes);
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
}
