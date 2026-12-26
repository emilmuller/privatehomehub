use std::{
    future::{Future, ready},
    mem::replace,
    pin::pin,
    sync::Arc,
};

use futures::{FutureExt, Stream, StreamExt, stream};
use hub_protocol::Changed;
use jiff::Timestamp;
use tokio::{
    sync::{
        broadcast::{self, error::RecvError},
        watch,
    },
    task::AbortHandle,
};

use crate::{Chats, Error, Session};

/// So many changes wait for a part of the app that is busy. After that it hears that everything may have changed.
const WAITING: usize = 256;

/// What changes on the hub, for every part of an app that wants to stay up to date. All of them share one connection,
/// which ends with the last of them. Cheap to clone.
///
/// ```ignore
/// let news = session.with_copies(folder).news();
/// let mut people = std::pin::pin!(news.follow(&["entities", "people"], |session| async move { session.people().await }));
/// while let Some(answer) = people.next().await { … }
/// ```
#[derive(Clone)]
pub struct News(Arc<Listening>);

struct Listening {
    session: Session,
    changes: broadcast::Sender<Changed>,
    contact: watch::Sender<Contact>,
    listens: AbortHandle,
}

impl Drop for Listening {
    fn drop(&mut self) {
        self.listens.abort();
    }
}

/// How it stands between this device and its hub.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Contact {
    /// What people see is as it is on the hub.
    There,
    /// The hub can be switched off, or this device is somewhere without a way to it. The app keeps looking for it, and
    /// everything is fetched again when it is back.
    Away {
        /// From when the newest is that this device can show, if it has anything.
        last_heard: Option<Timestamp>,
    },
    /// The hub no longer knows this device. Only signing in helps.
    SignedOut,
}

impl Session {
    /// Begins to listen, for as long as somebody has the [`News`].
    pub fn news(&self) -> News {
        let away = self.is_silent().then(|| Contact::Away { last_heard: self.copied_at() });
        let (changes, contact) = (broadcast::Sender::new(WAITING), watch::Sender::new(away.unwrap_or(Contact::There)));
        let listens = tokio::spawn(listen(self.changes_and_silences(), changes.clone(), contact.clone()));
        News(Arc::new(Listening { session: self.clone(), changes, contact, listens: listens.abort_handle() }))
    }
}

async fn listen(
    events: impl Stream<Item = Result<Changed, Error>>,
    changes: broadcast::Sender<Changed>,
    contact: watch::Sender<Contact>,
) {
    let mut events = pin!(events);
    while let Some(event) = events.next().await {
        contact.send_if_modified(|contact| {
            let now = match (&event, *contact) {
                (_, Contact::SignedOut) => Contact::SignedOut,
                (Ok(_), _) => Contact::There,
                (Err(_), away @ Contact::Away { .. }) => away,
                (Err(_), Contact::There) => Contact::Away { last_heard: Some(Timestamp::now()) },
            };
            replace(contact, now) != now
        });
        if let Ok(changed) = event {
            // Nobody has to listen.
            let _ = changes.send(changed);
        }
    }
    // The hub only ends this when it no longer knows this device.
    contact.send_replace(Contact::SignedOut);
}

impl News {
    pub fn session(&self) -> &Session {
        &self.0.session
    }

    /// Every change from now on. Whoever wants to know how things are fetches them after calling this.
    pub fn changes(&self) -> impl Stream<Item = Changed> + Send + use<> {
        stream::unfold(self.0.changes.subscribe(), |mut changes| async move {
            let changed = match changes.recv().await {
                Ok(changed) => changed,
                Err(RecvError::Lagged(_)) => Changed::EVERYTHING,
                Err(RecvError::Closed) => return None,
            };
            Some((changed, changes))
        })
    }

    pub fn contact(&self) -> Contact {
        *self.0.contact.borrow()
    }

    /// How it stands now, and every time that is different.
    pub fn contacts(&self) -> impl Stream<Item = Contact> + Send + use<> {
        let mut contact = self.0.contact.subscribe();
        contact.mark_changed();
        stream::unfold(contact, |mut contact| async move {
            contact.changed().await.ok()?;
            let now = *contact.borrow_and_update();
            Some((now, contact))
        })
    }

    /// Has everything fetched again that somebody follows, as when the hub was away and is back.
    pub fn fetch_again(&self) {
        let _ = self.0.changes.send(Changed::EVERYTHING);
    }

