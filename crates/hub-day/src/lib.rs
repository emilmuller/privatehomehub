//! One person's day at a glance: what is on, in one or two sentences, and what does not fit together.
//!
//! Everything is worked out when somebody looks, from what they can see themselves: the calendars of the family and
//! their own private ones. So nothing in here can tell anybody about somebody else's private plans. It works without an
//! AI. With one, a small model reads once what a new plan is like, and finds better words for the day. Both happen in the
//! background, so nobody ever waits for a model.

mod absences;
mod brief;
mod for_home;
mod known;
mod nature;
mod noticing;
mod routes;
mod store;

#[cfg(test)]
mod tests;

use std::{
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    sync::Arc,
    time::{Duration, Instant},
};

use futures::future::BoxFuture;
use hub_calendar::{Calendars, Viewer};
use hub_home::{Home, Preview, PrivateHomes};
use hub_live::Live;
use hub_notice::{Answer, Asked, Lookout, NoticeError, Notices};
use hub_protocol::{
    Audience,
    calendar::{AgendaRequest, Calendar, CalendarContent, EditEvent, Look, Participant, Reply, Scope},
    day::Day,
    notices::{Notice, Pressed},
};
use hub_vault::Vault;
use hub_weather::WeatherService;
use jiff::{Timestamp, ToSpan, civil::Date};
use parking_lot::Mutex;
use serde_json::{Value, json};
use tokio::sync::OnceCell;
use uuid::Uuid;

pub use routes::router;

use brief::Facts;
use known::{Known, Mark, Plan, Somebody};
use nature::Nature;
use noticing::Deed;
use store::{LastLook, Store};

/// Better words are made again when plans change, but not more often than this for one day.
const MOST_WORDS: i64 = 8;
/// Somebody who changes one thing often changes another.
const SETTLED: Duration = Duration::from_secs(20);
/// So long the hub leaves a question alone that a model did not answer.
const TRY_AGAIN: Duration = Duration::from_secs(60 * 60);
/// How often the hub looks whether there is a new day to find words for.
const ROUND: Duration = Duration::from_secs(10 * 60);
/// So many plans at once are put to the small model.
const MOST_PLANS: usize = 40;
/// So many questions are answered at the same time without finding out the same things again.
const AT_ONCE: usize = 8;

type Result<T> = anyhow::Result<T>;

