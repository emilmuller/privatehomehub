//! News between two homes, of which none may get lost.
//!
//! A home says that something changed, and the other one asks how it is now. Between the two, answers can overtake each
//! other, connections break and hubs restart, so both halves keep at it for as long as the other home is there. If it is
//! not, everything is asked again when it comes back.

use std::{
    sync::{Arc, PoisonError},
    time::Duration,
};

use futures::FutureExt;
use tokio::sync::Notify;
use uuid::Uuid;

use crate::{Homes, HomesError, door::Changes};

pub(crate) const FIRST_PAUSE: Duration = Duration::from_millis(250);
pub(crate) const LONGEST_PAUSE: Duration = Duration::from_secs(60);

/// How many changes are told in one go, and how many are listened to.
pub(crate) const MOST_TOPICS: usize = 100;

impl Homes {
    /// Asks another home how something is now, with `look`, and writes it down. For everything that is copied from there,
    /// whenever there is news about it ([`crate::HomeNews`]).
    ///
    /// Nobody looks twice at the same time, so an old answer never replaces a newer one. If this is called while somebody
    /// looks, they look once more after that. If it fails while the other home is there, it is tried again, unless their hub
    /// does not know what it was asked for.
    pub fn learn<L, F, E>(&self, home: Uuid, what: &str, look: L)
    where
        L: Fn() -> F + Send + 'static,
        F: Future<Output = Result<(), E>> + Send,
        E: Into<HomesError> + Send,
    {
        let key = (home, what.to_owned());
        let again = Arc::new(Notify::new());
        {
            let mut learning = self.0.learning.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(again) = learning.get(&key) {
                return again.notify_one();
            }
            learning.insert(key.clone(), again.clone());
        }
        let homes = self.clone();
        tokio::spawn(async move {
            let mut pause = FIRST_PAUSE;
            loop {
                let failed: Option<HomesError> = look().await.map_err(Into::into).err();
                if let Some(error) = &failed {
                    tracing::debug!(%error, what = key.1, "it is not known what is new in another home");
                }
                let is_worth_it = failed.is_some_and(|error| !matches!(error, HomesError::NotSupported));
                let is_again = is_worth_it && homes.is_here(home);
                {
                    // Whoever calls from now on finds nobody looking, and looks themselves.
                    let mut learning = homes.0.learning.lock().unwrap_or_else(PoisonError::into_inner);
                    if again.notified().now_or_never().is_some() {
                        continue;
                    }
                    if !is_again {
                        learning.remove(&key);
                        return;
                    }
                }
                _ = tokio::time::timeout(pause, again.notified()).await;
                pause = (pause * 2).min(LONGEST_PAUSE);
            }
        });
    }

    /// Tells another home that something changed, if it is there. Costs next to nothing, however often it is called: what
    /// comes while the last one is on its way becomes one.
    pub fn tell(&self, home: Uuid, topic: &str) {
        let mut telling = self.0.telling.lock().unwrap_or_else(PoisonError::into_inner);
        let is_busy = telling.contains_key(&home);
        telling.entry(home).or_default().insert(topic.into());
        if !is_busy {
            tokio::spawn(self.clone().tell_all(home));
        }
    }

    async fn tell_all(self, home: Uuid) {
        let mut pause = FIRST_PAUSE;
        loop {
            // What changes again while this is on its way is told again.
            let topics: Vec<String> = {
                let mut telling = self.0.telling.lock().unwrap_or_else(PoisonError::into_inner);
                let topics = telling.entry(home).or_default();
                if topics.is_empty() {
                    telling.remove(&home);
                    return;
                }
                std::iter::from_fn(|| topics.pop_first()).take(MOST_TOPICS).collect()
            };
            let changes = Changes { topics };
            let Err(error) = self.post::<()>(home, "/changed", &changes).await else {
                pause = FIRST_PAUSE;
                continue;
            };
            // Whoever is away asks again for everything when they are back.
            if !self.is_here(home) {
                self.0.telling.lock().unwrap_or_else(PoisonError::into_inner).remove(&home);
                return;
            }
            // It may not have finished connecting, or have too much to do.
            tracing::debug!(%error, "another home did not hear of a change yet");
            {
                let mut telling = self.0.telling.lock().unwrap_or_else(PoisonError::into_inner);
                telling.entry(home).or_default().extend(changes.topics);
            }
            tokio::time::sleep(pause).await;
            pause = (pause * 2).min(LONGEST_PAUSE);
        }
    }
}
