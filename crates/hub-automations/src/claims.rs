//! Who decides about a state of a device when several rules want to.
//!
//! A `keep` in a file wants something, wants nothing right now, or can't tell because a sensor doesn't answer. The first
//! one with a wish decides, in the order of the files and of the lines in them. The device is only told when the result is
//! another one than before, also when the program starts again. A rule can have a higher or lower [`Priority`], which
//! comes before this order.
//!
//! What somebody sets by hand comes before all of them, as long as they want something else. It ends when they want the
//! same or nothing any more, and after a time that the app shows, see [`Until`]. What another rule does once holds in the
//! same way, unless one with high priority wants something else.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    time::{Duration, Instant},
};

use hub_house_line::Row;
use hub_protocol::house::Command;
use serde::{Deserialize, Serialize};

/// Sensors drop out for a moment now and then, and after a start none of them has said anything yet. A lamp must not turn
/// off and on again because of that, so a wish stays for this long after nobody knows any more.
const PATIENCE: Duration = Duration::from_secs(180);
/// A heater that is off for no reason is a nuisance too, and after a start some sensors need minutes.
const PATIENCE_IF_FAIL_SAFE: Duration = Duration::from_secs(900);
const LONGEST_SLEEP: Duration = Duration::from_secs(600);

/// A state of a part of a device, such as whether a lamp is on.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub(crate) struct Place {
    pub row: String,
    pub state: String,
}

/// Which `keep` it is: the group that runs it, and its number there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct ClaimId {
    pub group: u64,
    pub number: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Wish {
    Unknown,
    Nothing,
    Wants(Command),
}

/// What a command changes about a device. Several can change the same.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Aspect {
    Power,
    /// How bright, how fast or how far open.
    Level,
    Target,
    Mode,
    Warmth,
    Color,
}

impl Aspect {
    /// How a lamp looks while it's on.
    pub fn is_look(self) -> bool {
        matches!(self, Self::Level | Self::Warmth | Self::Color)
    }

    pub const ALL: [Self; 6] = [Self::Power, Self::Level, Self::Target, Self::Mode, Self::Warmth, Self::Color];

    pub fn of(command: &Command) -> Option<Self> {
        Some(match command.name.as_str() {
            "on" | "off" => Self::Power,
            "level" | "open" | "close" | "stop" => Self::Level,
            "target" => Self::Target,
            "mode" => Self::Mode,
            "warmth" => Self::Warmth,
            "color" => Self::Color,
            _ => return None,
        })
    }

    /// How a device is now, as the command that makes it so. Colors are left out: lamps round them, each in its own way.
    pub fn now(self, row: &Row) -> Option<Command> {
        match self {
            Self::Power => row.is_on.map(|is_on| Command::new(if is_on { "on" } else { "off" })),
            Self::Level => row.level.map(|level| Command::to("level", level)),
            Self::Target => row.target.map(|target| Command::to("target", target)),
            Self::Mode => row.mode.as_deref().map(|mode| Command::to("mode", mode)),
            Self::Warmth | Self::Color => None,
        }
    }

    /// Has one be like the other in this.
    pub fn copy(self, from: &Row, to: &mut Row) {
        match self {
            Self::Power => to.is_on = from.is_on,
            Self::Level => to.level = from.level,
            Self::Target => to.target = from.target,
            Self::Mode => to.mode.clone_from(&from.mode),
            Self::Warmth => to.details.warmth = from.details.warmth,
            Self::Color => to.details.color.clone_from(&from.details.color),
        }
    }
}

/// Whether two commands leave the device the same way.
pub(crate) fn are_same(one: &Command, other: &Command) -> bool {
    let share = |command: &Command| match command.name.as_str() {
        "open" => Some(100.),
        "close" => Some(0.),
        "level" => command.to.as_f64(),
        _ => None,
    };
    match (share(one), share(other)) {
        // Devices count from 0 to 254.
        (Some(one), Some(other)) => (one - other).abs() < 1.,
        _ if one.name != other.name => false,
        _ => match (one.to.as_f64(), other.to.as_f64()) {
            (Some(one), Some(other)) => (one - other).abs() < 0.05,
            _ => one.to == other.to,
        },
    }
}

/// How long something stays that somebody set by hand, while the rules want something else.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Until {
    /// The rules want something new.
    Change,
    /// This moment, in milliseconds since 1970. What the rules want counts from then on.
    Time(i64),
}

/// What a rule says about that, instead of what is usual for the device.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(untagged)]
pub(crate) enum HowLong {
    /// So many milliseconds.
    For(i64),
    /// Until a time of the day such as `04:00`, or `next change`.
    Until(String),
}

