//! What time it is for the rules.

use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

/// Usually the time that it is. When rules only show what they would have done, it's the time that is played.
#[derive(Clone, Default)]
pub(crate) struct Time(Option<Rc<Played>>);

struct Played {
    begin: Instant,
    /// In milliseconds since 1970.
    from: i64,
    now: Cell<i64>,
}

impl Time {
    /// One that only goes on when [`Time::jump`] says so.
    pub fn played(from: i64) -> Self {
        Self(Some(Rc::new(Played { begin: Instant::now(), from, now: Cell::new(from) })))
    }

    pub fn is_played(&self) -> bool {
        self.0.is_some()
    }

    pub fn now(&self) -> Instant {
        let since = |played: &Played| Duration::from_millis((played.now.get() - played.from).max(0) as u64);
        self.0.as_ref().map_or_else(Instant::now, |played| played.begin + since(played))
    }

    /// In milliseconds since 1970.
    pub fn clock(&self) -> i64 {
        let real = || SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as i64;
        self.0.as_ref().map_or_else(real, |played| played.now.get())
    }

    /// The moment on the clock of an instant that is played.
    pub fn clock_at(&self, at: Instant) -> i64 {
        let Some(played) = &self.0 else { return self.clock() };
        // A timer that wants something half a millisecond later must not be early.
        played.from + at.saturating_duration_since(played.begin).as_micros().div_ceil(1000) as i64
    }

    pub fn jump(&self, to: i64) {
        if let Some(played) = &self.0 {
            played.now.set(played.now.get().max(to));
        }
    }
}
