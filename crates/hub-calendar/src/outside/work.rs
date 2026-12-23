//! Decides when calendars at other services are looked at.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use tokio::{
    sync::{Notify, OwnedMutexGuard},
    task::JoinSet,
};
use uuid::Uuid;

use super::{PART, Uses, caldav::Trouble, sync::Failed};
use crate::{CalendarError, Calendars, Result};

/// How often to look while nobody else does.
const ROUND: Duration = Duration::from_secs(2 * 60);

/// While somebody has the calendar open, it is looked at again after this long.
const FRESH: Duration = Duration::from_secs(30);

/// After something went wrong, the time doubles from the first to the second.
const FIRST_WAIT: Duration = Duration::from_secs(30);
const LONGEST_WAIT: Duration = Duration::from_secs(60 * 60);

/// Trying a wrong password again and again locks people out of their accounts.
const LOCKED_OUT: Duration = Duration::from_secs(12 * 60 * 60);

/// How the last look at a calendar went.
#[derive(Default)]
struct Pace {
    is_busy: bool,
    looked: Option<Instant>,
    /// What its events were like then.
    state: Option<(i64, i64)>,
    failures: u32,
    wait_until: Option<Instant>,
}

/// Cheap to clone.
#[derive(Clone, Default)]
pub(crate) struct Worker(Arc<Inner>);

#[derive(Default)]
struct Inner {
    paces: Mutex<HashMap<Uuid, Pace>>,
    turns: Mutex<HashMap<Uuid, Arc<tokio::sync::Mutex<()>>>>,
    /// Somebody looked at their calendars.
    seen: Mutex<Option<Instant>>,
    something: Notify,
}

fn lock<T>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    what.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Worker {
    pub fn wake(&self) {
        self.0.something.notify_one();
    }

    /// Somebody looks at their calendars, so they should be up to date.
    pub fn somebody_looks(&self) {
        *lock(&self.0.seen) = Some(Instant::now());
        self.wake();
    }

    /// Tries these again right away, whatever went wrong with them.
    pub fn start_over(&self, calendars: impl IntoIterator<Item = Uuid>) {
        for calendar in calendars {
            if let Some(pace) = lock(&self.0.paces).get_mut(&calendar) {
                (pace.failures, pace.wait_until, pace.looked) = (0, None, None);
            }
        }
        self.wake();
    }

    /// Only one at a time does something with a calendar.
    pub async fn turn(&self, calendar: Uuid) -> OwnedMutexGuard<()> {
        let turn = lock(&self.0.turns).entry(calendar).or_default().clone();
        turn.lock_owned().await
    }

    /// Whether it is time to look at a calendar, or only to tell the other side what is new here.
    fn is_due(&self, calendar: Uuid, state: (i64, i64)) -> Option<bool> {
        let was_seen = lock(&self.0.seen).is_some_and(|seen| seen.elapsed() < FRESH);
        let mut paces = lock(&self.0.paces);
        let pace = paces.entry(calendar).or_default();
        if pace.is_busy || pace.wait_until.is_some_and(|until| Instant::now() < until) {
            return None;
        }
        let since = pace.looked.map(|looked| looked.elapsed());
        let look = since.is_none_or(|since| since >= if was_seen { FRESH } else { ROUND });
        let is_due = look || pace.state != Some(state);
        pace.is_busy = is_due;
        is_due.then_some(look)
    }

    fn done(&self, calendar: Uuid, look: bool, state: Option<(i64, i64)>, went: &std::result::Result<(), Failed>) {
        if let Some(pace) = lock(&self.0.paces).get_mut(&calendar) {
            pace.is_busy = false;
            match went {
                Ok(()) => {
                    (pace.failures, pace.wait_until, pace.state) = (0, None, state);
                    if look {
                        pace.looked = Some(Instant::now());
                    }
                }
                Err(why) => {
                    let wait = match why {
                        Failed::There(Trouble::SignIn(_)) => LOCKED_OUT,
                        _ => (FIRST_WAIT * 2u32.pow(pace.failures.min(10))).min(LONGEST_WAIT),
                    };
                    pace.failures += 1;
                    pace.wait_until = Some(Instant::now() + wait);
                }
            }
        }
        // Something can have changed while it was busy.
        self.wake();
    }
}

impl Calendars {
    /// Looks at all connected calendars right away.
    pub fn look_at_connected(&self) {
        let all: Vec<Uuid> = lock(&self.worker.0.paces).keys().copied().collect();
        self.worker.start_over(all);
    }

    /// Keeps all connected calendars in line, for as long as the hub runs.
    pub async fn keep_in_line(self) {
        let mut news = self.live.listen_for_all();
        let mut working = JoinSet::new();
        loop {
            if let Err(error) = self.begin_what_is_due(&mut working).await {
                tracing::warn!("Connected calendars cannot be kept in line: {error}");
            }
            while working.try_join_next().is_some() {}
            tokio::select! {
                () = self.worker.0.something.notified() => {}
                changed = news.next() => match changed {
                    None => return,
                    Some(_) => {}
                },
                () = tokio::time::sleep(FIRST_WAIT) => {}
            }
        }
    }

    async fn begin_what_is_due(&self, working: &mut JoinSet<()>) -> Result<()> {
        for account in self.accounts.all()? {
            for (calendar, used) in account.used_for::<Uses>(PART) {
                let store = self.store_of(account.user, used.audience).await?;
                let Some(look) = self.worker.is_due(calendar, store.state_of(calendar).await?) else { continue };
                let (calendars, account) = (self.clone(), account.clone());
                working.spawn(async move {
                    let _turn = calendars.worker.turn(calendar).await;
                    // Whoever had the turn before can have let go of it or moved it.
                    let still = calendars.accounts.get(account.user, account.id).ok();
                    let still = still.and_then(|account| account.used_for::<Uses>(PART).remove(&calendar));
                    let is_same = still.is_some_and(|still| still.audience == used.audience);
                    // Taken first: what changes meanwhile has to be noticed.
                    let state = store.state_of(calendar).await.ok();
                    let went = match is_same {
                        true => calendars.bring_together(&account, store.clone(), calendar, &used.address, look).await,
                        false => Ok(()),
                    };
                    match &went {
                        Err(Failed::Here(CalendarError::Conflict)) | Ok(()) => {}
                        Err(why) => tracing::info!("A connected calendar is not up to date: {why}"),
                    }
                    calendars.worker.done(calendar, look, state, &went);
                });
            }
        }
        Ok(())
    }
}
