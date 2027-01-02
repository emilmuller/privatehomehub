//! What is read while one question is answered.
//!
//! Home, the calendar and the notices ask many parts of the hub, and several of those need the same: which calendars there
//! are, which pages, who is at home. Each of them asks the database for it, without knowing about the others. While a
//! [`Reading`] goes on, such as for as long as a request takes that changes nothing, all of them get the first answer. So it
//! is never older than the question, and everything in one answer fits together.
//!
//! Outside of one, everything is read from the database. Whoever changes something of it on the way says so with
//! [`Reading::forget`].
//!
//! When something changes, several parts of an app look again at the same moment, and so do the other devices of that
//! person. Their requests share one, see [`Readings`].

use std::{
    any::Any,
    borrow::Cow,
    collections::HashMap,
    pin::pin,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};

use hub_live::{Live, Moment};
use parking_lot::Mutex;
use tokio::sync::OnceCell;
use uuid::Uuid;

use crate::{Home, Place, Preview};

/// Whoever waits for so long for somebody else to read it reads it themselves. They may be waiting for each other.
const PATIENCE: Duration = Duration::from_millis(if cfg!(test) { 50 } else { 10_000 });

/// Requests for the same person share what they read for so long, unless something changes. Much of it depends on the time.
const TOGETHER: Duration = Duration::from_secs(2);

tokio::task_local! {
    /// It can turn out on the way that it goes on together with others.
    static READ: Arc<Mutex<Reading>>;
}

/// Everything that was read already.
#[derive(Clone, Default)]
pub struct Reading(Arc<Mutex<HashMap<Key, Arc<dyn Any + Send + Sync>>>>);

/// What it is, whose it is, and the changes that are previewed.
#[derive(Clone, PartialEq, Eq, Hash)]
struct Key {
    what: Cow<'static, str>,
    whose: Vec<Uuid>,
    preview: Option<Uuid>,
}

impl Reading {
    /// Does work that only looks. What it asks for several times is read once, also if it is a part of other such work.
    pub async fn once<F: Future>(work: F) -> F::Output {
        let reading = READ.try_with(Clone::clone).unwrap_or_default();
        READ.scope(reading, work).await
    }

    fn now() -> Option<Self> {
        READ.try_with(|reading| reading.lock().clone()).ok()
    }

    /// Something has changed on the way, so that everything is read again from here on.
    pub fn forget() {
        if let Some(reading) = Self::now() {
            reading.0.lock().clear();
        }
    }

    /// Something that several parts of the hub ask for. `what` stands for everything that the answer depends on, apart from
    /// whose it is. Nobody gets the mistake of somebody else, they try it themselves.
    pub async fn of<T, E>(
        what: impl Into<Cow<'static, str>>,
        whose: impl IntoIterator<Item = Uuid>,
        read: impl Future<Output = Result<T, E>>,
    ) -> Result<Arc<T>, E>
    where
        T: Send + Sync + 'static,
    {
        let Some(reading) = Self::now() else { return read.await.map(Arc::new) };
        let key = Key { what: what.into(), whose: whose.into_iter().collect(), preview: Preview::now() };
        let cell = reading.0.lock().entry(key).or_insert_with(|| Arc::new(OnceCell::<Arc<T>>::new())).clone();
        let Ok(cell) = cell.downcast::<OnceCell<Arc<T>>>() else {
            debug_assert!(false, "two different things have the same name");
            return read.await.map(Arc::new);
        };
        let mut read = Box::pin(read);
        let has_begun = AtomicBool::new(false);
        {
            let mut found = pin!(cell.get_or_try_init(async || {
                has_begun.store(true, Relaxed);
                read.as_mut().await.map(Arc::new)
            }));
            match tokio::time::timeout(PATIENCE, &mut found).await {
                Ok(found) => return found.cloned(),
                Err(_) if has_begun.load(Relaxed) => return found.await.cloned(),
                Err(_) => {}
            }
        }
        read.await.map(Arc::new)
    }
}

/// What the requests of each account share.
#[derive(Default)]
pub struct Readings(Mutex<HashMap<(Uuid, Uuid), Begun>>);

struct Begun {
    reading: Reading,
    at: Instant,
    moment: Moment,
}

impl Readings {
    /// It turned out that what runs right now looks for this account and this person. From here on it shares what others
    /// have read for them a moment ago, if nothing has changed since then.
    pub fn join(&self, live: &Live, user: Uuid, person: Uuid) {
        let moment = live.moment(user, Some(person), &[]);
        let _ = READ.try_with(|reading| {
            let mut all = self.0.lock();
            all.retain(|_, begun| begun.at.elapsed() < TOGETHER);
            let new = || Begun { reading: Reading::default(), at: Instant::now(), moment };
            let begun = all.entry((user, person)).or_insert_with(new);
            if begun.moment != moment {
                *begun = new();
            }
            *reading.lock() = begun.reading.clone();
        });
    }

