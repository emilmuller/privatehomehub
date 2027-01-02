//! Tells every open app what has changed, the moment it does.
//!
//! An app hears only *that* something changed, never what it is now. It asks for that the usual way, so there is a
//! single place that decides who may see what.
//!
//! - Tables in the databases of the family and of each person speak for themselves, and so do the ones the AI makes. The
//!   topic is the name of the table, see `hub_home::Home::announce`.
//! - Everything else calls [`Live::tell`] after it has changed something.
//! - A thermometer has another number every few seconds. So whoever only shows such a number among other things, or works
//!   something out from it, needs to know that nothing else has changed, see [`Live::tell_measured`].
//!
//! Parts of the hub that keep up with single rows of those databases, such as the search, use [`Live::listen_to_rows`].

mod first;

use std::{
    collections::{BTreeSet, HashMap},
    ops::Deref,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use parking_lot::{Mutex, RwLock};
use tokio::{
    sync::broadcast::{
        self,
        error::{RecvError, TryRecvError},
    },
    time::Instant,
};
use uuid::Uuid;

pub use first::Waits;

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
    told: Arc<Mutex<Told>>,
    /// After [`Self::close`].
    is_closed: Arc<AtomicBool>,
    /// Who waits for an answer right now.
    first: first::First,
}

/// When something was told last, for whoever keeps what was true a moment ago, see [`Live::moment`].
#[derive(Default)]
struct Told {
    /// Of everything that was ever told.
    count: u64,
    /// The number of the last one for each of them and each topic. Without a topic it was about everything.
    last: HashMap<(Concerns, Option<Arc<str>>), u64>,
    /// Since when something else is measured there than at the last count.
    measured: HashMap<(Concerns, Arc<str>), Instant>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Concerns {
    Everyone,
    /// An account or a circle.
    User(Uuid),
    Person(Uuid),
}

impl Told {
    fn note(&mut self, whom: &Whom, topic: Option<Arc<str>>) {
        self.count += 1;
        let concerned = match whom {
            Whom::To(to) => vec![to.concerned()],
            Whom::People(people) => people.iter().map(|person| Concerns::Person(*person)).collect(),
        };
        for one in concerned {
            if let Some(topic) = &topic {
                self.measured.remove(&(one, topic.clone()));
            }
            self.last.insert((one, topic.clone()), self.count);
        }
    }

    fn note_measured(&mut self, to: To, topic: Arc<str>) {
        self.measured.entry((to.concerned(), topic)).or_insert_with(Instant::now);
    }

    /// Counts what has been measured for long enough.
    fn catch_up(&mut self) {
        let due = self.measured.extract_if(|_, since| since.elapsed() >= MEASURED_COUNTS_AFTER);
        for ((one, topic), _) in due {
            self.count += 1;
            self.last.insert((one, Some(topic)), self.count);
        }
    }
}

impl To {
    fn concerned(self) -> Concerns {
        match self {
            Self::Everyone => Concerns::Everyone,
            Self::User(id) => Concerns::User(id),
        }
    }
}

/// Between two changes that somebody may know of. As long as it is the same, everything that they can see is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Moment(u64);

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
    /// Only what is measured there.
    Measured(Arc<str>),
    Everything,
    /// The hub is about to stop.
    Goodbye,
}

/// What changed since the last time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Changed {
    Topics(Topics),
    /// So much, or nobody knows. After going back to a restore point, for example.
    Everything,
}

/// The names of all that have changed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Topics {
    all: BTreeSet<Arc<str>>,
    /// Those of them where only what is measured has changed.
    measured: BTreeSet<Arc<str>>,
}

impl Topics {
    pub fn measured(&self) -> &BTreeSet<Arc<str>> {
        &self.measured
    }

    fn add(&mut self, topic: Arc<str>) {
        self.measured.remove(&topic);
        self.all.insert(topic);
    }

    fn add_measured(&mut self, topic: Arc<str>) {
        if self.all.insert(topic.clone()) {
            self.measured.insert(topic);
        }
    }
}

impl Deref for Topics {
    type Target = BTreeSet<Arc<str>>;

