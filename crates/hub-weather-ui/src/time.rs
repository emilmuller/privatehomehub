//! Which moment is shown. Everything glides to another one, and comes back to now.

use std::time::Instant;

const HOUR: f64 = 3600.;
const DAY: f64 = 24. * HOUR;
/// How fast it gets there. After a third of a second, a twentieth of the way is left.
const PULL: f64 = 9.;
/// Closer than this it is there, in seconds of the time that is shown.
const THERE: f64 = 30.;
/// Hours that go by in a second of a time lapse.
const LAPSE: f64 = 1.7;

pub struct Time {
    /// None is now.
    picked: Option<f64>,
    /// How far the hours are behind what was picked, and how far the sky is.
    behind: f64,
    sky_behind: f64,
    last: Instant,
    pub is_playing: bool,
}

impl Time {
    pub fn new() -> Self {
        Self { picked: None, behind: 0., sky_behind: 0., last: Instant::now(), is_playing: false }
    }

    pub fn is_now(&self) -> bool {
        self.picked.is_none()
    }

    /// The moment that is about to be shown.
    pub fn aim(&self, now: f64) -> f64 {
        self.picked.unwrap_or(now)
    }

    /// What the hours show.
    pub fn shown(&self, now: f64) -> f64 {
        self.aim(now) - self.behind
    }

    /// What the sky shows. To go to the same hour of another day, it does not go through all the nights in between.
    pub fn sky(&self, now: f64) -> f64 {
        self.aim(now) - self.sky_behind
    }

    pub fn moves(&self) -> bool {
        self.is_playing || self.behind != 0. || self.sky_behind != 0.
    }

    /// Glides to a moment, or back to now.
    pub fn go(&mut self, to: Option<f64>, now: f64) {
        if !self.moves() {
            self.last = Instant::now();
        }
        let way = to.unwrap_or(now) - self.aim(now);
        self.behind += way;
        self.sky_behind += way;
        if self.sky_behind.abs() > 15. * HOUR {
            self.sky_behind = (self.sky_behind + DAY / 2.).rem_euclid(DAY) - DAY / 2.;
        }
        self.picked = to;
        self.is_playing = false;
    }

    /// Is there at once, because it is in somebody's hand.
    pub fn hold(&mut self, at: f64) {
        self.picked = Some(at);
        (self.behind, self.sky_behind, self.is_playing) = (0., 0., false);
    }

    pub fn play(&mut self, now: f64) {
        self.picked = Some(self.aim(now));
        self.is_playing = true;
        self.last = Instant::now();
    }

    /// Moves on by as much as has passed since the last time.
    pub fn go_on(&mut self, end: f64, calmly: bool) {
        let passed = self.last.elapsed().as_secs_f64().min(0.1);
        self.last = Instant::now();
        self.go_on_by(passed, end, calmly);
    }

    fn go_on_by(&mut self, passed: f64, end: f64, calmly: bool) {
        let left = if calmly { 0. } else { (-passed * PULL).exp() };
        for behind in [&mut self.behind, &mut self.sky_behind] {
            *behind *= left;
            if behind.abs() < THERE {
                *behind = 0.;
            }
        }
        if let (true, Some(at)) = (self.is_playing, &mut self.picked) {
            *at += passed * LAPSE * HOUR;
            if *at >= end {
                *at = end;
                self.is_playing = false;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_glides_there_and_back() {
        let (now, end) = (1e9, 1e9 + 9. * DAY);
        let mut time = Time::new();
        time.go(Some(now + 3. * DAY + 2. * HOUR), now);
        assert_eq!(time.shown(now), now);
        // The sky is only two hours away from the same time on that day.
        assert_eq!(time.sky(now), now + 3. * DAY);
        time.go_on_by(0.1, end, false);
        assert!(time.shown(now) > now + DAY && time.moves());
        for _ in 0..20 {
            time.go_on_by(0.1, end, false);
        }
        assert!(!time.moves());
        assert_eq!(time.shown(now), now + 3. * DAY + 2. * HOUR);
        time.go(None, now);
        time.go_on_by(0.016, end, true);
        assert!(time.is_now() && !time.moves());
    }

    #[test]
    fn a_time_lapse_ends_with_the_forecast() {
        let now = 1e9;
        let mut time = Time::new();
        time.play(now);
        for _ in 0..30 {
            time.go_on_by(0.1, now + 4. * HOUR, false);
        }
        assert_eq!(time.shown(now), now + 4. * HOUR);
        assert!(!time.is_playing);
    }
}
