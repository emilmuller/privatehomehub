//! Where people are, as far as they share it right now.
//!
//! The hub gets these from the chats and keeps them in memory only. Whoever the AI works for learns from it exactly what
//! they could see on their own map: in a chat, everybody in it has to be able to see it. That is decided here at every
//! look, so when somebody stops sharing, the AI knows nothing more from that moment on.

use std::{
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};

use hub_map::Spot;
use hub_protocol::ai::{Passing, PersonWatch};
use jiff::Timestamp;
use tokio::sync::watch;
use uuid::Uuid;

use crate::account::{Account, WorksFor};

/// Somebody who shares where they are. People are meant by their person and not by their account.
#[derive(Debug, Clone, PartialEq)]
pub struct Located {
    pub who: Uuid,
    pub name: String,
    /// Who can see it, including the one who shares.
    pub seen_by: HashSet<Uuid>,
    pub until: Option<Timestamp>,
    pub spot: Spot,
    /// In metres.
    pub accuracy: Option<f64>,
    /// In metres a second.
    pub speed: Option<f64>,
    pub at: Timestamp,
}

pub struct Whereabouts {
    all: watch::Sender<Vec<Located>>,
    since: Instant,
}

/// After a start, the hub knows nothing until the devices have spoken up again.
const SETTLED: Duration = Duration::from_secs(10 * 60);

/// Somebody has to go this much further than asked for to count as gone, so that a position that jumps around does not
/// look like coming and going.
const SLACK: f64 = 1.15;

impl Whereabouts {
    pub fn new() -> Self {
        Self { all: watch::Sender::default(), since: Instant::now() }
    }

    pub fn set(&self, all: Vec<Located>) {
        self.all.send_if_modified(|known| {
            let is_new = *known != all;
            *known = all;
            is_new
        });
    }

    /// Hears whenever somebody moves.
    pub fn listen(&self) -> watch::Receiver<Vec<Located>> {
        self.all.subscribe()
    }

    /// Everybody whose position is known to whoever this account stands for, each once and with the newest.
    pub fn seen_by(&self, account: &Account) -> Vec<Located> {
        let people: Vec<Uuid> = match &account.works_for {
            WorksFor::Person { person, .. } => vec![*person],
            // A guest could not see it on their own hub either.
            WorksFor::Chat(chat) => match chat.people().into_iter().collect() {
                Some(people) => people,
                None => return Vec::new(),
            },
            WorksFor::Home | WorksFor::Group(_) => return Vec::new(),
        };
        if people.is_empty() {
            return Vec::new();
        }
        let now = Timestamp::now();
        let mut newest: HashMap<Uuid, Located> = HashMap::new();
        for shared in self.all.borrow().iter() {
            let is_over = shared.until.is_some_and(|until| until <= now);
            let is_seen = people.iter().all(|person| shared.seen_by.contains(person));
            if is_seen && !is_over && newest.get(&shared.who).is_none_or(|known| known.at < shared.at) {
                newest.insert(shared.who, shared.clone());
            }
        }
        let mut all: Vec<Located> = newest.into_values().collect();
        all.sort_by(|a, b| a.name.cmp(&b.name));
        all
    }

    /// Whether the person is there now. `before` is what this said the last time. `None` while nobody can know.
    pub fn look(&self, account: &Account, watch: &PersonWatch, before: Option<&str>) -> Option<&'static str> {
        let Some(shared) = self.seen_by(account).into_iter().find(|shared| shared.who == watch.person) else {
            return (self.since.elapsed() > SETTLED).then_some(ENDED);
        };
        let center = Spot { latitude: watch.latitude, longitude: watch.longitude };
        let far = shared.spot.distance(center);
        let edge = if before == Some(THERE) { watch.metres * SLACK } else { watch.metres };
        Some(if far <= edge { THERE } else { AWAY })
    }
}

const THERE: &str = "there";
const AWAY: &str = "away";
const ENDED: &str = "does not share any more";

/// Whether this is what somebody waits for, and whether nothing more will come.
pub fn is_news(watch: &PersonWatch, before: Option<&str>, now: &str) -> (bool, bool) {
    let wanted = match watch.when {
        Passing::Comes => now == THERE,
        Passing::Leaves => now == AWAY,
    };
    let is_over = now == ENDED;
    ((wanted || is_over) && before != Some(now), is_over)
}

/// For the AI, which was not there when it was planned.
pub fn say(watch: &PersonWatch, now: &str) -> String {
    let PersonWatch { name, place, .. } = watch;
    let within = distance(watch.metres);
    match now {
        THERE => format!("{name} is now within {within} of {place}."),
        AWAY => format!("{name} is now further than {within} from {place}."),
        _ => format!(
            "{name} does not share where they are any more, so nobody can tell when they are near {place}. This \
             schedule has ended. Say so if someone is still waiting for it."
        ),
    }
}

/// As people say it. Nobody needs it more exactly than that.
pub fn distance(metres: f64) -> String {
    match metres {
        ..50. => "less than 50 m".into(),
        ..1000. => format!("{:.0} m", (metres / 50.).round() * 50.),
        ..10_000. => format!("{:.1} km", metres / 1000.),
        _ => format!("{:.0} km", metres / 1000.),
    }
}