/// Something that somebody set by hand, or a rule did once, although the rules want something else.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Hand {
    #[serde(flatten)]
    place: Place,
    command: Command,
    until: Until,
    /// The file of the rule that did it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    by: Option<String>,
    /// Unknown after a start.
    #[serde(skip)]
    since: Option<Instant>,
}

/// A device that is set by hand, for the app.
#[derive(Debug, Clone, PartialEq)]
pub struct ByHand {
    /// In milliseconds since 1970. Without it, until the rules want something new.
    pub until: Option<i64>,
    /// The file with the rule that wants something else, and what.
    pub file: String,
    pub wants: Command,
    /// The file that did this, if it wasn't a person.
    pub by: Option<String>,
}

/// What a rule says about itself, before the order of the files counts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Priority {
    /// It also comes before what other rules do once.
    High,
    #[default]
    Normal,
    Low,
}

/// Which rule it is, for whoever wants to know.
#[derive(Debug, Clone, Default)]
pub(crate) struct Of {
    pub file: String,
    pub at: Option<String>,
    pub by_hand: Option<HowLong>,
    pub priority: Priority,
    /// The device goes off when nobody knows what it should do, and doesn't stay on without the hub.
    pub is_fail_safe: bool,
    /// The row of the appliance that the rule is about, if this is a part of one.
    pub appliance: Option<String>,
}

impl Of {
    fn patience(&self) -> Duration {
        if self.is_fail_safe { PATIENCE_IF_FAIL_SAFE } else { PATIENCE }
    }
}

/// A device that doesn't stay on without the hub.
pub(crate) struct FailSafe {
    pub place: Place,
    /// The file that says so.
    pub file: String,
    /// The rules don't want it to be off, or somebody has turned it on by hand.
    pub may_be_on: bool,
}

#[derive(Debug)]
struct Claim {
    id: ClaimId,
    /// How important it is, where its file stands among the others, and where it stands in there.
    order: (Priority, usize, u64),
    of: Of,
    wish: Wish,
    /// Since when nobody knows.
    unknown_since: Option<Instant>,
}

/// The rule that decides, if one of them wants something.
fn decides(claims: &[Claim]) -> Option<(&Claim, &Command)> {
    // Nobody knows yet whether the first one wants something, so it may still decide.
    let is_open = |claim: &Claim| claim.wish == Wish::Unknown && claim.unknown_since.is_some();
    let first = claims.iter().find(|claim| is_open(claim) || matches!(claim.wish, Wish::Wants(_)))?;
    match &first.wish {
        Wish::Wants(command) => Some((first, command)),
        _ => None,
    }
}

/// Something that a device should be told.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ToTell {
    pub place: Place,
    pub command: Command,
    pub file: String,
    pub at: Option<String>,
    /// See [`Of::appliance`].
    pub appliance: Option<String>,
}

impl ToTell {
    fn new(place: Place, claim: &Claim, command: &Command) -> Self {
        let Of { file, at, appliance, .. } = claim.of.clone();
        Self { place, command: command.clone(), file, at, appliance }
    }
}

#[derive(Default)]
pub(crate) struct Claims {
    by_place: BTreeMap<Place, Vec<Claim>>,
    /// Where each one is. That of an appliance is at each of its parts.
    places: HashMap<ClaimId, BTreeSet<Place>>,
    /// What the result was the last time. It is saved, so a start changes nothing.
    last: BTreeMap<Place, Command>,
    /// Where something may be different.
    touched: BTreeSet<Place>,
    /// What a device should still be told, because it wasn't there.
    owed: BTreeSet<Place>,
    /// The rows that don't know any more what they were told, until the next time that everything is settled.
    anew: BTreeSet<String>,
    /// The rows that have come back, with the states that the rules have decided about since.
    back: BTreeMap<String, BTreeSet<String>>,
    unchanged: Vec<Unchanged>,
    hands: BTreeMap<Place, Hand>,
}

/// What the rules want of a device that has just come back is the same as before. It may be different by now.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Unchanged {
    pub place: Place,
    pub command: Command,
    pub is_fail_safe: bool,
}

/// What has changed in what has to be saved.
pub(crate) type ToSave = (Place, Option<Command>);

impl Claims {
    /// Begins with what the result was before the program ended, and what was set by hand.
    pub fn new(last: impl IntoIterator<Item = (Place, Command)>, hands: Vec<Hand>) -> Self {
        let hands = hands.into_iter().map(|hand| (hand.place.clone(), hand)).collect();
        Self { last: last.into_iter().collect(), hands, ..Self::default() }
    }

