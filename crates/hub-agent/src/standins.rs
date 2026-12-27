//! Which models do not answer at the moment, and who steps in for them.
//!
//! Every job has a line of models: the one that was chosen for it, and those that the owner lets step in, in their
//! order. The first one that answers does it. What was meant for a model at home is only ever done at home, see
//! [`crate::settings::Settings::line`].

use std::{collections::HashMap, sync::Arc, time::Duration};

use hub_ai::{Error, Model};
use hub_protocol::ai::{Absence, AiChoice, AiTrouble, Instead};
use jiff::{SignedDuration, Timestamp};
use parking_lot::Mutex;
use tokio::sync::watch;
use uuid::Uuid;

use crate::own::Own;

/// Somebody has to put money into the account or a new key into the settings, so asking all the time is no use.
const UNTIL_SOMEBODY_HELPS: Duration = Duration::from_secs(30 * 60);

/// A service that stumbles is often back in a minute.
const FIRST_BREAK: Duration = Duration::from_secs(60);
const LONGEST_BREAK: Duration = Duration::from_secs(15 * 60);

/// Somebody is waiting, so a pause that is longer than this is as good as no answer.
const LONGEST_WAIT: Duration = Duration::from_secs(5);

/// What failed longer ago says nothing about now.
const FORGOTTEN_AFTER: Duration = Duration::from_secs(30 * 60);

/// A model, what people may know about it, and who pays for it.
#[derive(Clone)]
pub struct Candidate {
    pub model: Model,
    pub choice: AiChoice,
    pub payer: Payer,
}

#[derive(Clone)]
pub enum Payer {
    /// The home, for this person or for several.
    Home(Option<Uuid>),
    /// The person that the work is for, with an account or a computer of their own.
    Person(Arc<Own>),
}

/// Two people can both have a provider with the same name, and each has a key of their own.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Who {
    /// Set if it is one that somebody brought for themselves.
    person: Option<Uuid>,
    what: What,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum What {
    /// By the name that people see.
    Model(String),
    /// Everything the provider has.
    Provider(String),
}

impl Candidate {
    fn person(&self) -> Option<Uuid> {
        match &self.payer {
            Payer::Home(_) => None,
            Payer::Person(own) => Some(own.person()),
        }
    }

    fn by_model(&self) -> Who {
        Who { person: self.person(), what: What::Model(self.choice.name.clone()) }
    }

    fn by_provider(&self) -> Who {
        Who { person: self.person(), what: What::Provider(self.choice.provider.clone()) }
    }
}

#[derive(Debug, Clone)]
struct Trouble {
    why: Absence,
    message: String,
    /// The one that was asked.
    model: String,
    times: i32,
    since: Timestamp,
    last: Timestamp,
    until: Timestamp,
}

pub struct Standins {
    troubles: Mutex<HashMap<Who, Trouble>>,
    /// Changes when the owner has to do something.
    news: watch::Sender<Option<AiTrouble>>,
}

impl Default for Standins {
    fn default() -> Self {
        Self { troubles: Mutex::default(), news: watch::channel(None).0 }
    }
}

impl Standins {
    /// Whether this model can be asked now, and why not.
    pub fn absence(&self, who: &Candidate) -> Option<Absence> {
        self.absence_at(who, Timestamp::now())
    }

    fn absence_at(&self, who: &Candidate, now: Timestamp) -> Option<Absence> {
        let troubles = self.troubles.lock();
        let both = [who.by_provider(), who.by_model()];
        both.iter().filter_map(|who| troubles.get(who)).find(|trouble| trouble.until > now).map(|trouble| trouble.why)
    }

    /// Remembers that a model did not answer. The first time can be an accident, and asking once more is often faster
    /// than letting another one read everything.
    pub fn failed(&self, who: &Candidate, error: &Error) {
        self.failed_at(who, error, Timestamp::now());
    }

