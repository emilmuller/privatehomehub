//! The time of the pictures. The screen shows them at even distances, but the app hears about each one a little early or
//! a little late, depending on what else it does. Whatever flies would tremble if it went by that.

use std::time::Duration;
use web_time::Instant;

pub(super) struct Clock {
    /// When the last picture was, as far as anybody can see.
    at: Instant,
    /// How far they usually are apart, in seconds.
    apart: f32,
}

/// After a longer break than this, a scene goes on as if it had been this long.
const LONGEST: f32 = 0.25;

impl Clock {
    pub fn new() -> Self {
        Self { at: Instant::now(), apart: 0. }
    }

    /// Seconds since the last picture, for the one that belongs to this frame of the screen.
    pub fn tick(&mut self, now: Instant) -> f32 {
        let passed = now.saturating_duration_since(self.at).as_secs_f32();
        if passed > LONGEST {
            self.at = now;
            return LONGEST;
        }
        if self.apart == 0. {
            self.apart = passed;
        }
        let late = passed - self.apart;
        // Otherwise the screen has left some out, or shows them at another pace from now on.
        let is_usual = late.abs() < self.apart * 0.5;
        self.apart += late * 0.1;
        // It follows slowly, so that it never drifts away from the real time.
        let shown = if is_usual { passed - late * 0.85 } else { passed };
        self.at += Duration::from_secs_f32(shown.max(0.));
        shown.max(0.)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: f32 = 1. / 60.;

    fn run(late: impl Fn(u32) -> f32) -> Vec<f32> {
        let begin = Instant::now();
        let mut clock = Clock { at: begin, apart: 0. };
        (1..600).map(|n| clock.tick(begin + Duration::from_secs_f32(n as f32 * FRAME + late(n)))).collect()
    }

    #[test]
    fn pictures_are_even_when_the_app_is_not() {
        // The app hears about every third picture 4 ms late.
        let steps = run(|n| if n % 3 == 0 { 0.004 } else { 0. });
        let far = steps[60..].iter().map(|step| (step - FRAME).abs()).fold(0., f32::max);
        assert!(far < 0.0012, "{far}");
        let sum: f32 = steps.iter().sum();
        assert!((sum - 599. * FRAME).abs() < 0.01, "{sum}");
    }

    #[test]
    fn a_picture_that_is_left_out_counts() {
        let begin = Instant::now();
        let mut clock = Clock { at: begin, apart: 0. };
        for n in 1..100 {
            clock.tick(begin + Duration::from_secs_f32(n as f32 * FRAME));
        }
        let long = clock.tick(begin + Duration::from_secs_f32(101. * FRAME));
        assert!((long - 2. * FRAME).abs() < 0.002, "{long}");
        assert_eq!(clock.tick(begin + Duration::from_secs(60)), LONGEST);
    }
}