    fn deref(&self) -> &Self::Target {
        &self.all
    }
}

impl<Name: Into<Arc<str>>> FromIterator<Name> for Topics {
    fn from_iter<All: IntoIterator<Item = Name>>(all: All) -> Self {
        Self { all: all.into_iter().map(Into::into).collect(), measured: BTreeSet::new() }
    }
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

/// Until then, what somebody has worked out from something measured is still good enough, see [`Live::moment`].
const MEASURED_COUNTS_AFTER: Duration = Duration::from_secs(60);

/// An app that is further behind than this is told that everything changed.
const MOST_WAITING: usize = 1024;

impl Default for Live {
    fn default() -> Self {
        Self {
            topics: broadcast::channel(MOST_WAITING).0,
            circles: Arc::default(),
            rows: broadcast::channel(MOST_WAITING).0,
            told: Arc::default(),
            is_closed: Arc::default(),
            first: first::First::default(),
        }
    }
}

impl Live {
    /// Says that something changed. Costs nothing when nobody is listening.
    pub fn tell(&self, to: To, topic: &str) {
        tracing::debug!(?to, topic, "changed");
        self.send(Whom::To(to), Topic::One(topic.into()));
    }

    /// Says that something is measured there every few seconds and that it is another number now, such as a temperature, and
    /// that nothing else is different. Whoever shows the numbers themselves looks right away, as always.
    pub fn tell_measured(&self, to: To, topic: &str) {
        tracing::debug!(?to, topic, "measured");
        let topic: Arc<str> = topic.into();
        self.told.lock().note_measured(to, topic.clone());
        let _ = self.topics.send((Whom::To(to), Topic::Measured(topic)));
    }

    /// Has the apps look at this once more although nothing in it is different, such as after a part of the hub could not
    /// answer.
    pub fn look_again(&self, to: To, topic: &str) {
        let _ = self.topics.send((Whom::To(to), Topic::One(topic.into())));
    }

    pub fn tell_everything(&self, to: To) {
        tracing::debug!(?to, "everything changed");
        self.send(Whom::To(to), Topic::Everything);
    }

    fn send(&self, whom: Whom, topic: Topic) {
        let about = match &topic {
            Topic::One(topic) | Topic::Measured(topic) => Some(topic.clone()),
            Topic::Everything | Topic::Goodbye => None,
        };
        // Whoever hears of it finds the new moment.
        self.told.lock().note(&whom, about);
        let _ = self.topics.send((whom, topic));
    }