    pub fn set(&mut self, id: ClaimId, order: (usize, u64), of: Of, place: Place, wish: Wish, now: Instant) {
        self.touched.insert(place.clone());
        self.places.entry(id).or_default().insert(place.clone());
        if self.anew.contains(&place.row) {
            self.owed.insert(place.clone());
        }
        let claims = self.by_place.entry(place).or_default();
        let unknown_since = (wish == Wish::Unknown).then_some(now);
        match claims.iter_mut().find(|claim| claim.id == id) {
            // What it wanted before counts for a while.
            Some(claim) if wish == Wish::Unknown => claim.unknown_since = claim.unknown_since.or(unknown_since),
            Some(claim) => (claim.wish, claim.unknown_since) = (wish, None),
            None => {
                let order = (of.priority, order.0, order.1);
                let claim = Claim { id, order, of, wish, unknown_since };
                let index = claims.partition_point(|other| other.order < order);
                claims.insert(index, claim);
            }
        }
    }

    pub fn let_go(&mut self, id: ClaimId) {
        self.stay_only(id, |_| false);
    }

    /// It has nothing to do any more with the other places.
    pub fn stay_only(&mut self, id: ClaimId, stays: impl Fn(&Place) -> bool) {
        let Some(places) = self.places.get_mut(&id) else { return };
        let over: Vec<Place> = places.extract_if(.., |place| !stays(place)).collect();
        if places.is_empty() {
            self.places.remove(&id);
        }
        for place in over {
            if let Some(claims) = self.by_place.get_mut(&place) {
                claims.retain(|claim| claim.id != id);
                if claims.is_empty() {
                    self.by_place.remove(&place);
                }
            }
            self.touched.insert(place);
        }
    }

    pub fn is_at(&self, id: ClaimId, place: &Place) -> bool {
        self.places.get(&id).is_some_and(|places| places.contains(place))
    }

    #[cfg(test)]
    pub fn has_none(&self) -> bool {
        self.places.is_empty() && self.by_place.is_empty() && self.touched.is_empty() && self.owed.is_empty()
    }

    /// A group has ended, together with all that it wanted.
    pub fn let_go_of(&mut self, group: u64) {
        let ids: Vec<_> = self.places.keys().filter(|id| id.group == group).copied().collect();
        ids.into_iter().for_each(|id| self.let_go(id));
    }

    /// Somebody set something by hand, or the rules of a file did that once. That is newer than what was set before. The
    /// rule that wants something else may say how long it holds. `until` also hears whether any rule there is fail-safe.
    pub fn by_hand(
        &mut self,
        row: &str,
        command: &Command,
        by: Option<&str>,
        now: Instant,
        until: impl Fn(Option<&HowLong>, bool) -> Until,
    ) {
        let Some(aspect) = Aspect::of(command) else { return };
        if by.is_some() {
            self.hands.retain(|place, hand| place.row != row || Aspect::of(&hand.command) != Some(aspect));
        }
        for (place, claims) in self.by_place.iter().filter(|(place, _)| place.row == row) {
            let Some((claim, wanted)) = decides(claims) else { continue };
            if Aspect::of(wanted) != Some(aspect) {
                continue;
            }
            self.owed.remove(place);
            if are_same(wanted, command) {
                self.hands.remove(place);
            } else {
                let is_fail_safe = claims.iter().any(|claim| claim.of.is_fail_safe);
                let (until, by) = (until(claim.of.by_hand.as_ref(), is_fail_safe), by.map(str::to_owned));
                let hand = Hand { place: place.clone(), command: command.clone(), until, by, since: Some(now) };
                self.hands.insert(place.clone(), hand);
            }
        }
    }

    /// What the rules want of a part of a device, one for each of its states.
    pub fn wanted(&self, row: &str) -> impl Iterator<Item = &Command> {
        let of_row = self.by_place.iter().filter(move |(place, _)| place.row == row);
        of_row.filter_map(|(_, claims)| decides(claims).map(|(_, command)| command))
    }

    /// Whether a rule wants something else so much that others can't even do this once.
    pub fn forbids(&self, row: &str, command: &Command) -> bool {
        let of_row = self.by_place.iter().filter(|(place, _)| place.row == row);
        of_row.filter_map(|(_, claims)| decides(claims)).any(|(claim, wanted)| {
            claim.of.priority == Priority::High
                && Aspect::of(wanted) == Aspect::of(command)
                && !are_same(wanted, command)
        })
    }

