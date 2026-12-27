use std::{
    collections::HashMap,
    hash::Hash,
    time::{Duration, Instant},
};

use parking_lot::Mutex;

/// Slows down guessing: the first attempts are free, then the wait doubles every time.
///
/// Attempts are counted when a sign-in starts, not when it fails. With OPAQUE the app finds out by itself that a
/// password was wrong, so an attacker would simply never report a failure.
pub struct Throttle<K> {
    free: u32,
    longest: Duration,
    attempts: Mutex<HashMap<K, Attempts>>,
}

struct Attempts {
    count: u32,
    last: Instant,
}

/// Attempts are forgotten after this long without a new one.
const MEMORY: Duration = Duration::from_secs(60 * 60);

impl<K: Eq + Hash> Throttle<K> {
    pub fn new(free: u32, longest: Duration) -> Self {
        Self { free, longest, attempts: Mutex::default() }
    }

    /// Notes an attempt. Returns false if it comes too early and must be refused.
    pub fn attempt(&self, key: K) -> bool {
        self.attempt_at(key, Instant::now())
    }

    fn attempt_at(&self, key: K, now: Instant) -> bool {
        let mut attempts = self.lock();
        if attempts.len() > 10_000 {
            attempts.retain(|_, a| now.duration_since(a.last) < MEMORY);
        }
        let entry = attempts.entry(key).or_insert(Attempts { count: 0, last: now });
        if now.duration_since(entry.last) > MEMORY {
            entry.count = 0;
        }
        let wait = match entry.count.checked_sub(self.free) {
            Some(extra) => Duration::from_secs(1 << extra.min(20)).min(self.longest),
            None => Duration::ZERO,
        };
        if now.duration_since(entry.last) < wait {
            return false;
        }
        entry.count += 1;
        entry.last = now;
        true
    }

    /// How many attempts there were lately.
    pub fn count(&self, key: &K) -> u32 {
        let recent = |attempts: &&Attempts| attempts.last.elapsed() < MEMORY;
        self.lock().get(key).filter(recent).map_or(0, |attempts| attempts.count)
    }

    /// Forgets the attempts after a successful sign-in.
    pub fn succeeded(&self, key: &K) {
        self.lock().remove(key);
    }

    fn lock(&self) -> parking_lot::MutexGuard<'_, HashMap<K, Attempts>> {
        self.attempts.lock()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guessing_gets_slower_and_success_resets_it() {
        let throttle = Throttle::new(3, Duration::from_secs(60));
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        assert!((0..3).all(|_| throttle.attempt_at("emil", at(0))));
        assert!(!throttle.attempt_at("emil", at(0)));
        assert!(throttle.attempt_at("anna", at(0)));
        assert!(throttle.attempt_at("emil", at(1)));
        assert!(!throttle.attempt_at("emil", at(2)));
        assert!(throttle.attempt_at("emil", at(3)));
        throttle.succeeded(&"emil");
        assert!(throttle.attempt_at("emil", at(3)));
    }
}
