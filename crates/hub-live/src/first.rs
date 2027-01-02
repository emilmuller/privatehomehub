//! People go first. A lot of what the hub does is for nobody in particular: it looks through everything for the search, or
//! catches up with calendars elsewhere. A small computer is slow enough with what people wait for, and right after a start
//! everything happens at once.

use std::{future::pending, sync::Arc, time::Duration};

use tokio::{
    sync::watch,
    time::{Instant, sleep_until, timeout},
};

use crate::Live;

/// An app asks for several things in a row, and for the next ones when it has the first answers.
const IN_A_ROW: Duration = Duration::from_millis(300);

/// Nothing waits for longer than this, or it would never be done while somebody uploads all their photos.
const PATIENCE: Duration = Duration::from_secs(5);

#[derive(Clone)]
pub(crate) struct First(Arc<watch::Sender<Asked>>);

#[derive(Clone, Copy)]
struct Asked {
    waiting: usize,
    /// If nobody asks for anything until then.
    calm_from: Instant,
}

impl Default for First {
    fn default() -> Self {
        Self(Arc::new(watch::Sender::new(Asked { waiting: 0, calm_from: Instant::now() })))
    }
}

/// Somebody waits for an answer for as long as this is there.
pub struct Waits(First);

impl Drop for Waits {
    fn drop(&mut self) {
        self.0.0.send_modify(|asked| {
            asked.waiting -= 1;
            asked.calm_from = asked.calm_from.max(Instant::now() + IN_A_ROW);
        });
    }
}

impl Live {
    pub fn somebody_waits(&self) -> Waits {
        self.first.0.send_modify(|asked| asked.waiting += 1);
        Waits(self.first.clone())
    }

    /// The hub begins, and all apps that lost it come back within this time.
    pub fn expects_people(&self, within: Duration) {
        self.first.0.send_modify(|asked| asked.calm_from = Instant::now() + within);
    }

    /// For work that nobody waits for, before each part of it: comes back once everybody has their answer, or after a few
    /// seconds. Hold nothing in the meantime that somebody could need, such as a lock or a connection to a database.
    pub async fn let_people_go_first(&self) {
        let mut all = self.first.0.subscribe();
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
        let _ = timeout(PATIENCE, calm).await;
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

        // It gets on, even if there is always somebody.
        let (_upload, began) = (live.somebody_waits(), Instant::now());
        live.let_people_go_first().await;
        assert_eq!(began.elapsed(), PATIENCE);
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