    /// The file whose rule decides instead of this one, although this one wants something too.
    pub fn instead_of(&self, id: ClaimId) -> Option<&str> {
        self.places.get(&id)?.iter().find_map(|place| {
            let claims = self.by_place.get(place)?;
            let (decides, command) = decides(claims)?;
            let own = claims.iter().find(|claim| claim.id == id)?;
            let is_other = matches!(&own.wish, Wish::Wants(wish) if decides.id != id && !are_same(wish, command));
            is_other.then_some(&*decides.of.file)
        })
    }

    /// The rules decide again.
    pub fn automatic(&mut self, row: &str) {
        self.end_hands(|hand| hand.place.row == row);
    }

    fn end_hands(&mut self, is_over: impl Fn(&Hand) -> bool) {
        let over = self.hands.extract_if(.., |_, hand| is_over(hand)).map(|(place, _)| place);
        for place in over {
            // It is told even when they want the same as before.
            self.owed.insert(place.clone());
            self.touched.insert(place);
        }
    }

    /// Where a device has turned out to be the way the rules want it after all, there is nothing to hold any more. Somebody
    /// may have used the switch while the program didn't run. It gets some time to do what it was told.
    pub fn agree(&mut self, now: Instant, device: impl Fn(&str) -> Option<(Row, Duration)>) {
        self.hands.retain(|place, hand| {
            let wanted = self.by_place.get(place).and_then(|claims| decides(claims));
            let (Some((_, wanted)), Some((row, effect))) = (wanted, device(&place.row)) else { return true };
            let is_recent = hand.since.is_some_and(|since| now - since < effect);
            let is_now = Aspect::of(wanted).and_then(|aspect| aspect.now(&row));
            is_recent || !is_now.is_some_and(|is_now| are_same(wanted, &is_now))
        });
    }

    /// These devices aren't there any more.
    pub fn gone(&mut self, is_gone: impl Fn(&str) -> bool) {
        self.hands.retain(|place, _| !is_gone(&place.row));
        self.back.retain(|row, _| !is_gone(row));
    }

    /// What to keep of it. Where no rule is any more, there is nothing to hold against.
    pub fn hands(&mut self, are_rules_there: bool) -> Vec<Hand> {
        if are_rules_there {
            self.hands.retain(|place, _| self.by_place.contains_key(place));
        }
        self.hands.values().cloned().collect()
    }

    /// The rules of a state, in the order in which they decide, with their files and what they want now.
    pub fn at(&self, place: &Place) -> impl Iterator<Item = (ClaimId, &Of, &Wish)> {
        self.by_place.get(place).into_iter().flatten().map(|claim| (claim.id, &claim.of, &claim.wish))
    }

    pub fn places_of(&self, id: ClaimId) -> impl Iterator<Item = &Place> {
        self.places.get(&id).into_iter().flatten()
    }

    /// Until which time the rules don't decide about a state, in milliseconds since 1970.
    pub fn holds_until(&self, place: &Place) -> Option<i64> {
        match self.hands.get(place)?.until {
            Until::Time(at) => Some(at),
            Until::Change => None,
        }
    }

    /// The parts of devices that are set by hand.
    pub fn shown(&self) -> BTreeMap<String, ByHand> {
        let mut shown: BTreeMap<String, ByHand> = BTreeMap::new();
        for (place, hand) in &self.hands {
            let Some((claim, wanted)) = self.by_place.get(place).and_then(|claims| decides(claims)) else { continue };
            let until = match hand.until {
                Until::Time(at) => Some(at),
                Until::Change => None,
            };
            let new =
                || ByHand { until, file: claim.of.file.clone(), wants: wanted.clone(), by: hand.by.clone() };
            // Until all of it is over.
            shown
                .entry(place.row.clone())
                .and_modify(|shown| shown.until = shown.until.zip(until).map(|(one, other)| one.max(other)))
                .or_insert_with(new);
        }
        shown
    }

    /// How this lamp should look while it's on, as far as it isn't so already and nobody has set it by hand.
    pub fn looks(&self, row: &Row) -> Vec<ToTell> {
        let of_row = self.by_place.iter().filter(|(place, _)| place.row == row.key && !self.hands.contains_key(place));
        let decided = of_row.filter_map(|(place, claims)| Some((place, decides(claims)?)));
        let is_look = |command: &Command| Aspect::of(command).is_some_and(Aspect::is_look);
        let is_so = |command: &Command| match command.name.as_str() {
            "warmth" => row.details.warmth.zip(command.to.as_f64()).is_some_and(|(is, to)| (is - to).abs() < to * 0.03),
            _ => Aspect::of(command).and_then(|aspect| aspect.now(row)).is_some_and(|now| are_same(&now, command)),
        };
        let missing = decided.filter(|(_, (_, command))| is_look(command) && !is_so(command));
        missing.map(|(place, (claim, command))| ToTell::new(place.clone(), claim, command)).collect()
    }

