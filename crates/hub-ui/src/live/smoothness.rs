//! How smooth a scene is. For the example `smooth`, and for the app when it runs with `HUB_WATCH=1`.

use std::time::Duration;
use web_time::Instant;

/// What happened since somebody asked the last time.
#[derive(Debug, Clone, Copy, Default)]
pub struct Smoothness {
    /// How many pictures were shown.
    pub pictures: u32,
    /// The longest that one stayed.
    pub longest: Duration,
    /// How long the graphics card needed for one, on average.
    pub takes: Duration,
    pub size: (u32, u32),
    /// Whether the graphics card draws into the window, or the app has to bring each picture there.
    pub is_direct: bool,
}

/// Counts for a [`Smoothness`].
pub(super) struct Count {
    since: Instant,
    last: Option<Instant>,
    took: Duration,
    now: Smoothness,
}

impl Default for Count {
    fn default() -> Self {
        Self { since: Instant::now(), last: None, took: Duration::ZERO, now: Smoothness::default() }
    }
}

impl Count {
    /// Another picture is there.
    pub fn add(&mut self, took: Duration, size: (u32, u32), is_direct: bool) {
        let now = Instant::now();
        let stayed = self.last.replace(now).map_or(Duration::ZERO, |last| now - last);
        self.took += took;
        let Smoothness { pictures, longest, .. } = self.now;
        let (pictures, longest) = (pictures + 1, longest.max(stayed));
        self.now = Smoothness { pictures, longest, takes: self.took / pictures, size, is_direct };
    }

    pub fn take(&mut self) -> Smoothness {
        // The one that is there now may have been there for a while.
        let stayed = self.last.map_or(Duration::ZERO, |last| last.elapsed().min(self.since.elapsed()));
        let now = self.now;
        // How long the last one stays belongs to what comes next, from now on.
        *self = Self { last: self.last.map(|_| Instant::now()), ..Self::default() };
        Smoothness { longest: now.longest.max(stayed), ..now }
    }

    /// The same, but only every few seconds.
    pub fn take_now_and_then(&mut self) -> Option<Smoothness> {
        (self.since.elapsed() > Duration::from_secs(2)).then(|| self.take())
    }
}
