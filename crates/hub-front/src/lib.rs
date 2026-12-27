//! What is on Home for one person at one moment.
//!
//! No part of the hub has a place there. Each one [offers](Offers) what it has right now, and says how much that is worth
//! a look. From everything there is, the assistant chooses what somebody sees, in which order and how large
//! ([`ask`]). Without an assistant, and until it has answered, plain rules choose ([`choose`]). What somebody always
//! or never wants to see counts more, and what is urgent is always there.
//!
//! A choice is made once for each [situation](Fronts::situation): the time of the day, and what there was to show. So Home
//! looks the same as the last time unless something is different, opens at once, and costs little. The choice for the next
//! part of the day is made before it begins ([`Fronts::work`]).

mod ask;
mod choose;
mod notices;
mod offer;
mod part;
mod routes;
mod store;

#[cfg(test)]
mod tests;

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    hash::{DefaultHasher, Hash, Hasher},
    sync::Arc,
    time::{Duration, Instant},
};

use futures::future::join_all;
use hub_home::{Home, HomeError, PrivateHomes};
use hub_notice::{Answer, Asked};
use hub_protocol::front::{ChosenBy, HomePage, HomePlaced, HomeThing, HomeWish, Wish};
use hub_vault::Vault;
use jiff::{SignedDuration, Timestamp, civil::Weekday, tz::TimeZone};
use parking_lot::{Mutex, RwLock};
use uuid::Uuid;

pub use offer::{Ask, Offer, Offers, Worth};
pub use routes::router;

/// For `examples/choices.rs`, which measures how well a model chooses.
#[doc(hidden)]
pub mod choosing {
    pub use crate::{
        ask::{QUESTION, facts, read},
        choose::{Last, Pick, Table},
    };
}

use choose::{Pick, Table, decided, say_once};
use part::Part;
use store::Store;

/// Longer than this, nobody waits for one of the parts.
const PATIENCE: Duration = Duration::from_secs(5);
/// What a part said last stands in for it so long, when it cannot answer.
const RECOVERS: SignedDuration = SignedDuration::from_mins(5);
/// So many choices of the assistant for one person and day.
const MOST_CHOICES: i64 = 16;
/// Things often change together, and one choice is enough for them.
const SETTLED: Duration = Duration::from_secs(10);
/// So long the hub leaves a question alone that a model did not answer.
const TRY_AGAIN: Duration = Duration::from_secs(60 * 60);
/// How often the hub looks whether another part of the day is about to begin.
const ROUND: Duration = Duration::from_secs(5 * 60);
/// So long before that, the choice for it is made.
const AHEAD: SignedDuration = SignedDuration::from_mins(15);
/// Nobody prepares anything for people who have not looked for so long.
const GONE: SignedDuration = SignedDuration::from_hours(4 * 24);
/// It is written down only so often when somebody looked.
const NOTED: SignedDuration = SignedDuration::from_hours(1);