    pub fn fail_safe(&self) -> Vec<FailSafe> {
        let of = |(place, claims): (&Place, &Vec<Claim>)| {
            let file = claims.iter().find(|claim| claim.of.is_fail_safe)?.of.file.clone();
            let should_be_off = decides(claims).is_some_and(|(_, command)| command.name == "off");
            Some(FailSafe { place: place.clone(), file, may_be_on: !should_be_off || self.hands.contains_key(place) })
        };
        self.by_place.iter().filter_map(of).collect()
    }

    /// A device is off although it should be on, and nobody has set it by hand. It hears that again.
    pub fn is_off(&mut self, place: &Place) {
        let claims = self.by_place.get(place).map(Vec::as_slice).unwrap_or_default();
        if !self.hands.contains_key(place) && decides(claims).is_some_and(|(_, command)| command.name == "on") {
            self.owed.insert(place.clone());
            self.touched.insert(place.clone());
        }
    }

    /// A device doesn't know any more what it was told. It hears that again.
    pub fn begins_anew(&mut self, row: &str) {
        let places: Vec<_> = self.by_place.keys().filter(|place| place.row == row).cloned().collect();
        self.owed.extend(places.iter().cloned());
        self.touched.extend(places);
        // The rules about it may only come now, together with it.
        self.anew.insert(row.into());
    }

    /// A device is there again.
    pub fn is_back(&mut self, row: &str) {
        self.touched.extend(self.owed.iter().filter(|place| place.row == row).cloned());
        self.touched.extend(self.by_place.keys().filter(|place| place.row == row).cloned());
        self.back.insert(row.into(), BTreeSet::new());
    }

    /// What the last [`Self::settle`] left alone at devices that have come back.
    pub fn unchanged(&mut self) -> Vec<Unchanged> {
        std::mem::take(&mut self.unchanged)
    }

    /// The device hears again what the rules want.
    pub fn tell_again(&mut self, place: Place) {
        self.owed.insert(place.clone());
        self.touched.insert(place);
    }

    /// The device didn't do it, so it is told again when it's back.
    pub fn failed(&mut self, place: Place) {
        self.owed.insert(place);
    }

    /// When somebody has to look again, although nothing has happened. The clock is in milliseconds since 1970.
    pub fn next_look(&self, now: Instant, clock: i64) -> Option<Instant> {
        let claims = self.by_place.values().flatten();
        let patience = claims.filter_map(|claim| Some(claim.unknown_since? + claim.of.patience()));
        let hands = self.hands.values().filter_map(|hand| match hand.until {
            // Somebody may set the clock, so nobody sleeps for longer.
            Until::Time(at) => Some(now + Duration::from_millis((at - clock).max(0) as u64).min(LONGEST_SLEEP)),
            Until::Change => None,
        });
        patience.chain(hands).min()
    }

    /// Patience has an end, and so has what was set by hand. Says what goes off because nobody knows what it should do: the
    /// part of the device and the file.
    pub fn look(&mut self, now: Instant, clock: i64) -> Vec<(String, String)> {
        self.end_hands(|hand| matches!(hand.until, Until::Time(at) if at <= clock));
        let (mut go_off, off) = (Vec::new(), Wish::Wants(Command::new("off")));
        for (place, claims) in &mut self.by_place {
            for claim in claims {
                if claim.unknown_since.is_none_or(|since| since + claim.of.patience() > now) {
                    continue;
                }
                claim.unknown_since = None;
                let is_off = claim.wish == off;
                claim.wish = if claim.of.is_fail_safe { off.clone() } else { Wish::Unknown };
                if claim.of.is_fail_safe && !is_off {
                    go_off.push((place.row.clone(), claim.of.file.clone()));
                }
                self.touched.insert(place.clone());
            }
        }
        go_off
    }

