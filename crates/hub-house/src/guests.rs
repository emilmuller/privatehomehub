//! Devices that the hub reaches in another way, such as through a plugin.
//!
//! The hub says how they are, and automations use them like all others. What they say goes into the same history, and what
//! automations want from them goes to the hub. While no hub is there, they are offline.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, VecDeque},
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

use hub_automations::Told;
use hub_history::{Kind, Reading, Series};
use hub_house_line::{Appliance, Guest, GuestNow, News, Row};
use hub_protocol::house::{
    ByHand, Command, Contact, ContactState, DeviceKind, Fact, Happened, Inside, LATER, Later, ValueNow,
};
use hub_tv::Found;
use jiff::Timestamp;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use tokio::{
    sync::oneshot,
    time::{Instant, timeout},
};
use uuid::Uuid;

use crate::{
    SmartHome, SmartHomeError,
    automations::{APP, reading},
    happened,
    home::{CONNECTED, KEEP_EVERY, capitalized, refused},
    players,
    store::Store,
};

/// The hub is back sooner after an update, and nothing has to look offline because of that.
const GRACE: Duration = Duration::from_secs(60);
/// Longer than the hub waits for a plugin.
const DONE_WITHIN: Duration = Duration::from_secs(30);

/// What is kept of one, so that automations know it before the hub is there.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Known {
    #[serde(flatten)]
    pub guest: Guest,
    pub added_at: Timestamp,
    /// What it is called in code. It changes with the name for as long as no rule uses it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub in_code: Option<String>,
    /// It is a lamp or something else that isn't smart itself, see `appliances`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub appliance: Option<Appliance>,
    /// It is a TV or a speaker that the smart home talks with itself, see `players`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub player: Option<Found>,
}

impl Known {
    /// The hub reaches it in its own way, and says how it is.
    pub fn is_of_hub(&self) -> bool {
        self.appliance.is_none() && self.player.is_none()
    }
}

pub(crate) struct Visitor {
    pub known: Known,
    /// Since when it is connected, or offline.
    since: Timestamp,
    /// Since when each value is what it is.
    values: BTreeMap<&'static str, Timestamp>,
    happened: VecDeque<Happened>,
    by_hand: Option<ByHand>,
    pub later: Vec<Later>,
    /// What automations will want of it.
    pub automatic: Vec<Later>,
    /// Something is not in the store yet.
    pub is_new: bool,
    /// Something was not told yet.
    is_untold: bool,
    /// How the parts of an appliance are, by their keys.
    pub parts: BTreeMap<String, Row>,
    /// Whether none of them has turned off the power of the others, and since when, if somebody was there to see it.
    pub has_power: bool,
    pub power_since: Option<Instant>,
    /// What parts of it were told and haven't done yet, by their keys, and since when.
    pub waits_for: BTreeMap<String, (Command, Instant)>,
}

#[derive(Default)]
pub(crate) struct Guests {
    pub all: Mutex<BTreeMap<Uuid, Visitor>>,
    /// What the hub was asked for, until it says how that went.
    wishes: Mutex<HashMap<u64, oneshot::Sender<Option<String>>>>,
    last_wish: AtomicU64,
    /// Since when nobody is there who could say how they are.
    is_alone: Mutex<Option<Instant>>,
    kept: Mutex<Option<Instant>>,
}