    /// The moment for what this account can see, except for these topics. Whoever keeps something that a part of the hub said
    /// takes it before asking, and may only show it as long as the moment is the same. After that it can say something that
    /// is private now.
    ///
    /// Something that is only measured counts after a minute, or the moment would never stay the same.
    pub fn moment(&self, user: Uuid, person: Option<Uuid>, but: &[&str]) -> Moment {
        let circles = self.circles.read();
        let mut told = self.told.lock();
        told.catch_up();
        let counts = |((concerns, topic), _): &(&(Concerns, Option<Arc<str>>), &u64)| {
            is_for((user, person), *concerns, &circles) && topic.as_deref().is_none_or(|topic| !but.contains(&topic))
        };
        Moment(told.last.iter().filter(counts).map(|(_, count)| *count).max().unwrap_or_default())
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
        self.send(Whom::People(concerned), Topic::Everything);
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

/// Whether this account, and the person it belongs to, may hear of it.
fn is_for((user, person): (Uuid, Option<Uuid>), concerns: Concerns, circles: &HashMap<Uuid, BTreeSet<Uuid>>) -> bool {
    match concerns {
        Concerns::Everyone => true,
        Concerns::User(id) if id == user => true,
        Concerns::User(id) => {
            person.is_some_and(|person| circles.get(&id).is_some_and(|people| people.contains(&person)))
        }
        Concerns::Person(id) => person == Some(id),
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
        let Some(whose) = self.whose else { return true };
        let is_for = |concerns| is_for(whose, concerns, &self.circles.read());
        match whom {
            Whom::To(To::Everyone) => is_for(Concerns::Everyone),
            Whom::To(To::User(id)) => is_for(Concerns::User(*id)),
            Whom::People(people) => people.iter().any(|person| is_for(Concerns::Person(*person))),
        }
    }

    fn hear(&mut self, whom: Whom, topic: Topic) {
        if !self.is_for_us(&whom) {
            return;
        }
        match (topic, self.heard.get_or_insert_with(|| Changed::Topics(Topics::default()))) {
            (Topic::One(topic), Changed::Topics(topics)) => topics.add(topic),
            (Topic::Measured(topic), Changed::Topics(topics)) => topics.add_measured(topic),
            (Topic::Everything, heard) => *heard = Changed::Everything,
            (Topic::One(_) | Topic::Measured(_) | Topic::Goodbye, _) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn topics(names: &[&str]) -> Changed {
        Changed::Topics(names.iter().copied().collect())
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
    async fn what_is_only_measured_says_so() {
        let live = Live::default();
        let mut listening = live.listen(Uuid::from_u128(1), None);
        live.tell_measured(To::Everyone, "devices");
        live.tell(To::Everyone, "events");
        let Some(Changed::Topics(heard)) = listening.next().await else { panic!("not everything") };
        assert_eq!(heard.iter().map(|topic| &**topic).collect::<Vec<_>>(), ["devices", "events"]);
        assert_eq!(heard.measured().iter().map(|topic| &**topic).collect::<Vec<_>>(), ["devices"]);
        for (first, then) in [
            (Live::tell as fn(&Live, To, &str), Live::tell_measured as fn(&Live, To, &str)),
            (Live::tell_measured, Live::tell),
        ] {
            first(&live, To::Everyone, "devices");
            then(&live, To::Everyone, "devices");
            assert_eq!(listening.next().await, Some(topics(&["devices"])), "a lamp was turned on as well");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn the_moment_changes_once_a_minute_with_what_is_measured() {
        let live = Live::default();
        let moment = || live.moment(Uuid::from_u128(12), None, &[]);
        let before = moment();
        for _ in 0..5 {
            live.tell_measured(To::Everyone, "devices");
            tokio::time::advance(Duration::from_secs(10)).await;
            assert_eq!(moment(), before);
        }
        // Nothing comes after it, and still it counts.
        tokio::time::advance(Duration::from_secs(10)).await;
        let after = moment();
        assert_ne!(after, before);
        tokio::time::advance(Duration::from_secs(600)).await;
        assert_eq!(moment(), after);
        live.tell_measured(To::Everyone, "devices");
        live.tell(To::Everyone, "devices");
        let after = moment();
        tokio::time::advance(Duration::from_secs(60)).await;
        assert_eq!(moment(), after, "that was in the last count already");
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

    #[test]
    fn the_moment_is_the_same_until_something_changes_that_somebody_can_see() {
        let [circle, kari, leo] = [1, 2, 3].map(Uuid::from_u128);
        let live = Live::default();
        let moment = || live.moment(Uuid::from_u128(12), Some(kari), &["home_looks"]);
        let mut before = moment();
        let mut is_new = || std::mem::replace(&mut before, moment()) != moment();
        assert!(!is_new());
        live.tell(To::User(leo), "events");
        live.tell(To::User(circle), "events");
        live.tell(To::Everyone, "home_looks");
        live.look_again(To::Everyone, "events");
        assert!(!is_new());
        live.tell(To::Everyone, "events");
        assert!(is_new());
        live.tell(To::Everyone, "events");
        assert!(is_new(), "again");
        live.tell(To::User(Uuid::from_u128(12)), "notes");
        assert!(is_new());
        live.tell_everything(To::Everyone);
        assert!(is_new());

        live.set_circle(circle, [kari, leo]);
        assert!(is_new());
        live.tell(To::User(circle), "events");
        assert!(is_new());
        live.set_circle(circle, [leo]);
        assert!(is_new(), "what is in there is not for them any more");
        live.tell(To::User(circle), "events");
        assert!(!is_new());
    }
}