    /// What to tell which device, and what to save, after one or more changes.
    pub fn settle(&mut self, is_there: impl Fn(&str) -> bool) -> (Vec<ToTell>, Vec<ToSave>) {
        let (mut tell, mut save) = (Vec::new(), Vec::new());
        self.anew.clear();
        for place in std::mem::take(&mut self.touched) {
            let claims = self.by_place.get(&place).map(Vec::as_slice).unwrap_or_default();
            let Some((claim, command)) = decides(claims) else {
                // While a sensor is gone, this isn't a new result. When it's back and says the same, nothing happens.
                let is_known = claims.iter().all(|claim| claim.wish != Wish::Unknown);
                if is_known && self.last.remove(&place).is_some() {
                    save.push((place.clone(), None));
                }
                if is_known {
                    self.owed.remove(&place);
                    self.hands.remove(&place);
                }
                continue;
            };
            let is_new = self.last.get(&place) != Some(command);
            if is_new {
                self.last.insert(place.clone(), command.clone());
                save.push((place.clone(), Some(command.clone())));
            }
            if let Some(hand) = self.hands.get(&place) {
                if !are_same(&hand.command, command) && !(is_new && hand.until == Until::Change) {
                    continue;
                }
                self.hands.remove(&place);
            }
            let is_first = self.back.get_mut(&place.row).is_some_and(|known| known.insert(place.state.clone()));
            if !is_new && !self.owed.contains(&place) {
                if is_first {
                    let (command, is_fail_safe) = (command.clone(), claim.of.is_fail_safe);
                    self.unchanged.push(Unchanged { place, command, is_fail_safe });
                }
                continue;
            }
            if is_there(&place.row) {
                self.owed.remove(&place);
                tell.push(ToTell::new(place, claim, command));
            } else {
                self.owed.insert(place);
            }
        }
        (tell, save)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lamp() -> Place {
        Place { row: "lamp/1".into(), state: "isOn".into() }
    }

    fn wants(name: &str) -> Wish {
        Wish::Wants(Command::new(name))
    }

    struct Home {
        claims: Claims,
        now: Instant,
        clock: i64,
        is_there: bool,
    }

    impl Home {
        fn new(last: Option<&str>) -> Self {
            let last = last.map(|name| (lamp(), Command::new(name)));
            Self { claims: Claims::new(last, Vec::new()), now: Instant::now(), clock: 0, is_there: true }
        }

        fn wish(&mut self, number: u64, wish: Wish) -> Vec<String> {
            let id = ClaimId { group: 1, number };
            let of = Of { file: "evening".into(), ..Of::default() };
            self.claims.set(id, (0, number), of, lamp(), wish, self.now);
            self.settle()
        }

        fn settle(&mut self) -> Vec<String> {
            let is_there = self.is_there;
            let (tell, _) = self.claims.settle(|_| is_there);
            tell.into_iter().map(|tell| tell.command.name).collect()
        }

        fn later(&mut self, seconds: u64) -> Vec<String> {
            self.now += Duration::from_secs(seconds);
            self.clock += seconds as i64 * 1000;
            self.claims.look(self.now, self.clock);
            self.settle()
        }

        fn by_hand(&mut self, name: &str, until: Until) -> Vec<String> {
            self.claims.by_hand("lamp/1", &Command::new(name), None, self.now, |_, _| until);
            self.settle()
        }

        fn is_by_hand(&self) -> bool {
            self.claims.shown().contains_key("lamp/1")
        }
    }

    #[test]
    fn a_device_is_only_told_what_is_new() {
        let mut home = Home::new(None);
        assert_eq!(home.wish(1, wants("on")), ["on"]);
        assert!(home.wish(1, wants("on")).is_empty());
        assert!(home.wish(1, Wish::Nothing).is_empty());
        assert_eq!(home.wish(1, wants("on")), ["on"], "somebody may have turned it off meanwhile");
    }

    #[test]
    fn the_first_one_with_a_wish_decides() {
        let mut home = Home::new(None);
        assert_eq!(home.wish(2, wants("off")), ["off"]);
        assert_eq!(home.wish(1, wants("on")), ["on"]);
        assert!(home.wish(2, wants("on")).is_empty());
        assert!(home.wish(2, wants("off")).is_empty());
        assert_eq!(home.wish(1, Wish::Nothing), ["off"]);
        home.claims.let_go_of(1);
        assert!(home.settle().is_empty());
    }

    #[test]
    fn priority_comes_before_the_order() {
        let mut home = Home::new(None);
        home.wish(1, wants("off"));
        let of = |priority| Of { priority, ..Of::default() };
        let id = |number| ClaimId { group: 1, number };
        home.claims.set(id(0), (0, 0), of(Priority::Low), lamp(), wants("on"), home.now);
        assert!(home.settle().is_empty(), "all others come first");
        assert!(!home.claims.forbids("lamp/1", &Command::new("on")));
        home.claims.set(id(2), (1, 2), of(Priority::High), lamp(), wants("on"), home.now);
        assert_eq!(home.settle(), ["on"]);
        assert!(home.claims.forbids("lamp/1", &Command::new("off")));
        assert!(!home.claims.forbids("lamp/1", &Command::new("on")));
        assert!(!home.claims.forbids("lamp/1", &Command::to("level", 10)));
        assert_eq!(home.claims.instead_of(id(1)), Some(""));
        assert_eq!((home.claims.instead_of(id(0)), home.claims.instead_of(id(2))), (None, None));
        assert_eq!(home.by_hand("off", Until::Change), [""; 0]);
        assert!(home.is_by_hand(), "people always come first");
        assert_eq!(home.claims.set(id(2), (1, 2), Of::default(), lamp(), Wish::Nothing, home.now), ());
        home.settle();
        assert!(!home.claims.forbids("lamp/1", &Command::new("on")));
    }

    #[test]
    fn a_start_changes_nothing_by_itself() {
        let mut home = Home::new(Some("on"));
        assert!(home.wish(1, Wish::Unknown).is_empty());
        assert!(home.wish(1, wants("on")).is_empty(), "somebody may have turned it off before");
        assert_eq!(home.wish(1, wants("off")), ["off"]);
    }

    #[test]
    fn a_sensor_that_drops_out_does_not_make_a_lamp_flicker() {
        let mut home = Home::new(None);
        home.wish(2, wants("off"));
        assert_eq!(home.wish(1, wants("on")), ["on"]);
        assert!(home.wish(1, Wish::Unknown).is_empty());
        assert!(home.later(60).is_empty());
        assert!(home.wish(1, wants("on")).is_empty());
        home.wish(1, Wish::Unknown);
        assert_eq!(home.claims.next_look(home.now, home.clock), Some(home.now + PATIENCE));
        assert_eq!(home.later(200), ["off"], "after a while, the next one decides");
        assert_eq!(home.wish(1, wants("on")), ["on"]);
    }

    #[test]
    fn when_the_only_one_does_not_know_everything_stays() {
        let mut home = Home::new(None);
        home.wish(1, wants("on"));
        home.wish(1, Wish::Unknown);
        assert!(home.later(1000).is_empty());
        assert!(home.wish(1, wants("on")).is_empty());
    }

    #[test]
    fn a_device_that_was_gone_is_told_when_it_is_back() {
        let mut home = Home::new(None);
        home.is_there = false;
        assert!(home.wish(1, wants("on")).is_empty());
        assert!(home.wish(1, wants("off")).is_empty());
        home.is_there = true;
        home.claims.is_back("lamp/1");
        assert_eq!(home.settle(), ["off"]);
        home.claims.is_back("lamp/1");
        assert!(home.settle().is_empty(), "somebody may have used the switch on the wall");
        let unchanged = Unchanged { place: lamp(), command: Command::new("off"), is_fail_safe: false };
        assert_eq!(home.claims.unchanged(), [unchanged]);
        assert!(home.wish(1, wants("off")).is_empty() && home.claims.unchanged().is_empty());
        home.claims.failed(lamp());
        home.claims.is_back("lamp/1");
        assert_eq!(home.settle(), ["off"]);
    }
    #[test]
    fn what_is_set_by_hand_holds_until_its_time() {
        let mut home = Home::new(None);
        home.wish(1, wants("off"));
        assert!(home.by_hand("on", Until::Time(60_000)).is_empty());
        let shown = &home.claims.shown()["lamp/1"];
        assert_eq!((shown.until, shown.file.as_str(), shown.wants.name.as_str()), (Some(60_000), "evening", "off"));
        assert_eq!(home.claims.next_look(home.now, home.clock), Some(home.now + Duration::from_secs(60)));
        assert!(home.later(59).is_empty() && home.is_by_hand());
        assert_eq!(home.later(1), ["off"], "although they want the same as before");
        assert!(!home.is_by_hand());
        home.by_hand("on", Until::Time(120_000));
        home.claims.automatic("lamp/1");
        assert_eq!(home.settle(), ["off"]);
    }

    #[test]
    fn by_hand_is_over_when_the_rules_want_the_same_or_nothing() {
        let mut home = Home::new(None);
        home.wish(1, wants("off"));
        home.by_hand("on", Until::Time(60_000));
        home.wish(1, wants("on"));
        assert!(!home.is_by_hand());
        assert_eq!(home.wish(1, wants("off")), ["off"]);
        home.by_hand("on", Until::Time(60_000));
        home.by_hand("off", Until::Time(60_000));
        assert!(!home.is_by_hand(), "somebody set it back");
        home.by_hand("on", Until::Time(60_000));
        assert!(home.wish(1, Wish::Nothing).is_empty() && !home.is_by_hand());
        assert!(home.by_hand("on", Until::Change).is_empty() && !home.is_by_hand(), "nobody wants anything else");
        assert!(home.later(100).is_empty());
    }

    #[test]
    fn a_sensor_that_drops_out_does_not_end_it() {
        let mut home = Home::new(None);
        home.wish(1, wants("off"));
        home.by_hand("on", Until::Time(1_000_000));
        home.wish(1, Wish::Unknown);
        assert!(home.later(500).is_empty());
        assert!(home.wish(1, wants("off")).is_empty() && home.is_by_hand());
        assert_eq!(home.later(500), ["off"]);
    }

    #[test]
    fn what_a_rule_does_once_holds_like_by_hand() {
        let mut home = Home::new(None);
        home.wish(1, wants("off"));
        let once = |home: &mut Home, name: &str, until: Until| {
            home.claims.by_hand("lamp/1", &Command::new(name), Some("button"), home.now, |_, _| until);
            home.settle()
        };
        home.by_hand("on", Until::Change);
        assert!(once(&mut home, "on", Until::Time(60_000)).is_empty());
        let shown = home.claims.shown().remove("lamp/1").unwrap();
        assert_eq!((shown.by.as_deref(), shown.until, &*shown.file), (Some("button"), Some(60_000), "evening"));
        assert_eq!(home.later(60), ["off"], "then the rule decides again");
        once(&mut home, "on", Until::Change);
        once(&mut home, "off", Until::Change);
        assert!(!home.is_by_hand());
        once(&mut home, "on", Until::Change);
        home.by_hand("on", Until::Change);
        assert_eq!(home.claims.shown()["lamp/1"].by, None, "a person wants it too");
    }

    #[test]
    fn a_target_by_hand_holds_through_changes_or_until_the_next() {
        let degrees = |degrees: f64| Command::to("target", degrees);
        let place = Place { row: "heater/1".into(), state: "targetTemperature".into() };
        let mut claims = Claims::default();
        let wish = |claims: &mut Claims, wanted: f64| {
            let id = ClaimId { group: 1, number: 1 };
            claims.set(id, (0, 1), Of::default(), place.clone(), Wish::Wants(degrees(wanted)), Instant::now());
            claims.settle(|_| true).0.into_iter().map(|tell| tell.command.to.as_f64().unwrap()).collect::<Vec<_>>()
        };
        assert_eq!(wish(&mut claims, 19.), [19.]);
        claims.by_hand("heater/1", &Command::new("on"), None, Instant::now(), |_, _| Until::Time(9));
        assert!(claims.shown().is_empty(), "that is something else");
        claims.by_hand("heater/1", &degrees(22.), None, Instant::now(), |_, _| Until::Time(9));
        assert!(wish(&mut claims, 17.).is_empty());
        // The program starts again.
        let saved = serde_json::to_value(claims.hands(true)).unwrap();
        let mut claims = Claims::new([(place.clone(), degrees(17.))], serde_json::from_value(saved).unwrap());
        assert!(wish(&mut claims, 17.).is_empty() && claims.shown()["heater/1"].until == Some(9));
        claims.look(Instant::now(), 9);
        assert_eq!(wish(&mut claims, 17.), [17.]);
        claims.by_hand("heater/1", &degrees(22.), None, Instant::now(), |_, _| Until::Change);
        assert!(wish(&mut claims, 17.).is_empty());
        assert_eq!(wish(&mut claims, 21.), [21.]);
        assert!(claims.shown().is_empty());
    }

    #[test]
    fn by_hand_is_over_once_the_device_is_the_way_the_rules_want_it() {
        let mut home = Home::new(Some("on"));
        home.wish(1, wants("on"));
        let is = |home: &mut Home, is_on: bool| {
            let row = Row { is_on: Some(is_on), ..Row::default() };
            home.claims.agree(home.now, |_| Some((row.clone(), Duration::from_secs(5))));
            home.is_by_hand()
        };
        home.by_hand("off", Until::Change);
        assert!(is(&mut home, true), "the lamp hasn't done it yet");
        home.later(10);
        assert!(is(&mut home, false));
        assert!(!is(&mut home, true));
        // Somebody has turned it on again while the program didn't run.
        home.by_hand("off", Until::Change);
        let saved = serde_json::to_value(home.claims.hands(true)).unwrap();
        home.claims.hands = Claims::new([], serde_json::from_value(saved).unwrap()).hands;
        assert!(!is(&mut home, true));
    }

    #[test]
    fn commands_that_do_the_same() {
        let level = |level: f64| Command::to("level", level);
        assert!(are_same(&Command::new("open"), &level(99.6)) && are_same(&level(0.), &Command::new("close")));
        assert!(!are_same(&Command::new("stop"), &level(50.)) && !are_same(&level(50.), &level(52.)));
        assert!(
            are_same(&Command::to("target", 21), &Command::to("target", 21.0))
                && !are_same(&Command::new("on"), &Command::new("off"))
        );
    }
}