    fn failed_at(&self, candidate: &Candidate, error: &Error, now: Timestamp) {
        let (model, provider) = (|| candidate.by_model(), || candidate.by_provider());
        let (who, why, wait) = match error {
            Error::NoCredit(_) => {
                let why = if candidate.choice.plan { Absence::PlanUsedUp } else { Absence::NoCredit };
                (provider(), why, Some(UNTIL_SOMEBODY_HELPS))
            }
            Error::NotAllowed(_) => {
                let why = if candidate.choice.plan { Absence::SignedOut } else { Absence::KeyRefused };
                (provider(), why, Some(UNTIL_SOMEBODY_HELPS))
            }
            Error::Unreachable(_) => (provider(), Absence::Unreachable, None),
            Error::Unavailable { retry_after, .. } => {
                (model(), Absence::Unreachable, retry_after.filter(|wait| *wait > LONGEST_WAIT))
            }
            // These are about the request, or about the home.
            Error::Rejected(_) | Error::TooLong | Error::LimitReached => return,
        };
        // Whoever brought a model sees it in their settings, and the owner has nothing to do with it.
        let is_for_the_owner = who.person.is_none() && matches!(why, Absence::NoCredit | Absence::KeyRefused);
        let mut troubles = self.troubles.lock();
        let known = troubles.get(&who).filter(|known| now.duration_since(known.last).unsigned_abs() < FORGOTTEN_AFTER);
        let times = known.map_or(1, |known| known.times + 1);
        let wait = match wait {
            Some(wait) => wait.min(Duration::from_secs(60 * 60)),
            None if times == 1 => Duration::ZERO,
            None => (FIRST_BREAK * 2_u32.saturating_pow((times - 2).clamp(0, 10) as u32)).min(LONGEST_BREAK),
        };
        let is_news = known.is_none_or(|known| known.why != why);
        let trouble = Trouble {
            why,
            message: error.said().into(),
            model: candidate.choice.name.clone(),
            times,
            since: known.filter(|_| !is_news).map_or(now, |known| known.since),
            last: now,
            until: now + SignedDuration::try_from(wait).unwrap_or_default(),
        };
        let shown = shown(&who, &trouble);
        troubles.insert(who, trouble);
        drop(troubles);
        if is_for_the_owner && is_news {
            self.news.send_replace(Some(shown));
        }
    }

    /// It answered, so whatever was wrong is over.
    pub fn answered(&self, who: &Candidate) {
        let mut troubles = self.troubles.lock();
        if !troubles.is_empty() {
            troubles.remove(&who.by_model());
            troubles.remove(&who.by_provider());
        }
    }

    /// The models of the home, or those of this person, get a new chance, because somebody has changed something.
    pub fn forget(&self, person: Option<Uuid>) {
        self.troubles.lock().retain(|who, _| who.person != person);
    }

    /// What is wrong with the models of the home, or with those that this person brought.
    pub fn troubles(&self, person: Option<Uuid>) -> Vec<AiTrouble> {
        let now = Timestamp::now();
        let troubles = self.troubles.lock();
        let mut all: Vec<_> = troubles
            .iter()
            .filter(|(who, trouble)| who.person == person && trouble.until > now)
            .map(|(who, trouble)| shown(who, trouble))
            .collect();
        all.sort_by(|a, b| (&a.provider, &a.model).cmp(&(&b.provider, &b.model)));
        all
    }

    /// Says when somebody has to put money into an account, or a new key into the settings.
    pub fn listen(&self) -> watch::Receiver<Option<AiTrouble>> {
        self.news.subscribe()
    }
}

fn shown(who: &Who, trouble: &Trouble) -> AiTrouble {
    let (provider, model) = match &who.what {
        What::Provider(provider) => (Some(provider.clone()), trouble.model.clone()),
        What::Model(model) => (None, model.clone()),
    };
    AiTrouble { provider, model, why: trouble.why, message: trouble.message.clone(), since: trouble.since }
}

/// Whose turn it is.
pub struct Turn<'a> {
    pub who: &'a Candidate,
    /// Set when it is not the one that was chosen.
    pub instead: Option<Instead>,
}

