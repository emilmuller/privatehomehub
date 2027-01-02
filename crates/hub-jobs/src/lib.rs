//! What the hub does in the background, for as long as it runs. A part that crashes begins again. Otherwise there would be
//! no new mail, or no backup, until somebody restarts the hub, and only the log would say why. If beginning again does not
//! help, whoever runs the hub sees a notice.

use std::{
    collections::BTreeMap,
    future::poll_fn,
    panic::AssertUnwindSafe,
    pin::pin,
    sync::Arc,
    time::Duration,
};

use futures::{FutureExt, future::join_all};
use hub_live::{Live, To};
use hub_protocol::notices::NOTICES;
use parking_lot::Mutex;
use tokio::{
    task::JoinHandle,
    time::{Instant, sleep, timeout},
};
use tracing::Instrument;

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
/// Whoever calculates for more than `MUCH` of such a time is in the log.
const A_WHILE: Duration = Duration::from_secs(60);
const MUCH: Duration = Duration::from_secs(15);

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
        // So that the log says which of them it is about.
        let job = tracing::info_span!("job", name);
        let working = async move {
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
        };
        self.running.push(tokio::spawn(noting_work(working).instrument(job)));
    }

    /// Returns when none of them does anything any more.
    pub async fn stop(self) {
        self.running.iter().for_each(JoinHandle::abort);
        if timeout(PATIENCE, join_all(self.running)).await.is_err() {
            tracing::warn!("Some work in the background is still going on");
        }
    }
}

/// Does this work, and notes when it takes much of the processor. So whoever wonders why the hub was busy at night finds
/// out in the log which part it was.
async fn noting_work<T>(work: impl Future<Output = T>) -> T {
    let mut work = pin!(work);
    let (mut since, mut until, mut busy) = (Instant::now(), Instant::now(), Duration::ZERO);
    poll_fn(|cx| {
        let begins = Instant::now();
        if begins - since >= A_WHILE {
            if busy >= MUCH {
                let (busy, all) = (busy.as_secs(), (until - since).as_secs());
                tracing::info!("Took much of the processor: {busy} s of work within {all} s");
            }
            (since, busy) = (begins, Duration::ZERO);
        }
        let done = work.as_mut().poll(cx);
        until = Instant::now();
        busy += until - begins;
        done
    })
    .await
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
        self.unwell.lock().insert(name, until);
        self.live.tell(To::Everyone, NOTICES);
    }

    pub fn unwell(&self) -> Vec<&'static str> {
        let mut unwell = self.unwell.lock();
        unwell.retain(|_, until| *until > Instant::now());
        unwell.keys().copied().collect()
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
