//! People go first. A lot of what the hub does is for nobody in particular: it looks through everything for the search, or
//! catches up with calendars elsewhere. A small computer is slow enough with what people wait for, and right after a start
//! everything happens at once.

use std::{future::pending, sync::Arc, time::Duration};

use parking_lot::Mutex;
use tokio::{
    sync::watch,
    time::{Instant, sleep_until, timeout},
};

use crate::Live;

/// An app asks for several things in a row, and for the next ones when it has the first answers.
const IN_A_ROW: Duration = Duration::from_millis(300);

/// Nothing waits for longer than this, and no longer than there was time for it before. So at least half of the time is
/// for the work, even if somebody always asks for something, such as an app that uploads all photos of a phone.
const PATIENCE: Duration = Duration::from_secs(5);

#[derive(Clone)]
pub(crate) struct First(Arc<Inner>);

struct Inner {
    asked: watch::Sender<Asked>,
    patience: Mutex<Patience>,
}

#[derive(Clone, Copy)]
struct Asked {
    waiting: usize,
    /// If nobody asks for anything until then.
    calm_from: Instant,
}

/// How long the work still lets people go first. It gets used up while work waits, and comes back while none does.
struct Patience {
    left: Duration,
    at: Instant,
    /// So many pieces of work wait now.
    waiting: usize,
}

impl Patience {
    fn left(&mut self) -> Duration {
        let now = Instant::now();
        let passed = now - self.at;
        self.left = if self.waiting > 0 { self.left.saturating_sub(passed) } else { PATIENCE.min(self.left + passed) };
        self.at = now;
        self.left
    }
}

impl Default for First {
    fn default() -> Self {
        let now = Instant::now();
        Self(Arc::new(Inner {
            asked: watch::Sender::new(Asked { waiting: 0, calm_from: now }),
            patience: Mutex::new(Patience { left: PATIENCE, at: now, waiting: 0 }),
        }))
    }
}

/// Somebody waits for an answer for as long as this is there.
pub struct Waits(First);

impl Drop for Waits {
    fn drop(&mut self) {
        self.0.0.asked.send_modify(|asked| {
            asked.waiting -= 1;
            asked.calm_from = asked.calm_from.max(Instant::now() + IN_A_ROW);
        });
    }
}

/// Work that waits. It can be given up at any time.
struct Resting<'a>(&'a Inner);

impl Drop for Resting<'_> {
    fn drop(&mut self) {
        let mut patience = self.0.patience.lock();
        patience.left();
        patience.waiting -= 1;
    }
}

impl Live {
    pub fn somebody_waits(&self) -> Waits {
        self.first.0.asked.send_modify(|asked| asked.waiting += 1);
        Waits(self.first.clone())
    }

    /// The hub begins, and all apps that lost it come back within this time.
    pub fn expects_people(&self, within: Duration) {
        self.first.0.asked.send_modify(|asked| asked.calm_from = Instant::now() + within);
    }

    /// For work that nobody waits for, before each part of it: comes back once everybody has their answer, or after a few
    /// seconds. Hold nothing in the meantime that somebody could need, such as a lock or a connection to a database. What
    /// somebody has just changed is no such work, because they look for it in the next moment.
    pub async fn let_people_go_first(&self) {
        let inner = &*self.first.0;
        let (left, _resting) = {
            let mut patience = inner.patience.lock();
            let left = patience.left();
            patience.waiting += 1;
            (left, Resting(inner))
        };
        let mut all = inner.asked.subscribe();
        let calm = async {
            loop {
                let Asked { waiting, calm_from } = *all.borrow_and_update();
                let is_calm = async {
                    match waiting {
                        0 => sleep_until(calm_from).await,
                        _ => pending().await,
                    }
                };
                tokio::select! {
                    () = is_calm => return,
                    _ = all.changed() => {}
                }
            }
        };
        let _ = timeout(left, calm).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn work_waits_until_everybody_has_their_answer() {
        let (live, began) = (Live::default(), Instant::now());
        live.let_people_go_first().await;
        assert_eq!(began.elapsed(), Duration::ZERO, "nobody is there");

        let (one, other) = (live.somebody_waits(), live.somebody_waits());
        let (work, answers) = (live.clone(), async {
            tokio::time::sleep(Duration::from_secs(1)).await;
            drop(one);
            tokio::time::sleep(Duration::from_secs(1)).await;
            drop(other);
        });
        tokio::join!(work.let_people_go_first(), answers);
        assert_eq!(began.elapsed(), Duration::from_secs(2) + IN_A_ROW);
    }

    #[tokio::test(start_paused = true)]
    async fn work_gets_half_of_the_time_even_if_there_is_always_somebody() {
        let (live, began) = (Live::default(), Instant::now());
        let _upload = live.somebody_waits();
        live.let_people_go_first().await;
        assert_eq!(began.elapsed(), PATIENCE);
        let (mut works, began) = (Duration::ZERO, Instant::now());
        for seconds in [1, 3, 2, 1, 4] {
            let work = Duration::from_secs(seconds);
            tokio::time::sleep(work).await;
            works += work;
            // Several wait at the same time, and one of them gives up.
            let gives_up = timeout(Duration::from_millis(100), live.let_people_go_first());
            let _ = tokio::join!(live.let_people_go_first(), live.let_people_go_first(), gives_up);
        }
        assert_eq!(began.elapsed(), works * 2);
    }

    #[tokio::test(start_paused = true)]
    async fn the_apps_come_back_first_after_a_start() {
        let (live, began) = (Live::default(), Instant::now());
        live.expects_people(Duration::from_secs(4));
        drop(live.somebody_waits());
        live.let_people_go_first().await;
        assert_eq!(began.elapsed(), Duration::from_secs(4));
    }
}
