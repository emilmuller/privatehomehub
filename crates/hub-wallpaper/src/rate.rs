//! How often there is a new picture. The wallpaper is behind everything else, so everything else comes first.
#![cfg_attr(not(windows), allow(dead_code, reason = "only Windows has a place for it"))]

use std::time::{Duration, Instant};

use hub_scenes::Pace;

/// The graphics card works on the pictures for no more than this part of the time.
const SHARE: f32 = 0.1;
/// With fewer pictures than this it is better if nothing moves.
const SLOWEST: Duration = Duration::from_millis(125);
/// How long it stands still after it was too slow. Something else may have needed the graphics card.
const BREAK: Duration = Duration::from_secs(300);
/// The first pictures take longer everywhere.
const REHEARSALS: u32 = 3;

pub struct Rate {
    usual: Duration,
    /// How long a picture takes, on average.
    takes: f32,
    pictures: u32,
    rests: Option<Instant>,
}

impl Rate {
    pub fn new(pace: Pace) -> Self {
        let usual = match pace {
            // From one to the next, a flake goes no further than a pixel or two.
            Pace::Falling => Duration::from_millis(33),
            Pace::Drifting => Duration::from_millis(50),
            // The earth turns, and nobody sees that happen.
            Pace::Turning => Duration::from_secs(60),
        };
        Self { usual, takes: 0., pictures: 0, rests: None }
    }

    /// How long all screens together took.
    pub fn learn(&mut self, took: Duration, now: Instant) {
        self.pictures += 1;
        let took = took.as_secs_f32();
        if self.pictures <= REHEARSALS {
            self.takes = took;
            return;
        }
        self.takes += (took - self.takes) * 0.05;
        if self.at_ease() > SLOWEST && self.usual < SLOWEST {
            tracing::info!(self.takes, "the wallpaper stands still for a while, because each picture takes too long");
            (self.rests, self.pictures) = (Some(now + BREAK), 0);
        }
    }

    pub fn is_too_slow(&self, now: Instant) -> bool {
        self.rests.is_some_and(|until| now < until)
    }

    pub fn takes(&self) -> f32 {
        self.takes
    }

    /// The time from one picture to the next.
    pub fn every(&self) -> Duration {
        self.usual.max(self.at_ease().min(SLOWEST))
    }

    fn at_ease(&self) -> Duration {
        Duration::from_secs_f32(self.takes / SHARE)
    }
}

/// When the next picture is due after the last one, if there is one every so often. The screen shows each picture of its
/// own for the same time, so something that moves only looks smooth if there is always the same number of them in between.
/// `beat` says when it began with one of them, and how long they are.
pub fn in_step(last: Instant, every: Duration, beat: Option<(Instant, Duration)>) -> Instant {
    /// Right after the screen has begun with one, there is the most time to draw the next one.
    const AFTER: f64 = 0.1;
    let Some((began, length)) = beat.filter(|(_, length)| !length.is_zero()) else { return last + every };
    let pictures = (every.as_secs_f64() / length.as_secs_f64()).round().max(1.);
    let due = last + length.mul_f64(pictures);
    let since = due.saturating_duration_since(began).as_secs_f64() / length.as_secs_f64();
    let began = began + length.mul_f64((since - AFTER).round().max(0.) + AFTER);
    // What is long ago says nothing about where the pictures of the screen are now.
    if since > 0. { began } else { due }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn after(pace: Pace, millis: f32) -> (Rate, Instant) {
        let (mut rate, now) = (Rate::new(pace), Instant::now());
        for _ in 0..200 {
            rate.learn(Duration::from_secs_f32(millis / 1000.), now);
        }
        (rate, now)
    }

    #[test]
    fn a_slow_card_gets_fewer_pictures() {
        assert_eq!(after(Pace::Falling, 0.5).0.every(), Duration::from_millis(33));
        let (rate, now) = after(Pace::Falling, 8.);
        assert!((79..=81).contains(&rate.every().as_millis()) && !rate.is_too_slow(now));
        let (rate, now) = after(Pace::Falling, 20.);
        assert!(rate.is_too_slow(now) && !rate.is_too_slow(now + BREAK));
    }

    #[test]
    fn what_hardly_moves_may_take_its_time() {
        let (rate, now) = after(Pace::Turning, 200.);
        assert!(!rate.is_too_slow(now));
        assert_eq!(rate.every(), Duration::from_secs(60));
    }

    #[test]
    fn pictures_keep_step_with_the_screen() {
        let began = Instant::now();
        let screen = Duration::from_secs_f64(1. / 60.);
        let mut last = began + Duration::from_millis(5);
        let mut gaps = Vec::new();
        for _ in 0..50 {
            let next = in_step(last, Duration::from_millis(33), Some((began, screen)));
            gaps.push((next - last).as_secs_f64() / screen.as_secs_f64());
            last = next;
        }
        assert!(gaps[1..].iter().all(|gap| (gap - 2.).abs() < 1e-3), "{gaps:?}");
        // A fast screen shows more pictures in the same time.
        let fast = Duration::from_secs_f64(1. / 144.);
        let next = in_step(last, Duration::from_millis(33), Some((began, fast)));
        let after = in_step(next, Duration::from_millis(33), Some((began, fast)));
        assert!(((after - next).as_secs_f64() / fast.as_secs_f64() - 5.).abs() < 1e-3);
        assert_eq!(in_step(last, Duration::from_millis(33), None), last + Duration::from_millis(33));
    }

    #[test]
    fn the_first_pictures_say_nothing() {
        let (mut rate, now) = (Rate::new(Pace::Falling), Instant::now());
        rate.learn(Duration::from_millis(900), now);
        assert!(!rate.is_too_slow(now));
        for _ in 0..3 {
            rate.learn(Duration::from_millis(1), now);
        }
        assert_eq!(rate.every(), Duration::from_millis(33));
    }
}