#[derive(Debug, thiserror::Error)]
pub enum FrontError {
    #[error(transparent)]
    Home(#[from] HomeError),
    #[error("the database failed")]
    Database(#[from] sqlx::Error),
}

pub type Result<T, E = FrontError> = std::result::Result<T, E>;

/// What this needs from the hub.
pub struct Setup {
    pub vault: Vault,
    pub private_homes: PrivateHomes,
    pub has_ai: Box<dyn Fn() -> bool + Send + Sync>,
    pub ask: Box<Ask>,
    pub left_out: Box<LeftOut>,
}

/// The keys of the pages that somebody has hidden, or that something else stands in for. They have nothing on Home.
pub type LeftOut = dyn Fn(Uuid, Uuid) -> Answer<'static, HashSet<String>> + Send + Sync;

/// Cheap to clone.
#[derive(Clone)]
pub struct Fronts(Arc<Inner>);

struct Inner {
    setup: Setup,
    parts: RwLock<Vec<Arc<dyn Offers>>>,
    /// What each part offered last to an account.
    said: Mutex<HashMap<(Uuid, &'static str), (Timestamp, Vec<Offer>)>>,
    /// Questions that a model has now, or could not answer a while ago.
    asked: Mutex<HashMap<(Uuid, String), Instant>>,
}

/// Puts the tables of this feature into the hub's database.
pub async fn furnish(home: &Home) -> Result<()> {
    store::TABLES.furnish(home).await?;
    let tables = ["home_pages", "home_wishes", "home_looks", "home_opened"];
    home.leave_out_of_search(&tables.map(|table| (table, ["*"].as_slice()))).await?;
    home.leave_out_of_changes(&tables).await?;
    // What somebody wishes for can be brought back. The rest only says what was shown.
    Ok(home.follows_elsewhere(&["home_pages", "home_looks", "home_opened"], &[]).await?)
}

impl Fronts {
    pub fn new(setup: Setup) -> Self {
        Self(Arc::new(Inner { setup, parts: RwLock::default(), said: Mutex::default(), asked: Mutex::default() }))
    }

    pub fn add(&self, part: impl Offers) {
        self.0.parts.write().push(Arc::new(part));
    }

    /// Home as it is for somebody now.
    pub async fn page(&self, asked: &Asked) -> Result<HomePage> {
        let store = self.store(asked.user).await?;
        let (table, look) = futures::try_join!(self.table(&store, asked), store.look())?;
        let kept = look.and_then(|look| look.kept);
        let automatic = kept.is_none();
        let picks = match kept {
            Some(kept) => kept,
            None => self.choice(&store, asked, &table).await?,
        };
        let (things, others) = table.settle(&picks);
        Ok(HomePage { things, others, automatic })
    }

    async fn store(&self, user: Uuid) -> Result<Store> {
        Ok(Store::new(self.0.setup.private_homes.open(user).await?.home))
    }

    async fn table(&self, store: &Store, asked: &Asked) -> Result<Table> {
        let offers = async { Ok(self.offers(asked).await) };
        let (mut offers, wishes, last) = futures::try_join!(offers, store.wishes(), store.last(asked))?;
        let wishes = decided(&offers, wishes);
        say_once(&mut offers, &wishes);
        Ok(Table { offers, wishes, last })
    }

    /// Everything that the parts of the hub have for Home right now.
    async fn offers(&self, asked: &Asked) -> Vec<Offer> {
        let parts = self.0.parts.read().clone();
        let answers = join_all(parts.iter().map(|part| tokio::time::timeout(PATIENCE, part.offers(asked))));
        let (answers, left_out) = futures::join!(answers, (self.0.setup.left_out)(asked.user, asked.person));
        let left_out = left_out.unwrap_or_else(|error| {
            tracing::warn!("Nobody knows which pages are hidden: {error}");
            HashSet::new()
        });
        let mut said = self.0.said.lock();
        let mut offers = Vec::new();
        for (part, answer) in parts.iter().zip(answers) {
            let about = (asked.user, part.name());
            match answer.unwrap_or_else(|_| Err("it took too long".into())) {
                Ok(new) => {
                    offers.extend(new.iter().cloned());
                    said.insert(about, (asked.now, new));
                }
                // What is on Home must not vanish and come back because one part has trouble for a moment.
                Err(error) => {
                    tracing::warn!("{} has nothing for Home: {error}", part.name());
                    let last = said.get(&about).filter(|(at, _)| asked.now.duration_since(*at) < RECOVERS);
                    offers.extend(last.iter().flat_map(|(_, last)| last.iter().cloned()));
                }
            }
        }
        offers.retain(|offer| offer.thing.page().is_none_or(|page| !left_out.contains(&*page)));
        offers
    }

    /// Stands for everything a choice depends on. While it is the same, nothing on Home moves.
    fn situation(asked: &Asked, table: &Table) -> String {
        let now = asked.zone.to_datetime(asked.now);
        let is_free = matches!(now.weekday(), Weekday::Saturday | Weekday::Sunday);
        let mut offers: Vec<_> = table.offers.iter().map(|offer| (offer.key(), offer.worth, offer.sizes)).collect();
        offers.sort_unstable();
        let wishes: BTreeMap<&String, Option<bool>> =
            table.wishes.iter().map(|(name, wish)| (name, wish.show)).collect();
        let mut hasher = DefaultHasher::new();
        (offers, wishes, is_free).hash(&mut hasher);
        format!("{}-{:016x}", Part::of(now.time()).words(), hasher.finish())
    }

    async fn choice(&self, store: &Store, asked: &Asked, table: &Table) -> Result<Vec<Pick>> {
        let situation = Self::situation(asked, table);
        if let Some(mut page) = store.page(&situation, asked.today()).await? {
            if page.day != asked.today() {
                // It was the same then, but for another reason.
                page.picks.iter_mut().for_each(|pick| pick.why.clear());
            }
            if table.last.situation != situation {
                store.shown(&situation, asked).await?;
            }
            return Ok(page.picks);
        }
        self.find(asked, situation);
        Ok(table.until_chosen())
    }

    /// Has the assistant choose in the background. Its choice is there the next time somebody looks.
    fn find(&self, asked: &Asked, situation: String) {
        if !(self.0.setup.has_ai)() {
            return;
        }
        let Some(turn) = self.turn(asked.user, situation) else { return };
        let (this, asked) = (self.clone(), asked.clone());
        tokio::spawn(async move {
            match this.ask(&asked, &turn.1).await {
                Ok(true) => this.done(&turn),
                Ok(false) => {}
                Err(error) => tracing::warn!("The assistant could not arrange a Home page: {error:#}"),
            }
        });
    }

    /// Whether there is a choice now, or none is needed any more.
    async fn ask(&self, asked: &Asked, situation: &str) -> Result<bool> {
        let store = self.store(asked.user).await?;
        match store.times(asked.today()).await? {
            0 => {}
            MOST_CHOICES.. => return Ok(false),
            _ => tokio::time::sleep(SETTLED).await,
        }
        let table = self.table(&store, asked).await?;
        if Self::situation(asked, &table) != situation {
            return Ok(true);
        }
        let part = Part::of(asked.zone.to_datetime(asked.now).time());
        let habits = ask::habits(&table, &store.habits(part).await?);
        let facts = ask::facts(&table, asked, &habits);
        let Some(answer) = (self.0.setup.ask)(asked.user, asked.person, ask::QUESTION, facts).await else {
            return Ok(false);
        };
        let Some(picks) = ask::read(&table, &answer) else {
            tracing::info!("The assistant chose nothing for a Home page that is there");
            return Ok(false);
        };
        store.keep_page(situation, &picks, &table.offers, asked).await?;
        Ok(true)
    }

    /// Takes a question to a model, unless it has it already or had no answer a while ago.
    fn turn(&self, user: Uuid, situation: String) -> Option<(Uuid, String)> {
        let mut asked = self.0.asked.lock();
        asked.retain(|_, at| at.elapsed() < TRY_AGAIN);
        let turn = (user, situation);
        if asked.contains_key(&turn) {
            return None;
        }
        asked.insert(turn.clone(), Instant::now());
        Some(turn)
    }

    fn done(&self, turn: &(Uuid, String)) {
        self.0.asked.lock().remove(turn);
    }

    /// Takes over whether somebody always or never wants to see something. Answers with what they wanted before.
    pub async fn want(&self, user: Uuid, new: &HomeWish) -> Result<Wish> {
        self.store(user).await?.want(new).await
    }

    /// Whether Home follows what is going on. When it stops, it stays as it is at that moment.
    pub async fn set_automatic(&self, asked: &Asked, automatic: bool) -> Result<()> {
        let store = self.store(asked.user).await?;
        if automatic {
            return store.keep(None).await;
        }
        let table = self.table(&store, asked).await?;
        let (things, _) = table.settle(&self.choice(&store, asked, &table).await?);
        // What is urgent comes and goes by itself.
        let picks = things.into_iter().filter(|placed| !placed.urgent);
        let key = |thing: &HomeThing| {
            table.offers.iter().find(|offer| offer.thing == *thing).map_or_else(String::new, Offer::key)
        };
        let kept = |placed: HomePlaced| Pick {
            key: key(&placed.thing),
            size: placed.size,
            why: String::new(),
            by: ChosenBy::Person,
        };
        let picks: Vec<Pick> = picks.map(kept).collect();
        store.keep(Some(&picks)).await
    }

    /// Somebody opened something, which tells what is of use to them at this time of the day.
    pub async fn opened(&self, asked: &Asked, thing: &HomeThing) -> Result<()> {
        let part = Part::of(asked.zone.to_datetime(asked.now).time());
        self.store(asked.user).await?.opened(thing, part, asked.today()).await
    }

    /// Remembers where somebody looked, for [`Self::work`].
    pub async fn looked(&self, asked: &Asked) -> Result<()> {
        let store = self.store(asked.user).await?;
        let is_noted = store.look().await?.is_some_and(|look| {
            asked.now.duration_since(look.at) < NOTED && Some(look.time_zone.as_str()) == asked.zone.iana_name()
        });
        if is_noted { Ok(()) } else { store.looked(asked).await }
    }

    /// Makes the choice for each part of the day shortly before it begins, for everybody who has looked lately. Never
    /// ends. Takes the account and the person of everybody with something private.
    pub async fn work(self) {
        let mut rounds = tokio::time::interval(ROUND);
        rounds.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            rounds.tick().await;
            if !(self.0.setup.has_ai)() {
                continue;
            }
            // People come and go while the hub runs.
            let everybody = self.0.setup.vault.owners().await.unwrap_or_else(|error| {
                tracing::warn!("Nobody's Home page could be prepared: {error}");
                Vec::new()
            });
            for (user, person) in everybody {
                if let Err(error) = self.prepare(user, person).await {
                    tracing::warn!("A Home page could not be prepared: {error:#}");
                }
            }
        }
    }

    async fn prepare(&self, user: Uuid, person: Uuid) -> Result<()> {
        // Whoever has no database of their own has not looked at Home either.
        if !self.0.setup.private_homes.is_there(user).await? {
            return Ok(());
        }
        let store = self.store(user).await?;
        let now = Timestamp::now();
        let Some(look) = store.look().await? else { return Ok(()) };
        let zone = TimeZone::get(&look.time_zone).unwrap_or(TimeZone::UTC);
        let soon = now + AHEAD;
        let part = |moment: Timestamp| Part::of(zone.to_datetime(moment).time());
        if look.kept.is_some() || now.duration_since(look.at) > GONE || part(now) == part(soon) {
            return Ok(());
        }
        let asked = Asked { user, person, now: soon, zone, clock_24: look.clock_24 };
        let table = self.table(&store, &asked).await?;
        self.choice(&store, &asked, &table).await.map(drop)
    }
}
