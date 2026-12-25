//! When to show a picture, so that things move evenly and lips fit to what is heard.
//!
//! Pictures come when the network gets around to it: one is there at once, the next one 20 ms later, and one of which a
//! piece got lost only after another round trip. Shown as they come, everything would jerk, and after each lost piece
//! it would stand still. So each is shown as long after it was recorded as nearly all of them need.

use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

/// How much sound may wait before pictures wait for it as well. People do not notice less than that.
const BEFORE: Duration = Duration::from_millis(70);
/// How much later than the sound pictures may be, so that more of them come evenly. People do not notice that either.
const AFTER: Duration = Duration::from_millis(40);

/// How long to remember the shortest way...
const REMEMBERED: Duration = Duration::from_secs(30);
/// ...and how late pictures were.
const LATELY: Duration = Duration::from_secs(10);
/// So many of them may come too late: one of so many.
const MISSED: usize = 50;
/// If time goes back or on by more than this, somebody began again.
const JUMP: Duration = Duration::from_secs(10);
/// Things may move by this share faster or slower than they did, when pictures have to wait for less or for more.
const FASTER: f64 = 0.1;

/// For the pictures of one camera or one screen.
#[derive(Default)]
pub struct Moments {
    /// When the first one came and when it was recorded. Only differences from that mean something.
    first: Option<(Instant, Duration)>,
    /// When pictures came and how much longer than the first one they took. Each took shorter than all after it.
    shortest: VecDeque<(Instant, f64)>,
    /// The same for all of the last pictures.
    lately: VecDeque<(Instant, f64)>,
    /// How much longer than the shortest way they take until they are shown, in seconds.
    held: f64,
    /// When the last one was recorded, and when it was shown.
    last: Option<(Duration, Instant)>,
}

impl Moments {
    /// Says when to show a picture that was recorded `at` and is complete now. `waits` is how long sound waits after it
    /// came.
    pub fn next(&mut self, now: Instant, at: Duration, waits: Duration) -> Instant {
        if self.last.is_some_and(|(last, _)| last.abs_diff(at) > JUMP) {
            *self = Self::default();
        }
        let (came, recorded) = *self.first.get_or_insert((now, at));
        let took = (now - came).as_secs_f64() - (at.as_secs_f64() - recorded.as_secs_f64());

        while self.shortest.pop_back_if(|(_, other)| *other >= took).is_some() {}
        self.shortest.push_back((now, took));
        while self.shortest.pop_front_if(|(at, _)| now > *at + REMEMBERED).is_some() {}
        let shortest = self.shortest.front().map_or(took, |(_, took)| *took);
        self.lately.push_back((now, took));
        while self.lately.pop_front_if(|(at, _)| now > *at + LATELY).is_some() {}

        let mut all: Vec<f64> = self.lately.iter().map(|(_, took)| took - shortest).collect();
        let most = all.len() - 1 - all.len() / MISSED;
        let needed = *all.select_nth_unstable_by(most, f64::total_cmp).1;
        let wanted = needed.min((waits + AFTER).as_secs_f64()).max(waits.saturating_sub(BEFORE).as_secs_f64());
        let since = self.last.map_or(0., |(last, _)| at.saturating_sub(last).as_secs_f64());
        self.held = match self.last {
            Some(_) => self.held + (wanted - self.held).clamp(-since * FASTER, since * FASTER),
            None => wanted,
        };

        let shown = (at.as_secs_f64() - recorded.as_secs_f64()) + shortest + self.held;
        let shown = came + Duration::from_secs_f64(shown.max((now - came).as_secs_f64()));
        let shown = self.last.map_or(shown, |(_, last)| shown.max(last));
        self.last = Some((at, shown));
        shown
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EACH: Duration = Duration::from_millis(33);

    /// Shows pictures that take so many milliseconds, and gives how long each was seen before the next one.
    fn seen(took: impl Fn(u32) -> u64, waits: u64) -> Vec<Duration> {
        let (start, mut moments) = (Instant::now(), Moments::default());
        let mut before = start;
        let show = |n| {
            // Nothing overtakes anything.
            before = before.max(start + EACH * n + Duration::from_millis(took(n)));
            moments.next(before, EACH * n, Duration::from_millis(waits))
        };
        let shown: Vec<_> = (0..900).map(show).collect();
        shown.windows(2).map(|two| two[1] - two[0]).collect()
    }

    fn near(a: Duration, b: Duration) -> bool {
        a.abs_diff(b) <= Duration::from_millis(4)
    }

    #[test]
    fn pictures_come_evenly_after_a_moment() {
        // 40 ms, up to 20 more, and every tenth needs another 100 because a piece got lost.
        let seen = seen(|n| 40 + u64::from(n * 7 % 20) + if n % 10 == 0 { 100 } else { 0 }, 100);
        assert!(seen[300..].iter().all(|time| near(*time, EACH)), "{:?}", &seen[300..]);
    }

    #[test]
    fn nothing_waits_if_nothing_is_late() {
        let start = Instant::now();
        let mut moments = Moments::default();
        for n in 0..200 {
            let now = start + EACH * n + Duration::from_millis(40);
            assert_eq!(moments.next(now, EACH * n, Duration::from_millis(50)), now);
        }
    }

    #[test]
    fn lips_fit_to_what_is_heard() {
        let (start, mut moments) = (Instant::now(), Moments::default());
        let late = |now: Instant, shown: Instant| (shown - now).as_millis();
        for n in 0..300 {
            let now = start + EACH * n;
            assert_eq!(late(now, moments.next(now, EACH * n, Duration::from_millis(200))), 130);
        }
        // Pictures that come much later than the sound do not wait for each other.
        for n in 300..900 {
            let now = start + EACH * n + Duration::from_millis(if n % 5 == 0 { 0 } else { 300 });
            let shown = moments.next(now, EACH * n, Duration::from_millis(60));
            assert!(n < 700 || shown == now || n % 5 == 0 || shown - now < Duration::from_millis(5));
        }
    }

    #[test]
    fn a_new_beginning_is_shown_at_once() {
        let (start, mut moments) = (Instant::now(), Moments::default());
        moments.next(start, Duration::from_secs(3600), Duration::ZERO);
        let later = start + Duration::from_secs(5);
        assert_eq!(moments.next(later, Duration::ZERO, Duration::ZERO), later);
    }
}
