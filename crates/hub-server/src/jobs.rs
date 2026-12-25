//! What the hub does in the background, for as long as it runs. A part that crashes begins again. Otherwise there would be
//! no new mail, or no backup, until somebody restarts the hub, and only the log would say why. If beginning again does not
//! help, whoever runs the hub sees a notice.

use std::{
    collections::BTreeMap,
    panic::AssertUnwindSafe,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use futures::{FutureExt, future::join_all};
use hub_live::{Live, To};
use hub_notice::{Answer, Asked, Lookout};
use hub_protocol::notices::{NOTICES, Notice, Weight};
use hub_vault::Vault;
use tokio::{
    task::JoinHandle,
    time::{Instant, sleep, timeout},
};

/// Before it begins again: after the first crash, after the second one, and so on.
const PAUSES: [Duration; 5] = [
    Duration::from_secs(1),
    Duration::from_secs(5),
    Duration::from_secs(30),
    Duration::from_secs(2 * 60),
    Duration::from_secs(10 * 60),
];
/// Whoever ran this long is well again.
const WELL: Duration = Duration::from_secs(10 * 60);
/// After this many crashes in a row, somebody should know.
const TOO_MANY: usize = 3;
/// Nobody waits longer for something that is in the middle of a calculation.
const PATIENCE: Duration = Duration::from_secs(5);

/// Jobs that end together.
pub struct Jobs {
    running: Vec<JoinHandle<()>>,
    crashes: Crashes,
}

impl Jobs {
    pub fn new(crashes: &Crashes) -> Self {
        Self { running: Vec::new(), crashes: crashes.clone() }
    }

    /// Has `part` work, and again after a crash. The name is what the app calls that part of the hub.
    pub fn keep<P, W>(&mut self, name: &'static str, part: P, work: impl Fn(P) -> W + Send + Sync + 'static)
    where
        P: Clone + Send + Sync + 'static,
        W: Future<Output = ()> + Send,
    {
        let crashes = self.crashes.clone();
        self.running.push(tokio::spawn(async move {
            let mut in_a_row = 0;
            loop {
                let began = Instant::now();
                if AssertUnwindSafe(async { work(part.clone()).await }).catch_unwind().await.is_ok() {
                    return;
                }
                in_a_row = if began.elapsed() < WELL { in_a_row + 1 } else { 1 };
                let pause = PAUSES[in_a_row.min(PAUSES.len()) - 1];
                tracing::error!("{name} crashed, {in_a_row} in a row. It begins again in {} s", pause.as_secs());
                if in_a_row >= TOO_MANY {
                    crashes.add(name, Instant::now() + pause + WELL);
                }
                sleep(pause).await;
            }
        }));
    }

    /// Returns when none of them does anything any more.
    pub async fn stop(self) {
        self.running.iter().for_each(JoinHandle::abort);
        if timeout(PATIENCE, join_all(self.running)).await.is_err() {
            tracing::warn!("Some work in the background is still going on");
        }
    }
}

/// Which parts of the hub crash again and again. Cheap to clone.
#[derive(Clone)]
pub struct Crashes {
    live: Live,
    /// Until when each of them counts as one that does.
    unwell: Arc<Mutex<BTreeMap<&'static str, Instant>>>,
}

impl Crashes {
    pub fn new(live: Live) -> Self {
        Self { live, unwell: Arc::default() }
    }

    fn add(&self, name: &'static str, until: Instant) {
        self.unwell.lock().unwrap_or_else(PoisonError::into_inner).insert(name, until);
        self.live.tell(To::Everyone, NOTICES);
    }

    fn unwell(&self) -> Vec<&'static str> {
        let mut unwell = self.unwell.lock().unwrap_or_else(PoisonError::into_inner);
        unwell.retain(|_, until| *until > Instant::now());
        unwell.keys().copied().collect()
    }
}

/// Tells whoever runs the hub about them.
pub struct CrashNotices {
    pub crashes: Crashes,
    pub vault: Vault,
}

fn notice(name: &str, asked: &Asked) -> Notice {
    Notice {
        id: format!("{name}@{}", asked.today()),
        kind: "crash".into(),
        icon: "⚠️".into(),
        title: format!("{name} keeps stopping"),
        text: "This part of the hub has crashed several times. The hub restarts it automatically. If this doesn't go \
               away, install the latest update or restart the hub."
            .into(),
        weight: Weight::Matters,
        at: None,
        people: vec![],
        private: false,
        about: None,
        opens: None,
        presses: vec![],
    }
}

impl Lookout for CrashNotices {
    fn id(&self) -> &'static str {
        "jobs"
    }

    fn look<'a>(&'a self, asked: &'a Asked) -> Answer<'a, Vec<Notice>> {
        Box::pin(async {
            let unwell = self.crashes.unwell();
            // Almost always.
            if unwell.is_empty() {
                return Ok(vec![]);
            }
            let in_charge = self.vault.in_charge().await.map_err(|error| error.to_string())?;
            // The others can do nothing about it.
            if in_charge.iter().all(|(user, _)| *user != asked.user) {
                return Ok(vec![]);
            }
            Ok(unwell.into_iter().map(|name| notice(name, asked)).collect())
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};

    use super::*;

    #[tokio::test]
    async fn what_crashes_begins_again() {
        let crashes = Crashes::new(Live::default());
        let mut jobs = Jobs::new(&crashes);
        let tries = Arc::new(AtomicUsize::new(0));
        jobs.keep("Mail", tries.clone(), |tries| async move {
            assert!(tries.fetch_add(1, SeqCst) > 0, "it does not work yet");
            std::future::pending().await
        });
        sleep(PAUSES[0] + Duration::from_millis(500)).await;
        // Once is no reason to bother anybody.
        assert_eq!((tries.load(SeqCst), crashes.unwell()), (2, vec![]));
        jobs.stop().await;
        assert_eq!(Arc::strong_count(&tries), 1);
    }

    #[test]
    fn it_is_well_again_after_a_while() {
        let crashes = Crashes::new(Live::default());
        crashes.add("Mail", Instant::now());
        crashes.add("Search", Instant::now() + WELL);
        assert_eq!(crashes.unwell(), ["Search"]);
    }
}
