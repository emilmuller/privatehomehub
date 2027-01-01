//! Which things are on Home, in which order and how large: by plain rules, or as the assistant said.

use std::collections::HashMap;

use hub_protocol::{
    front::{ChosenBy, HomeKind, HomeOther, HomePlaced, HomeSize, HomeThing, Wish},
    notices::Thing,
};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use crate::offer::{Offer, Worth, key, kind_name};

/// So many panes stand beside each other at most. More is no longer a page that somebody takes in at a glance.
pub const MOST: usize = 4;
/// So many rows a pane with things to do has room for.
const TO_DO: usize = 3;

/// Whether somebody can do something about it. All of those share one widget, one below the other.
fn is_to_do(thing: &HomeThing) -> bool {
    thing.kind == HomeKind::Notice
}

/// How many panes these take. The summary of the day has none, because it is the headline.
pub(crate) fn panes<'a>(things: impl Iterator<Item = &'a HomeThing>) -> usize {
    let (to_do, others): (Vec<_>, Vec<_>) =
        things.filter(|thing| thing.kind != HomeKind::Day).partition(|thing| is_to_do(thing));
    others.len() + to_do.len().min(1)
}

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
    let is_behind = |name: &str| offers.iter().any(|offer| offer.is_behind() && key(&offer.thing) == name);
    let behind = wishes.iter().filter(|(name, (wish, _))| wish.show == Some(true) && is_behind(name));
    let mut behind: Vec<(Timestamp, String)> = behind.map(|(name, (_, at))| (*at, name.clone())).collect();
    behind.sort_unstable();
    behind.pop();
    for (_, name) in behind {
        wishes.entry(name).and_modify(|(wish, _)| wish.show = None);
    }
    let wishes = wishes.into_iter().map(|(name, (wish, _))| (name, wish));
    wishes.filter(|(_, wish)| !wish.is_empty()).collect()
}

/// Leaves out what is only for people who have asked for it.
pub fn leave_out_unwanted(offers: &mut Vec<Offer>, wishes: &HashMap<String, Wish>) {
    let is_wanted = |offer: &Offer| wishes.get(&key(&offer.thing)).is_some_and(|wish| wish.show == Some(true));
    offers.retain(|offer| !offer.is_only_wanted || is_wanted(offer));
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
    /// What somebody always or never wants to see, by the name of the thing. See [`decided`].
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
        offers.sort_by_key(|offer| (worth(offer), before(offer)));
        let enough = offers.iter().filter(|offer| offer.worth > Worth::Little).count() >= 3;
        offers.retain(|offer| !enough || offer.worth > Worth::Little);
        while panes(offers.iter().map(|offer| &offer.thing)) > MOST {
            offers.pop();
        }
        let mut picks: Vec<Pick> = offers.iter().map(|offer| Pick::by_rules(offer, offer.sizes[0])).collect();
        picks.extend(self.background(&[]).map(|offer| Pick::by_rules(offer, HomeSize::Background)));
        picks
    }

    /// What belongs behind everything else, of all that has no place yet. What was there stays, if it is worth the same.
    fn background(&self, placed: &[HomePlaced]) -> Option<&Offer> {
        let before = |offer: &Offer| self.last.picks.iter().any(|pick| pick.key == offer.key() && pick.is_behind());
        let is_free = |offer: &&Offer| placed.iter().all(|placed| placed.thing != offer.thing);
        let offers = self.offers.iter().filter(|offer| offer.is_behind() && self.wish(offer).show != Some(false));
        let offers = offers.filter(is_free);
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
        picks.sort_by_key(Pick::is_behind);
        picks
    }

    /// Puts together what is on Home. Whoever chose it can only choose what there is, in a size that it has. What
    /// somebody said about it counts more, and what is urgent is always there.
    pub fn settle(&self, picks: &[Pick]) -> (Vec<HomePlaced>, Vec<HomeOther>) {
        let mut left: Vec<&Offer> = self.offers.iter().collect();
        let mut placed: Vec<HomePlaced> = Vec::new();
        let place = |offer: &Offer, size: Option<HomeSize>, why: &str, by: ChosenBy| {
            let size = size.filter(|size| offer.sizes.contains(size));
            // The widgets of the app also have sizes that nobody would choose for them.
            let size = self.wish(offer).size.filter(|_| !offer.is_behind()).or(size);
            HomePlaced {
                thing: offer.thing.clone(),
                name: offer.name.clone(),
                size: size.unwrap_or(offer.sizes[0]),
                why: if why.is_empty() { offer.why.clone() } else { why.into() },
                by,
                urgent: offer.worth >= Worth::Urgent,
                wish: self.wish(offer),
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

        // Where something to do is anyway, there is room for what comes after it.
        if let Some(last) = placed.iter().rposition(|placed| is_to_do(&placed.thing)) {
            let there = placed.iter().filter(|placed| is_to_do(&placed.thing)).count();
            let is_open = |offer: &&Offer| {
                let is_there = placed.iter().any(|placed| placed.thing == offer.thing);
                is_to_do(&offer.thing) && !is_there && offer.worth > Worth::Little && offer.worth < Worth::Danger
            };
            let more = self.offers.iter().filter(is_open).filter(|offer| self.wish(offer).show != Some(false));
            let more = more.take(TO_DO.saturating_sub(there));
            let more: Vec<_> = more.map(|offer| place(offer, None, "", ChosenBy::Rules)).collect();
            placed.splice(last + 1..last + 1, more);
        }

        let (behind, mut front): (Vec<_>, Vec<_>) =
            placed.into_iter().partition(|placed| placed.size == HomeSize::Background);
        while panes(front.iter().map(|placed| &placed.thing)) > MOST {
            // The last one that nobody asked for. One of several in a pane would leave no more room.
            let is_spare = |placed: &HomePlaced| !placed.urgent && placed.wish.show != Some(true);
            let is_alone = |placed: &HomePlaced| is_spare(placed) && !is_to_do(&placed.thing);
            let spare = front.iter().rposition(is_alone).or_else(|| front.iter().rposition(is_spare));
            let Some(spare) = spare else { break };
            front.remove(spare);
        }
        // Only one can be behind the others. What somebody asked for counts more.
        let asked_for = behind.iter().position(|placed| placed.wish.show == Some(true)).unwrap_or(0);
        let behind = behind.into_iter().nth(asked_for);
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
                _ if offer.is_told => "Something else already says it",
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

/// Where something goes that has to be seen first.
fn after_the_day(first: Option<&str>) -> usize {
    usize::from(first == Some(kind_name(HomeKind::Day)))
}