    /// Fetches something, now and every time one of `topics` changes on the hub. For what the calendar and the assistant
    /// keep, topics are the names of their tables.
    ///
    /// After a failure, whoever shows it goes on with the answer before, if there is one. [`Loaded`] does that.
    pub fn follow<T, F: Future<Output = Result<T, Error>>, C: FnMut(Session) -> F>(
        &self,
        topics: &'static [&'static str],
        mut call: C,
    ) -> impl Stream<Item = Result<T, Error>> + use<T, F, C> {
        let asks = self.changes().filter(move |changed| ready(changed.concerns(topics))).map(drop);
        let (session, contact) = (self.0.session.clone(), self.0.contact.clone());
        turns(stream::once(ready(())).chain(asks), move || call(session.clone())).inspect(move |answer| {
            if answer.as_ref().is_err_and(Error::is_signed_out) {
                contact.send_replace(Contact::SignedOut);
            }
        })
    }

    /// Keeps chats up to date until this device is signed out. See [`Session::chats`].
    pub async fn keep_up(&self, chats: &Chats) {
        let changes = stream::once(ready(Changed::EVERYTHING)).chain(self.changes());
        tokio::join!(chats.run(), changes.for_each(|changed| ready(chats.hear(&changed))));
    }
}

/// Does the same thing every time somebody asks for it, but never twice at the same time. Whoever asks while it is being
/// done shares one more turn after it.
pub fn turns<W: Future>(asks: impl Stream<Item = ()>, work: impl FnMut() -> W) -> impl Stream<Item = W::Output> {
    stream::unfold((Box::pin(asks.fuse()), work), |(mut asks, mut work)| async move {
        asks.next().await?;
        while let Some(Some(())) = asks.next().now_or_never() {}
        let done = work().await;
        Some((done, (asks, work)))
    })
}

/// Something that comes from the hub, for a view of it.
#[derive(Debug, Default)]
pub enum Loaded<T> {
    #[default]
    Loading,
    Ready(T),
    Failed(Error),
}

impl<T> Loaded<T> {
    /// What was there stays after a failure, because something old is better than nothing.
    pub fn take(&mut self, answer: Result<T, Error>) {
        match answer {
            Ok(value) => *self = Self::Ready(value),
            Err(_) if matches!(self, Self::Ready(_)) => {}
            Err(error) => *self = Self::Failed(error),
        }
    }

    pub fn ready(&self) -> Option<&T> {
        match self {
            Self::Ready(value) => Some(value),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

    use tokio::sync::{Semaphore, mpsc};

    use super::*;

    #[tokio::test]
    async fn whoever_asks_meanwhile_shares_one_more_turn() {
        let (ask, mut asks) = mpsc::unbounded_channel();
        let asks = stream::poll_fn(move |cx| asks.poll_recv(cx));
        let (begun, may_end) = (AtomicU32::new(0), Semaphore::new(0));
        let work = || async {
            let turn = begun.fetch_add(1, Relaxed) + 1;
            may_end.acquire().await.unwrap().forget();
            turn
        };
        let mut turns = pin!(turns(asks, work));
        assert!(turns.next().now_or_never().is_none(), "nobody has asked yet");
        ask.send(()).unwrap();
        assert!(turns.next().now_or_never().is_none());
        assert_eq!(begun.load(Relaxed), 1);
        for _ in 0..3 {
            ask.send(()).unwrap();
        }
        drop(ask);
        may_end.add_permits(5);
        assert_eq!(turns.collect::<Vec<_>>().await, [1, 2]);
    }

    #[tokio::test]
    async fn the_app_knows_how_it_stands_with_the_hub() {
        let (changes, contact) = (broadcast::Sender::new(1), watch::Sender::new(Contact::Away { last_heard: None }));
        let (say, mut events) = mpsc::unbounded_channel();
        let events = stream::poll_fn(move |cx| events.poll_recv(cx));
        let mut hears = changes.subscribe();
        let mut stands = contact.subscribe();
        tokio::spawn(listen(events, changes, contact));

        say.send(Ok(Changed::EVERYTHING)).unwrap();
        assert_eq!(hears.recv().await.unwrap(), Changed::EVERYTHING);
        assert_eq!(*stands.borrow_and_update(), Contact::There);

        // The time stays the one from when it was lost, however often the app tries.
        say.send(Err(Error::Unreachable)).unwrap();
        stands.changed().await.unwrap();
        let away = *stands.borrow_and_update();
        assert!(matches!(away, Contact::Away { last_heard: Some(_) }), "{away:?}");
        say.send(Err(Error::Unreachable)).unwrap();
        say.send(Ok(Changed::EVERYTHING)).unwrap();
        stands.changed().await.unwrap();
        assert_eq!(*stands.borrow_and_update(), Contact::There);

        drop(say);
        stands.changed().await.unwrap();
        assert_eq!(*stands.borrow_and_update(), Contact::SignedOut);
    }

    #[test]
    fn something_old_is_better_than_nothing() {
        let mut people = Loaded::default();
        people.take(Err(Error::Unreachable));
        assert!(matches!(people, Loaded::Failed(Error::Unreachable)));
        people.take(Ok(3));
        people.take(Err(Error::Unreachable));
        assert_eq!(people.ready(), Some(&3));
    }
}
