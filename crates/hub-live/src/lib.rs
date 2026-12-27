//! Tells every open app what has changed, the moment it does.
//!
//! An app hears only *that* something changed, never what it is now. It asks for that the usual way, so there is a
//! single place that decides who may see what.
//!
//! - Tables in the databases of the family and of each person speak for themselves, and so do the ones the AI makes. The
//!   topic is the name of the table, see `hub_home::Home::announce`.
//! - Everything else calls [`Live::tell`] after it has changed something.
//!
//! Parts of the hub that keep up with single rows of those databases, such as the search, use [`Live::listen_to_rows`].

use std::{
    collections::{BTreeSet, HashMap},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use parking_lot::RwLock;
use tokio::sync::broadcast::{
    self,
    error::{RecvError, TryRecvError},
};
use uuid::Uuid;

/// Who may know that something changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum To {
    Everyone,
    /// All devices of one account. It can also be a circle, which is some of the people at home: then it is whoever is in
    /// it right now, see [`Live::set_circle`].
    User(Uuid),
}

/// Who is meant by it.
#[derive(Debug, Clone)]
enum Whom {
    To(To),
    /// Those who may not be in the same circles any more.
    People(Arc<[Uuid]>),
}

/// Cheap to clone. Every part of the hub that changes something holds one.
#[derive(Clone)]
pub struct Live {
    topics: broadcast::Sender<(Whom, Topic)>,
    /// Which people are in each circle.
    circles: Arc<RwLock<HashMap<Uuid, BTreeSet<Uuid>>>>,
    rows: broadcast::Sender<Rows>,
    /// After [`Self::close`].
    is_closed: Arc<AtomicBool>,
}

/// Rows of the family's database or of a private one that are new, different or gone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rows {
    /// Whose database it is.
    pub of: To,
    /// All ids that the rows mention: their own, and those of what they belong to. `None` if it could be anything.
    pub ids: Option<Arc<[Uuid]>>,
}

#[derive(Debug, Clone)]
enum Topic {
    One(Arc<str>),
    Everything,
    /// The hub is about to stop.
    Goodbye,
}

/// What changed since the last time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Changed {
    Topics(BTreeSet<Arc<str>>),
    /// So much, or nobody knows. After going back to a restore point, for example.
    Everything,
}

impl Changed {
    /// Whether it can be about this topic.
    pub fn has(&self, topic: &str) -> bool {
        match self {
            Self::Topics(topics) => topics.contains(topic),
            Self::Everything => true,
        }
    }
}

/// One change rarely comes alone. This is how long to wait for the others.
const TOGETHER: Duration = Duration::from_millis(25);

/// An app that is further behind than this is told that everything changed.
const MOST_WAITING: usize = 1024;

impl Default for Live {
    fn default() -> Self {
        Self {
            topics: broadcast::channel(MOST_WAITING).0,
            circles: Arc::default(),
            rows: broadcast::channel(MOST_WAITING).0,
            is_closed: Arc::default(),
        }
    }
}

impl Live {
    /// Says that something changed. Costs nothing when nobody is listening.
    pub fn tell(&self, to: To, topic: &str) {
        tracing::debug!(?to, topic, "changed");
        let _ = self.topics.send((Whom::To(to), Topic::One(topic.into())));
    }

    pub fn tell_everything(&self, to: To) {
        tracing::debug!(?to, "everything changed");
        let _ = self.topics.send((Whom::To(to), Topic::Everything));
    }

    /// Says who is in a circle from now on. Nobody means that it is gone. Whoever comes in or goes out looks at everything
    /// again, and nobody else hears of it.
    pub fn set_circle(&self, id: Uuid, people: impl IntoIterator<Item = Uuid>) {
        let people: BTreeSet<Uuid> = people.into_iter().collect();
        let concerned: Arc<[Uuid]> = {
            let mut circles = self.circles.write();
            let before = circles.remove(&id).unwrap_or_default();
            let concerned = before.union(&people).copied().collect();
            if !people.is_empty() {
                circles.insert(id, people);
            }
            concerned
        };
        let _ = self.topics.send((Whom::People(concerned), Topic::Everything));
    }

    pub fn tell_rows(&self, rows: Rows) {
        let _ = self.rows.send(rows);
    }

    /// Every row that changes from now on. For parts of the hub that work for everybody.
    pub fn listen_to_rows(&self) -> RowNews {
        RowNews(self.rows.subscribe())
    }

    /// Ends all [`Listening`], also those that begin later: an app that loses its connection comes back at once.
    pub fn close(&self) {
        self.is_closed.store(true, Ordering::Release);
        let _ = self.topics.send((Whom::To(To::Everyone), Topic::Goodbye));
    }

    /// Everything that changes from now on and that this account may know of. `person` is who it belongs to, if it is
    /// somebody, and decides which circles it hears of.
    pub fn listen(&self, user: Uuid, person: Option<Uuid>) -> Listening {
        self.listen_as(Some((user, person)))
    }

    /// Everything that changes from now on, for a part of the hub that works for everybody.
    pub fn listen_for_all(&self) -> Listening {
        self.listen_as(None)
    }

    fn listen_as(&self, whose: Option<(Uuid, Option<Uuid>)>) -> Listening {
        // In this order, so that no goodbye falls in between.
        let news = self.topics.subscribe();
        let is_over = self.is_closed.load(Ordering::Acquire);
        Listening { whose, circles: self.circles.clone(), news, heard: None, is_over }
    }
}

