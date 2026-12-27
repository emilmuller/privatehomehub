//! Decides when calendars at other services are looked at.

use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};

use hub_live::Changed;
use hub_protocol::{
    Audience,
    accounts::ACCOUNTS,
    homes::{CALENDARS, HOMES},
};
use parking_lot::Mutex;
use tokio::{
    sync::{Notify, OwnedMutexGuard},
    task::JoinSet,
};
use uuid::Uuid;

use super::{PART, Uses, caldav::Trouble, sync::Failed};
use crate::{CalendarError, Calendars, Result, store::Store};

/// How often to look while nobody else does.
const ROUND: Duration = Duration::from_secs(2 * 60);

/// The same for a side that says when something is new, in case that got lost.
const ROUND_IF_TOLD: Duration = Duration::from_secs(60 * 60);

/// While somebody has the calendar open, it is looked at again after this long.
const FRESH: Duration = Duration::from_secs(30);

/// After something went wrong, the time doubles from the first to the second.
const FIRST_WAIT: Duration = Duration::from_secs(30);
const LONGEST_WAIT: Duration = Duration::from_secs(60 * 60);

/// After something new was heard of while it went wrong.
const ONCE_MORE: Duration = Duration::from_secs(1);

/// Trying a wrong password again and again locks people out of their accounts.
const LOCKED_OUT: Duration = Duration::from_secs(12 * 60 * 60);

/// What can make a connected calendar differ from the other side, or connects another one.
const CONCERNS: [&str; 4] = ["events", CALENDARS, ACCOUNTS, HOMES];

/// How the last look at a calendar went.
#[derive(Default)]
struct Pace {
    is_busy: bool,
    looked: Option<Instant>,
    /// Something new was heard of while it was busy, which it may have missed.
    is_behind: bool,
    /// What its events were like then.
    state: Option<(i64, i64)>,
    failures: u32,
    wait_until: Option<Instant>,
    /// What the other side said, as long as it goes wrong.
    trouble: Option<Trouble>,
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

impl Worker {
    pub fn wake(&self) {
        self.0.something.notify_one();
    }

    /// Somebody looks at their calendars, so they should be up to date.
    pub fn somebody_looks(&self) {
        *self.0.seen.lock() = Some(Instant::now());
        self.wake();
    }

    /// Tries these again right away, whatever went wrong with them.
    pub fn start_over(&self, calendars: impl IntoIterator<Item = Uuid>) {
        for calendar in calendars {
            if let Some(pace) = self.0.paces.lock().get_mut(&calendar) {
                (pace.failures, pace.wait_until, pace.looked) = (0, None, None);
                pace.is_behind = pace.is_busy;
            }
        }
        self.wake();
    }

    /// Only one at a time does something with a calendar.
    pub async fn turn(&self, calendar: Uuid) -> OwnedMutexGuard<()> {
        let turn = self.0.turns.lock().entry(calendar).or_default().clone();
        turn.lock_owned().await
    }

    /// Whether it is time to look at a calendar, or only to tell the other side what is new here. `is_told` if the other
    /// side says when something is new there.
    fn is_due(&self, calendar: Uuid, state: (i64, i64), is_told: bool) -> Option<bool> {
        let was_seen = self.0.seen.lock().is_some_and(|seen| seen.elapsed() < FRESH);
        let round = match (is_told, was_seen) {
            (true, _) => ROUND_IF_TOLD,
            (false, true) => FRESH,
            (false, false) => ROUND,
        };
        let mut paces = self.0.paces.lock();
        let pace = paces.entry(calendar).or_default();
        if pace.is_busy || pace.wait_until.is_some_and(|until| Instant::now() < until) {
            return None;
        }
        let since = pace.looked.map(|looked| looked.elapsed());
        let look = since.is_none_or(|since| since >= round);
        let is_due = look || pace.state != Some(state);
        pace.is_busy = is_due;
        is_due.then_some(look)
    }

    /// How the last look at a calendar went, and when it was. `None` if there was none yet.
    pub fn last_look(&self, calendar: Uuid) -> Option<std::result::Result<Instant, Trouble>> {
        let paces = self.0.paces.lock();
        let pace = paces.get(&calendar)?;
        pace.trouble.clone().map(Err).or(pace.looked.map(Ok))
    }

    /// Returns whether it goes wrong in another way than before, or not any more.
    fn done(
        &self,
        calendar: Uuid,
        look: bool,
        state: Option<(i64, i64)>,
        went: &std::result::Result<(), Failed>,
    ) -> bool {
        let mut is_news = false;
        if let Some(pace) = self.0.paces.lock().get_mut(&calendar) {
            let trouble = match went {
                Err(Failed::There(trouble)) => Some(trouble.clone()),
                // Without a look, nobody knows whether the other side is there.
                Ok(()) if !look => pace.trouble.clone(),
                _ => None,
            };
            is_news = pace.trouble != trouble || look && pace.looked.is_none();
            pace.trouble = trouble;
            pace.is_busy = false;
            let is_behind = std::mem::take(&mut pace.is_behind);
            match went {
                Ok(()) => {
                    (pace.failures, pace.wait_until, pace.state) = (0, None, state);
                    if look {
                        pace.looked = Some(Instant::now()).filter(|_| !is_behind);
                    }
                }
                Err(why) => {
                    let wait = match why {
                        _ if is_behind => ONCE_MORE,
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
        is_news
    }
}

impl Calendars {
    /// Looks at all connected calendars right away.
    pub fn look_at_connected(&self) {
        let all: Vec<Uuid> = self.worker.0.paces.lock().keys().copied().collect();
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
            let changed = async {
                loop {
                    match news.next().await {
                        Some(Changed::Topics(topics)) if !topics.iter().any(|topic| CONCERNS.contains(&&**topic)) => {}
                        changed => return changed,
                    }
                }
            };
            tokio::select! {
                () = self.worker.0.something.notified() => {}
                changed = changed => if changed.is_none() { return },
                () = tokio::time::sleep(FIRST_WAIT) => {}
            }
        }
    }

    async fn begin_what_is_due(&self, working: &mut JoinSet<()>) -> Result<()> {
        for account in self.accounts.all()? {
            for (calendar, used) in account.used_for::<Uses>(PART) {
                let store = self.store_of(account.user, used.audience).await?;
                let Some(look) = self.worker.is_due(calendar, store.state_of(calendar).await?, false) else {
                    continue;
                };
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
                    if calendars.worker.done(calendar, look, state, &went) {
                        hub_accounts::tell(&calendars.live, account.user);
                    }
                });
            }
        }
        self.begin_at_homes(working).await
    }

    async fn begin_at_homes(&self, working: &mut JoinSet<()>) -> Result<()> {
        for got in
            self.homes.got(CALENDARS).await?.into_iter().filter(|got| !got.hidden && self.homes.is_here(got.home))
        {
            let store = Store::open(self.family.clone(), Audience::Home).await?;
            let state = store.state_of(got.id).await?;
            let Some(look) = self.worker.is_due(got.id, state, true) else { continue };
            let calendars = self.clone();
            working.spawn(async move {
                let _turn = calendars.worker.turn(got.id).await;
                let state = store.state_of(got.id).await.ok();
                let went = calendars.bring_home(&got, store, look).await;
                if let Err(why) = &went {
                    tracing::info!("A calendar of another home is not up to date: {why}");
                }
                calendars.worker.done(got.id, look, state, &went);
            });
        }
        Ok(())
    }
}
