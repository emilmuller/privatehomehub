//! Which things are on Home, in which order and how large: by plain rules, or as the assistant or somebody said.

use std::collections::HashMap;

use hub_protocol::{
    front::{ChosenBy, HomeKind, HomeOther, HomePlaced, HomeSize, Wish},
    notices::Thing,
};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use crate::offer::{Offer, Worth, key, kind_name};

/// More than this is no longer a page that somebody takes in at a glance.
pub const MOST: usize = 6;
/// So many with more to read than two lines, in front of a picture. The others have their place under them.
const MOST_MEDIUM: usize = 2;

/// One thing that was chosen for Home.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Pick {
    /// [`Offer::key`]
    pub key: String,
    pub size: HomeSize,
    /// Empty when there is no better reason than the one of the thing itself.
    #[serde(default)]
    pub why: String,
    pub by: ChosenBy,
}

/// What was on Home the last time, and what everything there was to show was worth then.
#[derive(Debug, Default)]
pub struct Last {
    /// Which one it was chosen for.
    pub situation: String,
    pub picks: Vec<Pick>,
    pub worth: HashMap<String, Worth>,
    /// From the same part of the same day, so it still fits.
    pub is_now: bool,
}

impl Pick {
    fn by_rules(offer: &Offer, size: HomeSize) -> Self {
        Self { key: offer.key(), size, why: String::new(), by: ChosenBy::Rules }
    }

    fn is_behind(&self) -> bool {
        self.size == HomeSize::Background
    }
}

/// What somebody wants of each thing right now. `wishes` is what they said about Home, and when. They can choose something
/// for Home elsewhere, too, and whatever they decided last counts.
pub fn decided(offers: &[Offer], mut wishes: HashMap<String, (Wish, Timestamp)>) -> HashMap<String, Wish> {
    for offer in offers {
        let Some(chosen_at) = offer.chosen_at else { continue };
        let (wish, at) = wishes.entry(key(&offer.thing)).or_insert((Wish::default(), Timestamp::MIN));
        if chosen_at > *at {
            (wish.show, *at) = (Some(true), chosen_at);
        }
    }
    // Only one can be behind the others, so a new one takes the place of the one before.
    let is_behind = |name: &str, wish: &Wish| {
        let offer = offers.iter().find(|offer| key(&offer.thing) == name);
        offer.is_some_and(|offer| wish.size.unwrap_or(offer.sizes[0]) == HomeSize::Background)
    };
    let behind = wishes.iter().filter(|(name, (wish, _))| wish.show == Some(true) && is_behind(name, wish));
    let mut behind: Vec<(Timestamp, String)> = behind.map(|(name, (_, at))| (*at, name.clone())).collect();
    behind.sort_unstable();
    behind.pop();
    for (_, name) in behind {
        wishes.entry(name).and_modify(|(wish, _)| wish.show = None);
    }
    let wishes = wishes.into_iter().map(|(name, (wish, _))| (name, wish));
    wishes.filter(|(_, wish)| !wish.is_empty()).collect()
}

/// What another offer says already is not worth another look, unless it matters. The summary of the day is read first, and
/// after that what is worth the most.
pub fn say_once(offers: &mut [Offer], wishes: &HashMap<String, Wish>) {
    let is_hidden = |offer: &Offer| wishes.get(&key(&offer.thing)).is_some_and(|wish| wish.show == Some(false));
    let mut order: Vec<usize> = (0..offers.len()).filter(|index| !is_hidden(&offers[*index])).collect();
    let rank = |offer: &Offer| (offer.thing.kind != HomeKind::Day, std::cmp::Reverse(offer.worth));
    order.sort_by_key(|index| rank(&offers[*index]));
    let mut told: Vec<Thing> = Vec::new();
    // Without an id it is about all of them, such as the weather, and any word about it is enough.
    let is_same = |told: &Thing, thing: &Thing| match thing.id.is_empty() {
        true => told.kind == thing.kind,
        false => told.is_same(thing),
    };
    for index in order {
        let offer = &mut offers[index];
        let is_told = |thing: &Thing| told.iter().any(|told| is_same(told, thing));
        if offer.worth < Worth::Matters && !offer.tells.is_empty() && offer.tells.iter().all(is_told) {
            (offer.worth, offer.is_told) = (Worth::Little, true);
        }
        told.extend(offer.tells.iter().cloned());
    }
}