/// The first of the line that is there. `absence` says why somebody is not, and `fits` whether somebody can read as much
/// as there is to read. Who cannot is better than nobody.
pub fn next<'a>(
    line: &'a [Candidate],
    absence: impl Fn(&Candidate) -> Option<Absence>,
    fits: impl Fn(&Model) -> bool,
) -> Option<Turn<'a>> {
    let (chosen, rest) = line.split_first()?;
    let Some(why) = absence(chosen) else { return Some(Turn { who: chosen, instead: None }) };
    let there: Vec<_> = rest.iter().filter(|candidate| absence(candidate).is_none()).collect();
    let who = there.iter().find(|one| fits(&one.model)).or(there.first())?;
    Some(Turn { who, instead: Some(Instead { of: chosen.choice.name.clone(), why }) })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candidate(name: &str, provider: &str, room: u32) -> Candidate {
        let endpoint = hub_ai::Endpoint {
            protocol: hub_ai::Protocol::OpenAiChat,
            base_url: None,
            api_key: Some("key".into()),
            plan: false,
            passes_on: false,
        };
        let model = Model {
            endpoint,
            name: name.into(),
            context_window: room,
            max_output: 1000,
            effort: Default::default(),
            web_search: false,
            price: None,
        };
        let choice =
            AiChoice { name: name.into(), model: name.into(), provider: provider.into(), ..AiChoice::default() };
        Candidate { model, choice, payer: Payer::Home(None) }
    }

    fn overloaded() -> Error {
        Error::Unavailable { message: "Overloaded".into(), retry_after: None }
    }

    #[test]
    fn one_accident_is_no_reason_to_change_but_two_are() {
        let standins = Standins::default();
        let opus = candidate("Opus", "Claude", 1000);
        let haiku = candidate("Haiku", "Claude", 1000);
        let now = Timestamp::now();
        standins.failed_at(&opus, &overloaded(), now);
        assert_eq!(standins.absence_at(&opus, now), None);
        standins.failed_at(&opus, &overloaded(), now);
        assert_eq!(standins.absence_at(&opus, now), Some(Absence::Unreachable));
        assert_eq!(standins.absence_at(&haiku, now), None);
        // It gets a new chance, and a longer break if it fails again.
        let later = now + SignedDuration::from_secs(61);
        assert_eq!(standins.absence_at(&opus, later), None);
        standins.failed_at(&opus, &overloaded(), later);
        assert!(standins.absence_at(&opus, later + SignedDuration::from_secs(100)).is_some());
        standins.answered(&opus);
        assert_eq!(standins.absence_at(&opus, later), None);
    }

    #[test]
    fn an_empty_account_is_empty_for_all_its_models_and_the_owner_hears_of_it_once() {
        let standins = Standins::default();
        let mut news = standins.listen();
        let opus = candidate("Opus", "Claude", 1000);
        let haiku = candidate("Haiku", "Claude", 1000);
        standins.failed(&opus, &Error::NoCredit("empty".into()));
        assert_eq!(standins.absence(&haiku), Some(Absence::NoCredit));
        assert!(news.has_changed().unwrap());
        assert_eq!(news.borrow_and_update().as_ref().unwrap().provider.as_deref(), Some("Claude"));
        standins.failed(&haiku, &Error::NoCredit("empty".into()));
        assert!(!news.has_changed().unwrap());
        assert_eq!(standins.troubles(None).len(), 1);
    }

    #[test]
    fn the_first_one_that_is_there_and_has_room_steps_in() {
        let line = [candidate("Opus", "Claude", 1000), candidate("Small", "Home", 10), candidate("Big", "Home", 1000)];
        let who = |away: &[&str], fits: u32| {
            let absence = |one: &Candidate| away.contains(&one.choice.name.as_str()).then_some(Absence::NoCredit);
            let turn = next(&line, absence, |model| model.context_window >= fits)?;
            Some((turn.who.choice.name.clone(), turn.instead.map(|instead| instead.of)))
        };
        let instead = |name: &str| Some((name.to_owned(), Some("Opus".to_owned())));
        assert_eq!(who(&[], 5000), Some(("Opus".into(), None)));
        assert_eq!(who(&["Opus"], 5), instead("Small"));
        assert_eq!(who(&["Opus"], 500), instead("Big"));
        assert_eq!(who(&["Opus"], 5000), instead("Small"));
        assert_eq!(who(&["Opus", "Small", "Big"], 5), None);
    }
}