/// One thing that a guest says about itself, as it is in the history and on its page.
pub(crate) struct Says {
    pub key: &'static str,
    name: String,
    pub value: Json,
    pub unit: Option<String>,
    /// See [`ValueNow::sides`].
    sides: Option<[&'static str; 2]>,
}

/// Most speakers are never off. They only play or not.
fn may_turn_on(row: &Row) -> bool {
    row.can.iter().any(|can| can == "on")
}

/// What people call the two sides of something that is either on or off, off first.
fn sides(row: &Row) -> Option<[&'static str; 2]> {
    Some(match (row.kind, row.what.as_deref().unwrap_or_default()) {
        (DeviceKind::Lock, _) | (DeviceKind::Sensor, "lock") => ["Locked", "Unlocked"],
        (DeviceKind::Cover | DeviceKind::Valve, _) => ["Closed", "Open"],
        (DeviceKind::Sensor, "door" | "window" | "opening" | "garage_door") => ["Closed", "Open"],
        (DeviceKind::Sensor, "moisture") => ["Dry", "Wet"],
        (DeviceKind::Sensor, "occupancy") => ["Empty", "Occupied"],
        (DeviceKind::Sensor, "presence") => ["Away", "Home"],
        (DeviceKind::Sensor, "battery") => ["Normal", "Low"],
        (DeviceKind::Sensor, "connectivity") => ["Disconnected", "Connected"],
        (DeviceKind::Media, _) if !may_turn_on(row) => ["Not playing", "Playing"],
        (DeviceKind::Sensor, "motion" | "smoke" | "gas" | "carbon_monoxide" | "vibration" | "sound") => {
            ["Clear", "Detected"]
        }
        _ => return None,
    })
}

/// Everything that a row says, and what it says most about itself with comes first.
pub(crate) fn says(row: &Row) -> Vec<Says> {
    let what = || row.what.as_deref().map(capitalized);
    let measured = || match row.kind {
        DeviceKind::Climate => "Temperature".into(),
        _ => what().unwrap_or_else(|| "Value".into()),
    };
    let level = match row.kind {
        DeviceKind::Light => "Brightness",
        DeviceKind::Cover | DeviceKind::Valve => "Position",
        DeviceKind::Media => "Volume",
        DeviceKind::Fan => "Speed",
        _ => "Level",
    };
    let is_on = match row.kind {
        DeviceKind::Sensor => what().unwrap_or_else(|| "State".into()),
        DeviceKind::Lock => "Lock".into(),
        DeviceKind::Cover => "Cover".into(),
        DeviceKind::Valve => "Valve".into(),
        DeviceKind::Media if !may_turn_on(row) => "Playback".into(),
        _ => "On".into(),
    };
    let mode = if row.kind == DeviceKind::Media { "Source" } else { "Mode" };
    // `on` says no more than the value for that.
    let state = row.state.as_deref().filter(|state| row.is_on.is_none() || !["on", "off"].contains(state));
    let (details, percent) = (&row.details, || Some("%".to_owned()));
    let all: [(&'static str, String, Option<Json>, Option<String>); 13] = [
        ("value", measured(), row.value.map(Json::from), row.unit.clone()),
        ("level", level.into(), row.level.map(Json::from), percent()),
        ("is_on", is_on, row.is_on.map(Json::from), None),
        ("target", "Target".into(), row.target.map(Json::from), row.unit.clone()),
        ("mode", mode.into(), row.mode.as_deref().map(Json::from), None),
        ("state", "State".into(), state.map(Json::from), None),
        ("power", "Power".into(), details.power.map(Json::from), Some("W".into())),
        ("battery", "Battery level".into(), details.battery.map(Json::from), percent()),
        ("color", "Color".into(), details.color.as_deref().map(Json::from), None),
        ("warmth", "Color temperature".into(), details.warmth.map(Json::from), Some("K".into())),
        ("title", "Playing".into(), details.title.as_deref().map(Json::from), None),
        ("by", "Artist".into(), details.by.as_deref().map(Json::from), None),
        ("app", "App".into(), details.app.as_deref().map(Json::from), None),
    ];
    let said = all.into_iter().filter_map(|(key, name, value, unit)| {
        let sides = if key == "is_on" { sides(row) } else { None };
        Some(Says { key, name, value: value?, unit, sides })
    });
    let mut said: Vec<Says> = said.collect();
    if row.kind == DeviceKind::Media {
        // Whether a TV is on says more about it than how loud it is.
        said.sort_by_key(|one| one.key != "is_on");
    }
    said
}

/// The way back: puts what the history has into a row. `None` is what it didn't say then.
pub(crate) fn put(row: &mut Row, key: &str, value: Option<&Json>) {
    let (number, text) = (value.and_then(Json::as_f64), value.and_then(Json::as_str).map(str::to_owned));
    let is_on = value.and_then(Json::as_bool);
    match key {
        "value" => row.value = number,
        "level" => row.level = number,
        "is_on" => {
            row.is_on = is_on;
            // A state such as `playing` has values of its own.
            if row.state.as_deref().is_none_or(|state| ["on", "off"].contains(&state)) {
                row.state = is_on.map(|is_on| if is_on { "on" } else { "off" }.into());
            }
        }
        "target" => row.target = number,
        "mode" => row.mode = text,
        "state" => row.state = text,
        "power" => row.details.power = number,
        "battery" => row.details.battery = number,
        "color" => row.details.color = text,
        "warmth" => row.details.warmth = number,
        "title" => row.details.title = text,
        "by" => row.details.by = text,
        "app" => row.details.app = text,
        _ => {}
    }
}

pub(crate) fn series(id: Uuid, key: &str, unit: Option<String>) -> Series {
    Series { device: id.to_string(), name: key.into(), unit, kind: Kind::Holds }
}

impl Visitor {
    pub fn new(known: Known, at: Timestamp) -> Self {
        let values = says(&known.guest.row).into_iter().map(|one| (one.key, at)).collect();
        Self {
            known,
            since: at,
            values,
            happened: VecDeque::new(),
            by_hand: None,
            later: Vec::new(),
            automatic: Vec::new(),
            is_new: false,
            is_untold: false,
            parts: BTreeMap::new(),
            has_power: true,
            power_since: None,
            waits_for: BTreeMap::new(),
        }
    }

    /// With what only the smart home knows about it.
    pub fn row(&self) -> Row {
        let mut row = self.known.guest.row.clone();
        row.details.by_hand = self.by_hand.clone().or(row.details.by_hand);
        if let Some(later) = self.later() {
            row.details.later = later;
            row.can.push(LATER.into());
        }
        row
    }

    pub fn told(&self) -> Option<Told> {
        let Known { guest, in_code, .. } = &self.known;
        Some(Told {
            id: guest.id.to_string(),
            name: guest.row.name.clone(),
            known_as: in_code.clone()?,
            rows: vec![guest.row.clone()],
        })
    }

    /// What is planned for it, if it does something at all. The row of an appliance has that already.
    fn later(&self) -> Option<Vec<Later>> {
        let does = self.known.appliance.is_none() && !self.known.guest.row.can.is_empty();
        does.then(|| self.comes())
    }

    /// Everything that it will be told.
    pub fn comes(&self) -> Vec<Later> {
        Later::together(self.later.clone(), &self.automatic)
    }

    fn now(&self) -> GuestNow {
        let graph = says(&self.known.guest.row).first().map(|one| one.key.to_owned());
        GuestNow { id: self.known.guest.id, graph, by_hand: self.by_hand.clone(), later: self.later() }
    }

    fn look(&self) -> Inside {
        let Known { guest, added_at, appliance, player, .. } = &self.known;
        let is_there = guest.row.reachable;
        // Where the value before has said it with the same word, the state would only repeat it.
        let word = sides(&guest.row).zip(guest.row.is_on).map(|(sides, is_on)| sides[usize::from(is_on)]);
        let repeats = |one: &Says| {
            one.key == "state"
                && word.is_some_and(|word| one.value.as_str().is_some_and(|it| it.eq_ignore_ascii_case(word)))
        };
        let value = |one: Says| ValueNow {
            at: self.values.get(one.key).copied().unwrap_or(self.since),
            key: one.key.into(),
            part: Guest::PART,
            group: String::new(),
            name: one.name,
            value: one.value,
            unit: one.unit,
            is_technical: false,
            sides: one.sides.map(|sides| sides.map(str::to_owned)),
        };
        let heard = self.values.values().max().copied();
        let contact = match appliance {
            Some(_) => self.contact(self.since, heard),
            None => Contact {
                state: if is_there { ContactState::Connected } else { ContactState::Silent },
                since: self.since,
                heard,
                failed: 0,
                problem: (!is_there).then(|| match player {
                    Some(_) => "It doesn't respond. Check that it has power and is in the same network.".into(),
                    None => format!("{} can't reach it", guest.through),
                }),
                way: match player {
                    Some(found) => players::way(found),
                    None => vec![Fact::new("Connected through", guest.through.clone())],
                },
            },
        };
        let mut about = player.as_ref().map(players::about).unwrap_or_default();
        about.push(Fact::new("Added", added_at.strftime("%-d %B %Y").to_string()));
        Inside {
            name: guest.row.name.clone(),
            about,
            contact,
            firmware: None,
            values: says(&guest.row).into_iter().filter(|one| !repeats(one)).map(value).collect(),
            happened: self.happened.iter().rev().cloned().collect(),
        }
    }

    pub fn remember(&mut self, happened: Happened) {
        happened::add(&mut self.happened, happened);
        self.is_untold = true;
    }
}

impl Guests {
    pub fn open(known: Vec<Known>, at: Timestamp) -> Self {
        let visitors = known.into_iter().map(|mut known| {
            // Until the hub says something else.
            known.guest.row.reachable = false;
            (known.guest.id, Visitor::new(known, at))
        });
        Self { all: Mutex::new(visitors.collect()), ..Self::default() }
    }

    /// Whether this one is a player, if it is one of these at all.
    pub fn is_player(&self, id: Uuid) -> Option<bool> {
        self.all.lock().get(&id).map(|one| one.known.player.is_some())
    }

    pub fn told(&self) -> Vec<Told> {
        self.all.lock().values().filter_map(Visitor::told).collect()
    }

    pub fn look(&self, id: Uuid) -> Option<Inside> {
        self.all.lock().get(&id).map(Visitor::look)
    }

    /// Writes down what is different since the last time.
    pub fn keep(&self, store: &Store) {
        let mut all = self.all.lock();
        let new: Vec<&Known> = all.values().filter(|one| one.is_new).map(|one| &one.known).collect();
        if new.is_empty() {
            return;
        }
        match store.keep_guests(&new) {
            Ok(()) => all.values_mut().for_each(|one| one.is_new = false),
            Err(error) => tracing::error!(%error, "What the hub said about its devices isn't kept"),
        }
    }

    fn take_untold(&self) -> Vec<Uuid> {
        let mut all = self.all.lock();
        all.iter_mut().filter_map(|(id, one)| std::mem::take(&mut one.is_untold).then_some(*id)).collect()
    }
}

impl SmartHome {
    /// The hub says how these are. If they are `all`, the others are gone. Tells it what is known here about them.
    pub fn hear_guests(&self, guests: Vec<Guest>, all: bool) -> Result<(), SmartHomeError> {
        let at = Timestamp::now();
        let named: BTreeSet<Uuid> = guests.iter().map(|guest| guest.id).collect();
        let (mut now, mut news, mut rows) = (Vec::new(), Vec::new(), Vec::new());
        let mut known = self.0.guests.all.lock();
        for mut guest in guests {
            guest.row.key = Guest::key(guest.id);
            // What is only for people isn't for automations.
            (guest.row.details.by_hand, guest.row.details.inside, guest.row.details.graph) = (None, None, None);
            let visitor = known.entry(guest.id).or_insert_with(|| {
                let mut guest = guest.clone();
                guest.row.reachable = false;
                let mut visitor = Visitor::new(Known { guest, added_at: at, in_code: None, appliance: None, player: None }, at);
                visitor.is_new = true;
                visitor.later = self.0.plans.of(&Guest::key(visitor.known.guest.id));
                visitor
            });
            if visitor.known.guest != guest {
                self.is_now(visitor, guest, at);
                news.extend(visitor.told());
                rows.push(visitor.row());
            }
            now.push(visitor.now());
        }
        // While nobody can change it, so that the newest is said last.
        self.tell(News::Guests { guests: now });
        let mut lost: Vec<String> = Vec::new();
        if all {
            let is_gone = |(id, one): &(&Uuid, &Visitor)| one.known.is_of_hub() && !named.contains(*id);
            let gone: Vec<Uuid> = known.iter().filter(is_gone).map(|(id, _)| *id).collect();
            self.0.store.forget_guests(&gone)?;
            for id in gone {
                known.remove(&id);
                self.0.history.silent(&id.to_string(), at);
                self.0.rules.gone(id);
                lost.push(Guest::key(id));
            }
        }
        news.extend(self.parts_are_now(&mut known, &rows, &lost, at));
        drop(known);
        self.0.rules.hear(news);
        self.name_in_code(&self.0.devices.lock());
        Ok(())
    }

    /// One of them is like this now. Its values go into its history.
    pub(crate) fn is_now(&self, visitor: &mut Visitor, guest: Guest, at: Timestamp) {
        let (id, history) = (guest.id, &self.0.history);
        (visitor.is_new, visitor.is_untold) = (true, true);
        if visitor.known.guest.row.name != guest.row.name
            && visitor.known.in_code.as_ref().is_some_and(|name| !self.0.rules.uses(name))
        {
            visitor.known.in_code = None;
        }
        let (was_there, is_there) = (visitor.known.guest.row.reachable, guest.row.reachable);
        let before = says(&visitor.known.guest.row);
        if was_there != is_there {
            visitor.since = at;
            if !is_there {
                history.silent(&id.to_string(), at);
            }
            history.record(&series(id, CONNECTED, None), at, Reading::YesOrNo(is_there));
        }
        for one in says(&guest.row) {
            let is_same = before.iter().any(|old| old.key == one.key && old.value == one.value);
            if !is_same || !visitor.values.contains_key(one.key) {
                visitor.values.insert(one.key, at);
            }
            let (series, now) = (series(id, one.key, one.unit.clone()), reading(&one.value, one.unit.as_deref()));
            if is_there && history.latest(&series).is_none_or(|last| last.reading != now) {
                history.record(&series, at, now);
            }
        }
        visitor.known.guest = guest;
    }

    /// Somebody has set one in the hub.
    pub fn guest_by_hand(&self, id: Uuid, command: &Command) {
        self.remember(&Guest::key(id), command, APP, None);
        self.0.rules.by_hand(&Guest::key(id), command);
    }

    /// The hub has done what an automation wanted from a guest, or couldn't.
    pub fn guest_did(&self, wish: u64, problem: Option<String>) {
        if let Some(done) = self.0.guests.wishes.lock().remove(&wish) {
            let _ = done.send(problem);
        }
    }

    /// Has the hub do something with one. Returns when it's done.
    pub(crate) async fn ask_hub(&self, id: Uuid, command: &Command) -> Result<(), SmartHomeError> {
        let guests = &self.0.guests;
        let wish = guests.last_wish.fetch_add(1, Ordering::Relaxed) + 1;
        let (done, did) = oneshot::channel();
        guests.wishes.lock().insert(wish, done);
        let news = News::Wish { wish, device: id, command: command.clone() };
        if self.0.news.send(news).is_err() {
            guests.wishes.lock().remove(&wish);
            return refused("The hub isn't running");
        }
        let did = timeout(DONE_WITHIN, did).await;
        guests.wishes.lock().remove(&wish);
        match did {
            Ok(Ok(None)) => Ok(()),
            Ok(Ok(Some(problem))) => refused(problem),
            _ => refused("The hub doesn't answer"),
        }
    }

    pub(crate) fn guest_is_by_hand(&self, id: Uuid, by_hand: Option<ByHand>) {
        self.change_guest(id, |visitor| visitor.by_hand = by_hand);
    }

    pub(crate) fn guest_has_plans(&self, id: Uuid, later: Vec<Later>) {
        self.change_guest(id, |visitor| visitor.later = later);
    }

    pub(crate) fn change_guest(&self, id: Uuid, change: impl FnOnce(&mut Visitor)) {
        let mut all = self.0.guests.all.lock();
        let Some(visitor) = all.get_mut(&id) else { return };
        change(visitor);
        if visitor.known.appliance.is_some() {
            self.see_appliance(visitor, Timestamp::now());
            return;
        }
        self.tell(match visitor.known.player {
            Some(_) => News::Changed { rows: vec![visitor.row()] },
            None => News::Guests { guests: vec![visitor.now()] },
        });
        let row = visitor.row();
        let heard = self.parts_are_now(&mut all, &[row], &[], Timestamp::now());
        self.0.rules.hear(heard);
    }

    /// Looks whether the hub is there, and tells it which of them have something new to look at.
    pub(crate) fn look_after_guests(&self) {
        let guests = &self.0.guests;
        for id in guests.take_untold() {
            self.tell(News::Said { device: id });
        }
        {
            let mut kept = guests.kept.lock();
            if kept.get_or_insert_with(Instant::now).elapsed() > KEEP_EVERY {
                *kept = None;
                guests.keep(&self.0.store);
            }
        }
        let is_over = {
            let mut is_alone = guests.is_alone.lock();
            if self.0.news.receiver_count() > 0 {
                *is_alone = None;
                return;
            }
            is_alone.get_or_insert_with(Instant::now).elapsed() > GRACE
        };
        if !is_over {
            return;
        }
        let (at, mut news) = (Timestamp::now(), Vec::new());
        let (mut all, mut rows) = (guests.all.lock(), Vec::new());
        let is_there = |one: &&mut Visitor| one.known.is_of_hub() && one.known.guest.row.reachable;
        for visitor in all.values_mut().filter(is_there) {
            let mut guest = visitor.known.guest.clone();
            guest.row.reachable = false;
            self.is_now(visitor, guest, at);
            news.extend(visitor.told());
            rows.push(visitor.row());
        }
        news.extend(self.parts_are_now(&mut all, &rows, &[], at));
        drop(all);
        if !news.is_empty() {
            self.0.rules.hear(news);
        }
    }
}