    /// Somebody has changed something. They look at it before the database has said so.
    pub fn end(&self) {
        self.0.lock().clear();
    }
}

impl Home {
    /// Something in this database that several parts of the hub ask for, see [`Reading`].
    pub async fn once<T, E>(
        &self,
        what: impl Into<Cow<'static, str>>,
        read: impl Future<Output = Result<T, E>>,
    ) -> Result<Arc<T>, E>
    where
        T: Send + Sync + 'static,
    {
        let place = match self.place {
            Place::Owner => 0,
            Place::Seen { .. } => 1,
            Place::Room(_) => 2,
        };
        Reading::of(what, [self.audience(), Uuid::from_u128(place)], read).await
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicUsize;

    use futures::future::join_all;
    use hub_live::To;

    use super::*;

    #[tokio::test]
    async fn the_same_is_read_once_while_one_question_is_answered() {
        let count = AtomicUsize::new(0);
        let read = async || {
            tokio::task::yield_now().await;
            Ok::<_, ()>(count.fetch_add(1, Relaxed))
        };
        let [anna, bob] = [Uuid::now_v7(), Uuid::now_v7()];
        let ask = async |whose| *Reading::of("calendars", [whose], read()).await.unwrap();
        assert_eq!((ask(anna).await, ask(anna).await), (0, 1), "nobody keeps anything outside of a question");
        let found = Reading::once(join_all([anna, anna, bob, anna].map(ask))).await;
        assert_eq!(found, [2, 2, 3, 2]);
        assert_eq!(Reading::once(ask(anna)).await, 4, "the next question is a new one");
        Reading::once(async {
            assert_eq!((ask(bob).await, Reading::once(ask(bob)).await), (5, 5), "a part of it is no new one");
            Reading::forget();
            assert_eq!(ask(bob).await, 6, "it has changed");
        })
        .await;
    }

    #[tokio::test]
    async fn requests_for_the_same_person_share_what_they_read() {
        let (readings, live, count) = (Readings::default(), Live::default(), AtomicUsize::new(0));
        let [anna, bob] = [Uuid::now_v7(), Uuid::now_v7()];
        let ask = async |who| {
            Reading::once(async {
                readings.join(&live, who, who);
                let read = async { Ok::<_, ()>(count.fetch_add(1, Relaxed)) };
                *Reading::of("pages", [], read).await.unwrap()
            })
            .await
        };
        assert_eq!((ask(anna).await, ask(anna).await), (0, 0));
        assert_eq!((ask(bob).await, ask(anna).await), (1, 0), "nobody gets what was read for somebody else");
        live.tell(To::User(bob), "screens");
        assert_eq!((ask(bob).await, ask(anna).await), (2, 0), "only bob can see what has changed");
        readings.end();
        assert_eq!((ask(bob).await, ask(anna).await), (3, 4));
    }

    #[tokio::test]
    async fn nobody_gets_the_mistake_of_somebody_else() {
        let count = AtomicUsize::new(0);
        let read = async || match count.fetch_add(1, Relaxed) {
            0 => Err("the database was away"),
            number => Ok(number),
        };
        Reading::once(async {
            assert!(Reading::of("pages", [], read()).await.is_err());
            assert_eq!(*Reading::of("pages", [], read()).await.unwrap(), 1);
            assert_eq!(*Reading::of("pages", [], read()).await.unwrap(), 1);
        })
        .await;
    }

    #[tokio::test]
    async fn nobody_waits_for_somebody_who_waits_for_them() {
        let stuck = std::future::pending::<Result<u8, ()>>();
        Reading::once(async {
            let mut first = Box::pin(Reading::of("people", [], stuck));
            assert!(futures::poll!(&mut first).is_pending());
            // Nothing moves the first one on while this one waits for it.
            assert_eq!(*Reading::of("people", [], async { Ok::<u8, ()>(7) }).await.unwrap(), 7);
        })
        .await;
    }

    #[tokio::test]
    async fn what_takes_long_is_still_read_only_once() {
        let count = AtomicUsize::new(0);
        let slow = async || {
            tokio::time::sleep(PATIENCE * 3).await;
            Ok::<_, ()>(count.fetch_add(1, Relaxed))
        };
        assert_eq!(*Reading::once(Reading::of("photos", [], slow())).await.unwrap(), 0);
        assert_eq!(count.into_inner(), 1);
    }
}