/// Asks a small model for somebody: what this is for in words for people, what it is told, and the facts. None without an AI,
/// or when it has no answer.
pub type Ask = dyn Fn(Viewer, Purpose, &'static str, String) -> BoxFuture<'static, Option<String>> + Send + Sync;

/// What people read about it in Activity.
#[derive(Debug, Clone, Copy)]
pub struct Purpose {
    pub title: &'static str,
    pub reason: &'static str,
}

const NATURE: Purpose = Purpose {
    title: "Read new events",
    reason: "To notice when someone is away, rain, missing rides and nobody being home",
};
const BRIEF: Purpose = Purpose { title: "Summarized a day", reason: "Something on that day changed" };

/// What this needs from the hub.
pub struct Setup {
    pub home: Home,
    pub private_homes: PrivateHomes,
    pub vault: Vault,
    pub calendars: Calendars,
    pub weather: WeatherService,
    pub notices: Notices,
    pub live: Live,
    pub has_ai: Box<dyn Fn() -> bool + Send + Sync>,
    pub ask: Box<Ask>,
}

/// Cheap to clone.
#[derive(Clone)]
pub struct Days(Arc<Inner>);

struct Inner {
    setup: Setup,
    /// Questions that a model has now, or could not answer a while ago.
    asked: Mutex<HashMap<(Uuid, String), Instant>>,
    /// Home and the notices ask for the same day several times to answer one question. This is what was found out for
    /// the last ones, by the account and the exact moment of the question, so it is never older than that.
    known: Mutex<VecDeque<(Question, Shared)>>,
}

/// The account, the moment, and the changes that are previewed.
type Question = (Uuid, Timestamp, Option<Uuid>);

/// What everybody waits for who asked the same question.
type Shared = Arc<OnceCell<Arc<Known>>>;

/// Puts the tables of this feature into a database. Whoever opens one does this before the AI can use it.
pub async fn furnish(home: &Home) -> Result<()> {
    store::NATURES.furnish(home).await?;
    store::WORDS.furnish(home).await?;
    absences::TABLES.furnish(home).await?;
    // The events say the same.
    home.leave_out_of_search(&[("absences", &["*"])]).await?;
    // It writes these again when they no longer fit.
    let tables = ["absences", "day_words", "plan_natures"];
    home.leave_out_of_changes(&tables).await?;
    Ok(home.follows_elsewhere(&tables, &[]).await?)
}

impl Days {
    pub fn new(setup: Setup) -> Self {
        Self(Arc::new(Inner { setup, asked: Mutex::default(), known: Mutex::default() }))
    }

    /// The day of somebody, from what they can see.
    pub async fn day(&self, asked: &Asked) -> Result<Day> {
        let notices = async { Ok(self.0.setup.notices.of(asked).await?) };
        let (known, notices) = futures::try_join!(self.known(asked), notices)?;
        let date = brief::day_to_show(&known);
        let facts = Facts::new(&known, date);
        let words = self.private(asked.user).await?.words(date, &facts.name()).await?;
        let brief = match words {
            Some(pieces) => hub_protocol::day::Brief { facts: facts.name(), pieces },
            None => {
                self.find_words(asked, date, &facts);
                facts.brief()
            }
        };
        Ok(Day { date, brief, notices })
    }

    async fn private(&self, user: Uuid) -> Result<Store> {
        Ok(Store::new(self.0.setup.private_homes.open(user).await?.home))
    }

    /// Where something is kept that is for these people.
    async fn store_of(&self, user: Uuid, audience: Audience) -> Result<Store> {
        let home = match audience {
            Audience::Home => self.0.setup.home.clone(),
            Audience::Private => return self.private(user).await,
            Audience::Circle(id) => self.0.setup.private_homes.open(id).await?.home,
        };
        Ok(Store::new(home))
    }

    /// Everything about the days ahead that somebody can see.
    async fn known(&self, asked: &Asked) -> Result<Arc<Known>> {
        let question = (asked.user, asked.now, Preview::now());
        let shared = {
            let mut known = self.0.known.lock();
            let shared = known.iter().find(|(other, _)| *other == question).map(|(_, shared)| shared.clone());
            shared.unwrap_or_else(|| {
                let shared = Shared::default();
                known.push_front((question, shared.clone()));
                known.truncate(AT_ONCE);
                shared
            })
        };
        let today = asked.today();
        // Something that began yesterday can still be on.
        let ahead = (today, today.saturating_add(noticing::AHEAD.days()));
        shared.get_or_try_init(|| async { self.find_out(asked, ahead).await.map(Arc::new) }).await.cloned()
    }

    /// Collects it from all over the hub, for the days from the first until the last.
    async fn find_out(&self, asked: &Asked, (from, to): (Date, Date)) -> Result<Known> {
        let setup = &self.0.setup;
        let viewer = Viewer { user: asked.user, person: asked.person };
        let (calendars, people, carers, accounts, location) = futures::join!(
            setup.calendars.calendars(viewer),
            setup.calendars.people(viewer),
            setup.vault.carers(),
            setup.vault.accounts(),
            setup.home.location(),
        );
        let (calendars, mut carers, accounts, location) = (calendars?, carers?, accounts?, location?);
        let people = people?.into_iter().map(|person| Somebody {
            has_account: accounts.iter().any(|(owner, _)| *owner == person.id),
            carers: carers.remove(&person.id).unwrap_or_default(),
            id: person.id,
            name: person.name,
            birthday: person.birthday,
        });
        let people = people.collect();

        let country = location.as_ref().and_then(|location| location.country.clone());
        let wanted: HashMap<Uuid, Calendar> = calendars
            .into_iter()
            .filter(|calendar| calendar.details.content.has_events() || is_special(calendar, country.as_deref()))
            .map(|calendar| (calendar.id, calendar))
            .collect();
        let request = AgendaRequest {
            from,
            to,
            time_zone: asked.zone.iana_name().unwrap_or("UTC").into(),
            calendars: wanted.keys().copied().collect(),
        };
        let weather = async {
            let location = location.as_ref()?;
            setup.weather.at(location.latitude, location.longitude).await
        };
        let agenda = async {
            // Without any, it would mean all of them.
            if wanted.is_empty() { Ok(vec![]) } else { Ok(setup.calendars.agenda(viewer, &request).await?.occurrences) }
        };
        let (agenda, weather): (Result<Vec<_>>, _) = futures::join!(agenda, weather);

        let (mut plans, mut marks) = (vec![], vec![]);
        for it in agenda? {
            let calendar = wanted.get(&it.calendar);
            if it.look != Look::Event {
                continue;
            }
            if calendar.is_some_and(|calendar| calendar.details.content.has_events()) {
                plans.push(Plan::new(it, calendar, asked.person, Nature::default()));
            } else {
                let is_birthday = calendar.is_some_and(is_birthdays);
                marks.push(Mark {
                    day: it.when.start().date(),
                    person: it.event.filter(|_| is_birthday),
                    title: it.title,
                });
            }
        }
        self.read_natures(viewer, &mut plans).await?;

        let me = asked.person;
        let mut invited_by = HashMap::new();
        for plan in &plans {
            let is_open = plan.it.people.iter().any(|who| who.person == me && who.reply == Reply::Waiting);
            let Some(event) = plan.it.event.filter(|event| is_open && !invited_by.contains_key(event)) else {
                continue;
            };
            if let Some(by) = setup.calendars.event(viewer, event).await.ok().and_then(|event| event.created_by) {
                invited_by.insert(event, by);
            }
        }
        let has_ai = (setup.has_ai)();
        Ok(Known { asked: asked.clone(), people, plans, marks, weather, invited_by, has_ai })
    }

    /// Says what each plan is like. What nobody has read yet is guessed, and read in the background.
    async fn read_natures(&self, viewer: Viewer, plans: &mut [Plan]) -> Result<()> {
        let audiences: HashSet<Audience> = plans.iter().map(|plan| plan.audience).collect();
        for audience in audiences {
            // What they say is only for whoever can see the plans, so it is kept where the plans are.
            let store = self.store_of(viewer.user, audience).await?;
            let mut words = Vec::new();
            for plan in plans.iter().filter(|plan| plan.audience == audience) {
                words.push(nature::words_of(&plan.it));
            }
            let known = store.natures(&words).await?;
            let mut new = BTreeMap::new();
            for plan in plans.iter_mut().filter(|plan| plan.audience == audience) {
                let words = nature::words_of(&plan.it);
                plan.nature = known.get(&words).copied().unwrap_or_else(|| Nature::guess(&words));
                if let Some(event) = plan.it.event.filter(|_| !known.contains_key(&words)) {
                    new.insert(words, event);
                }
            }
            // Nothing stays of a preview, so nobody reads what is in it either.
            if !new.is_empty() && (self.0.setup.has_ai)() && Preview::now().is_none() {
                self.learn_natures(viewer, audience, store, new.into_iter().take(MOST_PLANS).collect());
            }
        }
        Ok(())
    }

    /// Has the small model read what new plans are like. The table tells the apps when that is done.
    fn learn_natures(&self, viewer: Viewer, audience: Audience, store: Store, new: Vec<(String, Uuid)>) {
        let words: Vec<String> = new.iter().map(|(words, _)| words.clone()).collect();
        let question = nature::ask(&words);
        // What several people can see is read for all of them.
        let whose = if audience == Audience::Private { viewer.user } else { Uuid::nil() };
        let Some(turn) = self.turn(whose, &question) else { return };
        let this = self.clone();
        tokio::spawn(async move {
            let Some(answer) = (this.0.setup.ask)(viewer, NATURE, nature::QUESTION, question).await else {
                return;
            };
            let read = nature::answers(&words, &answer);
            // Whatever it left out is not asked for again and again.
            let read = new.into_iter().map(|(words, event)| {
                let nature = read.get(&words).copied().unwrap_or_else(|| Nature::guess(&words));
                (words, event, nature)
            });
            match store.learn(read).await {
                Ok(()) => this.done(turn),
                Err(error) => tracing::warn!("What plans are like could not be kept: {error:#}"),
            }
        });
    }

    /// Finds better words for a day in the background. They are there the next time somebody looks.
    fn find_words(&self, asked: &Asked, date: Date, facts: &Facts) {
        if !(self.0.setup.has_ai)() {
            return;
        }
        let Some(turn) = self.turn(asked.user, &facts.name()) else { return };
        let (this, asked, name) = (self.clone(), asked.clone(), facts.name());
        tokio::spawn(async move {
            match this.better_words(&asked, date, &name).await {
                Ok(true) => this.done(turn),
                Ok(false) => {}
                Err(error) => tracing::warn!("There are no better words for a day: {error:#}"),
            }
        });
    }

    /// Whether there are some now, or none are needed any more.
    async fn better_words(&self, asked: &Asked, date: Date, name: &str) -> Result<bool> {
        let store = self.private(asked.user).await?;
        match store.times(date).await? {
            0 => {}
            MOST_WORDS.. => return Ok(false),
            _ => tokio::time::sleep(SETTLED).await,
        }
        let asked = Asked { now: Timestamp::now(), ..asked.clone() };
        let known = self.known(&asked).await?;
        let facts = Facts::new(&known, date);
        if facts.name() != name {
            return Ok(true);
        }
        let viewer = Viewer { user: asked.user, person: asked.person };
        let answer = (self.0.setup.ask)(viewer, BRIEF, brief::QUESTION, facts.text()).await;
        let Some(answer) = answer else { return Ok(false) };
        let Some(brief) = facts.read(&answer) else {
            tracing::info!("The words for a day said something that is not in the facts, so they are not used");
            return Ok(false);
        };
        let look = LastLook { time_zone: asked.zone.iana_name().unwrap_or("UTC").into(), clock_24: asked.clock_24 };
        store.keep_words(date, name, &brief.pieces, &look).await?;
        Ok(true)
    }

    /// Takes a question to a model, unless it has it already or had no answer a while ago.
    fn turn(&self, user: Uuid, question: &str) -> Option<(Uuid, String)> {
        let mut asked = self.0.asked.lock();
        asked.retain(|_, at| at.elapsed() < TRY_AGAIN);
        let turn = (user, question.to_owned());
        if asked.contains_key(&turn) {
            return None;
        }
        asked.insert(turn.clone(), Instant::now());
        Some(turn)
    }

    fn done(&self, turn: (Uuid, String)) {
        self.0.asked.lock().remove(&turn);
    }

    /// Finds the words for the next day before somebody gets up, for everybody who has looked at theirs lately. Never
    /// ends.
    pub async fn work(self) {
        let mut rounds = tokio::time::interval(ROUND);
        loop {
            rounds.tick().await;
            // People come and go while the hub runs.
            let everybody = self.0.setup.vault.owners().await.unwrap_or_else(|error| {
                tracing::warn!("Nobody's day could be prepared: {error}");
                Vec::new()
            });
            for (user, person) in everybody {
                if let Err(error) = self.prepare(user, person).await {
                    tracing::warn!("A day could not be prepared: {error:#}");
                }
            }
        }
    }

    async fn prepare(&self, user: Uuid, person: Uuid) -> Result<()> {
        // Whoever has no database of their own has not looked at a day either.
        if !(self.0.setup.has_ai)() || !self.0.setup.private_homes.is_there(user).await? {
            return Ok(());
        }
        let Some(look) = self.private(user).await?.last_look().await? else { return Ok(()) };
        let zone = hub_dates::time_zone(&look.time_zone)?;
        let asked = Asked { user, person, now: Timestamp::now(), zone, clock_24: look.clock_24 };
        // The day before is over by then, and the forecast for the morning is good enough.
        if asked.zone.to_datetime(asked.now).hour() < 4 {
            return Ok(());
        }
        self.day(&asked).await.map(drop)
    }

    async fn press(&self, asked: &Asked, with: &Value) -> Result<Pressed> {
        let calendars = &self.0.setup.calendars;
        let viewer = Viewer { user: asked.user, person: asked.person };
        let (event, original, when, reply) = match serde_json::from_value(with.clone())? {
            Deed::Join { event, original, when } => (event, original, when, None),
            Deed::Answer { event, original, when, reply } => (event, original, when, Some(reply)),
            Deed::Going { event, people } => return self.say_who_goes(asked, event, people).await,
        };
        let known = calendars.event(viewer, event).await?;
        let mut details = known.details;
        details.when = when;
        let mine = details.people.iter_mut().find(|who| who.person == asked.person);
        match (mine, reply.unwrap_or(Reply::Yes)) {
            (Some(mine), reply) => mine.reply = reply,
            (None, reply) => details.people.push(Participant { person: asked.person, reply }),
        }
        let title = details.title.clone();
        let undo = Uuid::now_v7();
        // An invitation is for all of them, but somebody who takes a child only does so this time.
        let scope = if reply.is_none() { Scope::This } else { Scope::All };
        let edit = EditEvent {
            version: known.version,
            scope,
            original,
            undo: Some(undo),
            details,
            attachments: Default::default(),
        };
        calendars.change_event(viewer, event, edit, &asked.zone).await?;
        let said = match reply {
            None => format!("You're taking part in {title}"),
            Some(Reply::No) => format!("You're not going to {title}"),
            Some(_) => format!("You're going to {title}"),
        };
        Ok(Pressed { said: Some(said), back: Some(json!(undo)) })
    }

    async fn say_who_goes(&self, asked: &Asked, event: Uuid, people: Vec<Uuid>) -> Result<Pressed> {
        let calendars = &self.0.setup.calendars;
        let viewer = Viewer { user: asked.user, person: asked.person };
        let known = calendars.event(viewer, event).await?;
        let mut details = known.details;
        details.people = people.into_iter().map(|person| Participant { person, reply: Reply::Yes }).collect();
        let said = format!("Saved who is going to {}", details.title);
        let undo = Uuid::now_v7();
        // Whoever goes on a journey that repeats does so each time.
        let edit = EditEvent {
            version: known.version,
            scope: Scope::All,
            original: None,
            undo: Some(undo),
            details,
            attachments: Default::default(),
        };
        calendars.change_event(viewer, event, edit, &asked.zone).await?;
        Ok(Pressed { said: Some(said), back: Some(json!(undo)) })
    }
}

/// Feasts at home and birthdays.
fn is_special(calendar: &Calendar, home: Option<&str>) -> bool {
    match &calendar.details.content {
        CalendarContent::Holidays { country, kind: None, .. } => {
            country.as_deref().is_none_or(|country| home.is_none_or(|home| home == country))
        }
        _ => is_birthdays(calendar),
    }
}

fn is_birthdays(calendar: &Calendar) -> bool {
    matches!(&calendar.details.content, CalendarContent::Live { view } if view == "calendar_birthdays")
}

impl Lookout for Days {
    fn id(&self) -> &'static str {
        "day"
    }

    fn look<'a>(&'a self, asked: &'a Asked) -> Answer<'a, Vec<Notice>> {
        Box::pin(async {
            let known = self.known(asked).await.map_err(|error| format!("{error:#}"))?;
            Ok(noticing::all(&known))
        })
    }

    fn look_ahead<'a>(&'a self, asked: &'a Asked, from: Date, until: Date) -> Answer<'a, Vec<Notice>> {
        Box::pin(async move {
            if until < asked.today().saturating_add(noticing::AHEAD.days()) {
                return Ok(vec![]);
            }
            // The last day of a question to the calendar is not a part of the answer.
            let days = (from, until.saturating_add(1.day()));
            let known = self.find_out(asked, days).await.map_err(|error| format!("{error:#}"))?;
            Ok(noticing::all(&known))
        })
    }

    fn press<'a>(&'a self, asked: &'a Asked, _: &'a Notice, with: &'a Value) -> Answer<'a, Pressed> {
        Box::pin(async { self.press(asked, with).await.map_err(|error| error.to_string()) })
    }

    fn take_back<'a>(&'a self, asked: &'a Asked, with: &'a Value) -> Answer<'a, ()> {
        Box::pin(async {
            let undo = serde_json::from_value(with.clone()).map_err(|_| "This can't be undone".to_owned())?;
            let viewer = Viewer { user: asked.user, person: asked.person };
            self.0.setup.calendars.undo(viewer, undo).await.map_err(|error| error.to_string())
        })
    }
}

impl From<DayError> for hub_web::ApiError {
    fn from(DayError(error): DayError) -> Self {
        match error.downcast::<NoticeError>() {
            Ok(error) => error.into(),
            Err(error) => error.into(),
        }
    }
}

/// Anything that went wrong while looking at a day.
struct DayError(anyhow::Error);

impl From<anyhow::Error> for DayError {
    fn from(error: anyhow::Error) -> Self {
        Self(error)
    }
}
