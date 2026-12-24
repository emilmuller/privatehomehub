//! Effects take the graphics card a while for each picture. On a small computer that can be longer than a camera needs
//! for the next one, and then everything would be late. So some pictures are left out before that happens.

use std::time::Duration;

/// This much of the time is for everything else that the card has to do, such as compressing the picture.
const SHARE: f64 = 0.8;
/// No picture comes exactly when it should.
const EARLY: Duration = Duration::from_millis(3);

#[derive(Default)]
pub struct Pace {
    /// How long one picture takes, without the odd slow one.
    took: Duration,
    last: Option<Duration>,
}

impl Pace {
    /// Whether there is time for the picture that was taken at this moment.
    pub fn has_time(&mut self, at: Duration) -> bool {
        let needed = self.took.div_f64(SHARE);
        let has_time = self.last.is_none_or(|last| at.saturating_sub(last) + EARLY >= needed);
        if has_time {
            self.last = Some(at);
        }
        has_time
    }

    pub fn took(&mut self, time: Duration) {
        self.took = if self.took.is_zero() { time } else { self.took.mul_f64(0.9) + time.mul_f64(0.1) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How many of 60 pictures in a second there is time for, if each takes so many milliseconds.
    fn in_a_second(milliseconds: u64) -> usize {
        let mut pace = Pace::default();
        pace.took(Duration::from_millis(milliseconds));
        (0..60).filter(|n| pace.has_time(Duration::from_secs(1) * *n / 60)).count()
    }

    #[test]
    fn a_slow_card_gets_fewer_pictures() {
        assert_eq!([3, 12, 22, 35].map(in_a_second), [60, 60, 30, 20]);
    }

    #[test]
    fn one_slow_picture_changes_nothing() {
        let mut pace = Pace::default();
        [5, 5, 60, 5].into_iter().for_each(|time| pace.took(Duration::from_millis(time)));
        assert!(pace.has_time(Duration::ZERO) && pace.has_time(Duration::from_millis(16)));
    }
}