/// Everything that a choice depends on.
pub struct Table {
    pub offers: Vec<Offer>,
    /// What somebody decided by hand, by the name of the thing. See [`decided`].
    pub wishes: HashMap<String, Wish>,
    /// So that nothing moves without a reason.
    pub last: Last,
}

impl Table {
    pub fn wish(&self, offer: &Offer) -> Wish {
        self.wishes.get(&key(&offer.thing)).copied().unwrap_or_default()
    }

    /// The choice without a model. What matters most comes first, and what is there already stays where it is.
    pub fn by_rules(&self) -> Vec<Pick> {
        let before =
            |offer: &Offer| self.last.picks.iter().position(|pick| pick.key == offer.key()).unwrap_or(usize::MAX);
        // What is dangerous has its place already, see `settle`.
        let is_wanted = |offer: &&Offer| self.wish(offer).show != Some(false) && offer.worth < Worth::Danger;
        let mut offers: Vec<&Offer> = self.offers.iter().filter(|offer| !offer.is_behind()).filter(is_wanted).collect();
        // The day itself is what people begin with. What cannot wait stands right beside it.
        let worth = |offer: &Offer| match offer.worth {
            _ if offer.thing.kind == HomeKind::Day => 0,
            Worth::Danger | Worth::Urgent => 1,
            Worth::Matters => 2,
            Worth::Useful => 3,
            Worth::Usual => 4,
            Worth::Little => 5,
        };
        offers.sort_by_key(|offer| (is_across(&offer.key(), offer.sizes[0]), worth(offer), before(offer)));
        let enough = offers.iter().filter(|offer| offer.worth > Worth::Little).count() >= 3;
        let behind = self.background(&[]);
        // Without a picture there is room for more to read.
        let (usual, most_medium) = match behind {
            Some(_) => (None, MOST_MEDIUM),
            None => (Some(HomeSize::Medium), MOST),
        };
        let mut medium = 0;
        let mut picks: Vec<Pick> = Vec::new();
        for offer in offers.into_iter().filter(|offer| !enough || offer.worth > Worth::Little).take(MOST) {
            let mut size = offer.sizes[0];
            if size == HomeSize::Small {
                size = usual.filter(|usual| offer.sizes.contains(usual)).unwrap_or(size);
            }
            if size == HomeSize::Medium {
                medium += 1;
                if medium > most_medium && offer.sizes.contains(&HomeSize::Small) {
                    size = HomeSize::Small;
                }
            }
            picks.push(Pick::by_rules(offer, size));
        }
        picks.extend(behind.map(|offer| Pick::by_rules(offer, HomeSize::Background)));
        picks
    }

    /// What belongs behind everything else, of all that has no place yet. What was there stays, if it is worth the same.
    fn background(&self, placed: &[HomePlaced]) -> Option<&Offer> {
        let before = |offer: &Offer| self.last.picks.iter().any(|pick| pick.key == offer.key() && pick.is_behind());
        let is_free = |offer: &&Offer| placed.iter().all(|placed| placed.thing != offer.thing);
        let offers = self.offers.iter().filter(|offer| offer.is_behind() && self.wish(offer).show != Some(false));
        let size = |offer: &Offer| self.wish(offer).size.unwrap_or(HomeSize::Background);
        let offers = offers.filter(is_free).filter(|offer| size(offer) == HomeSize::Background);
        offers.min_by_key(|offer| (std::cmp::Reverse(offer.worth), !before(offer)))
    }