pub struct RowNews(broadcast::Receiver<Rows>);

impl RowNews {
    /// The next rows that changed. `Err` if there were too many to keep up with, so that anything can be different anywhere.
    pub async fn next(&mut self) -> Result<Rows, TooMany> {
        match self.0.recv().await {
            Ok(rows) => Ok(rows),
            Err(RecvError::Lagged(_)) => Err(TooMany),
            // The hub is about to stop.
            Err(RecvError::Closed) => std::future::pending().await,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TooMany;

pub struct Listening {
    /// An account and the person it belongs to. `None` hears everything.
    whose: Option<(Uuid, Option<Uuid>)>,
    circles: Arc<RwLock<HashMap<Uuid, BTreeSet<Uuid>>>>,
    news: broadcast::Receiver<(Whom, Topic)>,
    /// Not told yet.
    heard: Option<Changed>,
    /// It began after the goodbye.
    is_over: bool,
}

impl Listening {
    /// Waits for the next change and takes along whatever happens right after it. `None` when the hub stops.
    ///
    /// Nothing gets lost when the future is dropped before it is done.
    pub async fn next(&mut self) -> Option<Changed> {
        if self.is_over {
            return None;
        }
        while self.heard.is_none() {
            match self.news.recv().await {
                Ok((_, Topic::Goodbye)) | Err(RecvError::Closed) => return None,
                Ok((to, topic)) => self.hear(to, topic),
                Err(RecvError::Lagged(_)) => self.heard = Some(Changed::Everything),
            }
        }
        tokio::time::sleep(TOGETHER).await;
        loop {
            match self.news.try_recv() {
                Ok((_, Topic::Goodbye)) => return None,
                Ok((to, topic)) => self.hear(to, topic),
                Err(TryRecvError::Lagged(_)) => self.heard = Some(Changed::Everything),
                Err(TryRecvError::Empty | TryRecvError::Closed) => return self.heard.take(),
            }
        }
    }

    fn is_for_us(&self, whom: &Whom) -> bool {
        let Some((user, person)) = self.whose else { return true };
        match whom {
            Whom::To(To::Everyone) => true,
            Whom::To(To::User(id)) if *id == user => true,
            Whom::To(To::User(id)) => {
                let circles = self.circles.read();
                person.is_some_and(|person| circles.get(id).is_some_and(|people| people.contains(&person)))
            }
            Whom::People(people) => person.is_some_and(|person| people.contains(&person)),
        }
    }

    fn hear(&mut self, whom: Whom, topic: Topic) {
        if !self.is_for_us(&whom) {
            return;
        }
        match (topic, self.heard.get_or_insert_with(|| Changed::Topics(BTreeSet::new()))) {
            (Topic::One(topic), Changed::Topics(topics)) => {
                topics.insert(topic);
            }
            (Topic::Everything, heard) => *heard = Changed::Everything,
            (Topic::One(_) | Topic::Goodbye, _) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn topics(names: &[&str]) -> Changed {
        Changed::Topics(names.iter().map(|name| Arc::from(*name)).collect())
    }

    #[tokio::test(start_paused = true)]
    async fn changes_that_come_together_are_told_together() {
        let live = Live::default();
        let mut listening = live.listen(Uuid::from_u128(1), None);
        for topic in ["events", "people", "events"] {
            live.tell(To::Everyone, topic);
        }
        assert_eq!(listening.next().await, Some(topics(&["events", "people"])));
    }

    #[tokio::test(start_paused = true)]
    async fn nobody_hears_of_what_belongs_to_somebody_else() {
        let (bob, alice) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let live = Live::default();
        let mut listening = live.listen(alice, None);
        live.tell(To::User(bob), "diary");
        live.tell(To::User(alice), "notes");
        assert_eq!(listening.next().await, Some(topics(&["notes"])));
        live.tell_everything(To::User(bob));
        live.close();
        assert_eq!(listening.next().await, None);
        assert_eq!(live.listen(alice, None).next().await, None, "the hub is about to stop, so nobody can begin now");
    }

    #[tokio::test(start_paused = true)]
    async fn only_who_is_in_a_circle_hears_of_it() {
        let [circle, kari, leo] = [1, 2, 3].map(Uuid::from_u128);
        let live = Live::default();
        // Their accounts have other ids.
        let mut karis = live.listen(Uuid::from_u128(12), Some(kari));
        let mut leos = live.listen(Uuid::from_u128(13), Some(leo));
        live.set_circle(circle, [kari]);
        assert_eq!(karis.next().await, Some(Changed::Everything));
        live.tell(To::User(circle), "events");
        assert_eq!(karis.next().await, Some(topics(&["events"])));
        live.set_circle(circle, [leo]);
        assert_eq!(karis.next().await, Some(Changed::Everything), "what was in there has to go");
        assert_eq!(leos.next().await, Some(Changed::Everything), "and nothing from before");
        live.tell(To::User(circle), "events");
        live.tell(To::User(kari), "notes");
        assert_eq!(leos.next().await, Some(topics(&["events"])));
        live.close();
        assert_eq!(karis.next().await, None);
        assert_eq!(leos.next().await, None);
    }

    #[tokio::test(start_paused = true)]
    async fn whoever_falls_behind_starts_over() {
        let live = Live::default();
        let mut listening = live.listen(Uuid::from_u128(1), None);
        for _ in 0..MOST_WAITING * 2 {
            live.tell(To::Everyone, "photos");
        }
        assert_eq!(listening.next().await, Some(Changed::Everything));
    }
}