    /// Stands in for a choice that is not there yet. Whatever was there stays, and only what is news comes to it.
    pub fn until_chosen(&self) -> Vec<Pick> {
        if !self.last.is_now {
            return self.by_rules();
        }
        let is_news = |offer: &&Offer| self.last.worth.get(&offer.key()).is_none_or(|worth| offer.worth > *worth);
        let is_there = |offer: &&Offer| self.last.picks.iter().any(|pick| pick.key == offer.key());
        let is_open = |offer: &&Offer| offer.worth > Worth::Usual && offer.worth < Worth::Danger;
        let news = self.offers.iter().filter(is_open).filter(|offer| !offer.is_behind());
        let news = news.filter(is_news).filter(|offer| !is_there(offer));
        let (first, last): (Vec<&Offer>, Vec<&Offer>) = news.partition(|offer| offer.worth > Worth::Useful);
        let kept = self.last.picks.iter().map(|pick| {
            let offer = self.offers.iter().find(|offer| offer.key() == pick.key);
            // It was there for a reason that may not be true any more.
            let is_same = offer.is_some_and(|offer| self.last.worth.get(&pick.key) == Some(&offer.worth));
            let why = if is_same { pick.why.clone() } else { String::new() };
            Pick { why, ..pick.clone() }
        });
        let news = |offer: &Offer| Pick::by_rules(offer, offer.sizes[0]);
        let mut picks: Vec<Pick> = kept.collect();
        let at = after_the_day(picks.first().map(|pick| pick.key.as_str()));
        picks.splice(at..at, first.into_iter().map(news));
        picks.extend(last.into_iter().map(news));
        picks
    }

    /// Takes back what a new choice changes for no reason. What was there a while ago and is worth the same keeps its size,
    /// and those stay in the same order. The same goes for what is behind them.
    pub fn steady(&self, mut picks: Vec<Pick>) -> Vec<Pick> {
        let is_same = |key: &str| {
            let offer = self.offers.iter().find(|offer| offer.key() == key);
            let offer = offer.filter(|offer| self.wish(offer).show != Some(false));
            offer.is_some_and(|offer| self.last.worth.get(key) == Some(&offer.worth))
        };
        let last: Vec<&Pick> = self.last.picks.iter().filter(|pick| self.last.is_now && is_same(&pick.key)).collect();
        let before = |pick: &Pick| last.iter().position(|last| last.key == pick.key && !last.is_behind());
        if let Some(behind) = last.iter().find(|pick| pick.is_behind()) {
            match picks.iter_mut().find(|pick| pick.is_behind()) {
                Some(pick) if pick.key == behind.key => {}
                Some(pick) => *pick = (*behind).clone(),
                None => picks.push((*behind).clone()),
            }
        }
        let places: Vec<usize> =
            (0..picks.len()).filter(|at| !picks[*at].is_behind() && before(&picks[*at]).is_some()).collect();
        let mut known: Vec<Pick> = places.iter().map(|at| picks[*at].clone()).collect();
        known.sort_by_key(before);
        for (at, mut pick) in places.into_iter().zip(known) {
            pick.size = before(&pick).map_or(pick.size, |before| last[before].size);
            picks[at] = pick;
        }
        picks.sort_by_key(|pick| (pick.is_behind(), is_across(&pick.key, pick.size)));
        picks
    }

    /// Puts together what is on Home. Whoever chose it can only choose what there is, in a size that it has. What
    /// somebody decided by hand counts more, and what is urgent is always there.
    pub fn settle(&self, picks: &[Pick]) -> (Vec<HomePlaced>, Vec<HomeOther>) {
        let mut left: Vec<&Offer> = self.offers.iter().collect();
        let mut placed: Vec<HomePlaced> = Vec::new();
        let place = |offer: &Offer, size: Option<HomeSize>, why: &str, by: ChosenBy| {
            let wish = self.wish(offer);
            let size = [wish.size, size].into_iter().flatten().find(|size| offer.sizes.contains(size));
            HomePlaced {
                thing: offer.thing.clone(),
                name: offer.name.clone(),
                size: size.unwrap_or(offer.sizes[0]),
                sizes: offer.sizes.to_vec(),
                why: if why.is_empty() { offer.why.clone() } else { why.into() },
                by,
                urgent: offer.worth >= Worth::Urgent,
                wish,
            }
        };
        let dangers: Vec<&Offer> = left.extract_if(.., |offer| offer.worth == Worth::Danger).collect();
        for pick in picks {
            let Some(at) = left.iter().position(|offer| offer.key() == pick.key) else { continue };
            if self.wish(left[at]).show == Some(false) {
                continue;
            }
            let offer = left.remove(at);
            let by = if self.wish(offer).show == Some(true) { ChosenBy::Person } else { pick.by };
            placed.push(place(offer, Some(pick.size), &pick.why, by));
        }
        // Whatever is urgent goes first. Nobody can say of it that they never want to see it.
        let is_missing = |offer: &&Offer| offer.worth == Worth::Urgent || self.wish(offer).show == Some(true);
        let mut first = after_the_day(placed.first().map(|placed| kind_name(placed.thing.kind)));
        for offer in left.into_iter().filter(is_missing) {
            if offer.worth == Worth::Urgent {
                placed.insert(first, place(offer, None, "", ChosenBy::Rules));
                first += 1;
            } else {
                placed.push(place(offer, None, "", ChosenBy::Person));
            }
        }

        let (behind, mut front): (Vec<_>, Vec<_>) =
            placed.into_iter().partition(|placed| placed.size == HomeSize::Background);
        let mut many = front.len();
        while many > MOST {
            // The last one that nobody asked for.
            let spare = front.iter().rposition(|placed| !placed.urgent && placed.wish.show != Some(true));
            let Some(spare) = spare else { break };
            front.remove(spare);
            many -= 1;
        }
        let mut by_hand: Vec<HomePlaced> = front.extract_if(.., |placed| placed.wish.place.is_some()).collect();
        by_hand.sort_by_key(|placed| placed.wish.place);
        for placed in by_hand {
            let at = placed.wish.place.map_or(front.len(), |place| place as usize).min(front.len());
            front.insert(at, placed);
        }
        // Only one can be behind the others. What somebody chose by hand counts more.
        let by_hand = behind.iter().position(|placed| placed.wish.show == Some(true)).unwrap_or(0);
        let behind = behind.into_iter().nth(by_hand);
        // Nobody can choose that there is none. Whoever wants a plain page hides what is there.
        let background = || Some(place(self.background(&front)?, Some(HomeSize::Background), "", ChosenBy::Rules));
        let behind = behind.or_else(background);
        front.extend(behind);
        front.splice(0..0, dangers.into_iter().map(|offer| place(offer, None, "", ChosenBy::Rules)));

        // Also what was chosen but had no room.
        let others = self.offers.iter().filter(|offer| front.iter().all(|placed| placed.thing != offer.thing));
        let has_background = front.iter().any(|placed| placed.size == HomeSize::Background);
        let others = others.map(|offer| HomeOther {
            thing: offer.thing.clone(),
            name: offer.name.clone(),
            why: match offer.worth {
                _ if self.wish(offer).show == Some(false) => "You chose to never show it",
                _ if offer.is_behind() && has_background => "Something else is in the background",
                _ if offer.is_told => "Something else on Home already says it",
                Worth::Little => "There's little to see in it right now",
                _ => "Other things matter more right now",
            }
            .into(),
            passing: offer.sort.is_some(),
            wish: self.wish(offer),
        });
        let others = others.collect();
        (front, others)
    }
}

/// Whether something takes the whole width. It comes last, because it would part what is above it from what is below. Only
/// the day begins the page.
fn is_across(key: &str, size: HomeSize) -> bool {
    size == HomeSize::Large && key != kind_name(HomeKind::Day)
}

/// Where something goes that has to be seen first.
fn after_the_day(first: Option<&str>) -> usize {
    usize::from(first == Some(kind_name(HomeKind::Day)))
}
