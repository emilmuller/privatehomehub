//! The smart home itself: which devices there are, what they say, and what they are told.

use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, SystemTime},
};

use hub_history::{History, HistoryError, Kind, Moment, Reading, Series};
use hub_house_line::{News, OPEN_FILES, Row};
use hub_matter::{
    Attribute, Clock, Contact, Controller, Happened as Event, Heard, MatterError, Said, State, Value, Versions,
};
use hub_protocol::house::{
    AUTOMATIC, AskGraph, ByHand, Command, Contact as ContactNow, ContactState, Fact, Graph, GraphColumn, GraphKind,
    GraphMoment, Happened, IN_PASSING, Inside, LATER, Later, MOST_COLUMNS, RESTART_IT, ValueNow, check_its_power,
};
use jiff::{SignedDuration, Timestamp};
use parking_lot::{Mutex, RwLock};
use serde_json::Value as Json;
use tokio::{
    sync::{Notify, broadcast, mpsc, watch},
    time::{MissedTickBehavior, interval},
};
use uuid::Uuid;

use crate::{
    Entity, RecordedError, Secrets,
    adding::Desk,
    automations::{APP, Rules, Wanted, told},
    bridge::Bridged,
    firmware::{ForOne, Shelf},
    guests::{Guests, Visitor},
    happened,
    house::{Around, Node, OWN_NUMBERS},
    importing::Import,
    matter::{self, Order, Values},
    network::{Drops, InThread, Looks},
    plans::Plans,
    players::Players,
    recorded::take_over,
    store::{Known, Last, Moves, Store, StoreError},
    unsaid::Unsaid,
};

/// So much of what the devices last said is lost in a power cut at most. The history loses less.
pub(crate) const KEEP_EVERY: Duration = Duration::from_secs(60);
/// Whoever looks at a device doesn't need its values more often.
const TELL_EVERY: Duration = Duration::from_secs(1);
/// What a device is called that has not said anything yet.
pub(crate) const NEW: &str = "New device";
/// How the series of a battery level ends in the history: the cluster and the attribute.
const BATTERY: &str = "/47/12";
/// The value in the history that says whether a device was there.
pub(crate) const CONNECTED: &str = "connected";
/// Words can't be in a graph. So many of them can be shown one by one.
const MOST_MOMENTS: usize = 500;
/// A device that says that something happened later than this from now has a wrong clock.
const AHEAD: SignedDuration = SignedDuration::from_mins(2);
/// A device that was gone tells what happened meanwhile. A lamp must not turn on because of a button that was pressed an
/// hour ago, so rules only hear of what is as new as this.
const FRESH: SignedDuration = SignedDuration::from_secs(10);

/// So long it takes to get into the network, to find everything there and to connect with one after the other. Until then,
/// nobody has to hear that a device is offline.
const TO_CONNECT: SignedDuration = SignedDuration::from_mins(15);

#[derive(Debug, thiserror::Error)]
pub enum SmartHomeError {
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    History(#[from] HistoryError),
    #[error("The folder of the smart home can't be used: {0}")]
    Folder(#[from] std::io::Error),
    #[error("The keys of the smart home can't be opened: {0}")]
    Safe(String),
    /// In words for people.
    #[error("{0}")]
    Refused(String),
}

pub(crate) const NO_LONGER: &str = "This device no longer exists";

pub(crate) fn refused<T>(words: impl Into<String>) -> Result<T, SmartHomeError> {
    Err(SmartHomeError::Refused(words.into()))
}

/// Cheap to clone. Everything is written when the last one is dropped, or before that with [`SmartHome::keep`].
#[derive(Clone)]
pub struct SmartHome(pub(crate) Arc<Inner>);

pub(crate) struct Inner {
    pub store: Store,
    pub history: History,
    pub secrets: Secrets,
    pub devices: Mutex<BTreeMap<Uuid, Device>>,
    pub matter: RwLock<Option<Matter>>,
    pub news: broadcast::Sender<News>,
    pub desk: Desk,
    pub shelf: Shelf,
    pub rules: Rules,
    pub plans: Plans,
    pub guests: Guests,
    pub players: Players,
    pub bridged: Bridged,
    /// Somebody adds a device that may need the Thread network.
    pub wants_thread: Notify,
    /// Somebody looks at a device.
    pub looks: Notify,
    pub network: Mutex<Looks>,
    pub import: Import,
    pub folder: PathBuf,
}

/// What the home reaches its devices with.
#[derive(Debug, Clone)]
pub struct Matter {
    pub devices: Controller,
    pub around: watch::Receiver<Around>,
    /// None while the hub isn't in a Thread network.
    pub thread: watch::Receiver<Option<InThread>>,
}

pub(crate) struct Device {
    pub known: Known,
    pub contact: Contact,
    heard: Option<Timestamp>,
    pub values: Values,
    /// Which of them it doesn't have to say again after a break, if they are still the same.
    versions: Arc<Versions>,
    happened: VecDeque<Happened>,
    /// When the hub has lost it, and it wasn't the hub that was gone.
    pub lost: Drops,
    /// The address of its radio in the Thread network, which stays the same.
    pub radio: Option<u64>,
    pub unsaid: Unsaid,
    /// How full its battery was, if only the history knows: from before it came here.
    last_battery: Option<f64>,
    /// As the hub last heard of them.
    pub rows: Vec<Row>,
    /// The newer software that there is for it, and whether it gets it right now.
    update: ForOne,
    /// The parts that somebody set by hand, by their rows.
    by_hand: BTreeMap<String, ByHand>,
    /// What somebody has planned for a part, by its row.
    later: BTreeMap<String, Vec<Later>>,
    /// What automations will want of a part.
    automatic: BTreeMap<String, Vec<Later>>,
    /// When the device was started, if it says so.
    started: Option<Timestamp>,
    /// Since when this looks for it.
    begun: Timestamp,
    /// Something is not in the store yet.
    pub is_new: bool,
    /// Something was not told yet.
    pub is_untold: bool,
}

/// When a device was started, if this says for how long it was running at that time.
fn runs_since(attribute: Attribute, value: &Value, at: Timestamp) -> Option<Timestamp> {
    let runs_for = value.as_int().filter(|_| attribute == matter::RUNS_FOR)?;
    at.checked_sub(SignedDuration::from_secs(runs_for)).ok()
}

impl Device {
    fn new(known: Known, last: Last) -> Self {
        let (mut values, mut started) = (Values::default(), None);
        for (attribute, value, at) in last.values {
            started = started.or_else(|| runs_since(attribute, &value, at));
            values.take(Said { attribute, value }, at);
        }
        let mut device = Self {
            known,
            contact: Contact::default(),
            heard: last.heard,
            values,
            versions: last.versions.into(),
            happened: last.happened.into(),
            lost: Drops(last.lost.into()),
            radio: last.radio,
            unsaid: Unsaid::default(),
            last_battery: None,
            rows: Vec::new(),
            update: ForOne::default(),
            by_hand: BTreeMap::new(),
            later: BTreeMap::new(),
            automatic: BTreeMap::new(),
            started,
            begun: Timestamp::now(),
            is_new: false,
            is_untold: false,
        };
        device.rows = device.see();
        device
    }

    fn see(&self) -> Vec<Row> {
        let mut rows =
            matter::rows(self.known.id, &self.known.name, &self.values, self.contact.state == State::Connected);
        for row in &mut rows {
            if let Some(name) = self.known.parts.get(&row.key) {
                row.name.clone_from(name);
            }
            if let Some(room) = &self.known.room {
                (row.room, row.floor) = (Some(room.name.clone()), room.floor.clone());
            }
            row.details.update.clone_from(&self.update.version);
            row.details.update_problem.clone_from(&self.update.problem);
            row.details.is_updating = self.update.is_going;
            row.details.is_stuck = self.contact.state == State::Silent && self.contact.is_there == Some(true);
            row.details.connecting_until = self.contact.heard.is_none().then(|| self.begun + TO_CONNECT);
            if self.contact.state != State::Connected {
                row.details.battery = row.details.battery.or(self.last_battery);
            }
            row.details.by_hand = self.by_hand.get(&row.key).cloned();
            if row.details.by_hand.is_some() {
                row.can.push(AUTOMATIC.into());
            }
            if !row.can.is_empty() {
                row.can.push(LATER.into());
                let of = |all: &BTreeMap<String, Vec<Later>>| all.get(&row.key).cloned().unwrap_or_default();
                row.details.later = Later::together(of(&self.later), &of(&self.automatic));
            }
        }
        rows
    }

    /// A device that came from somewhere else may never have answered here. Its battery is often the reason.
    fn remember_battery(&mut self, history: &History) {
        let of = self.known.id.to_string();
        let mut series = history.series(&of).into_iter();
        let Some(series) = series.find(|series| series.name.ends_with(BATTERY)) else { return };
        match history.last_known(&series) {
            Ok(last) => {
                self.last_battery = last.and_then(|last| last.reading.as_number());
            }
            Err(error) => tracing::debug!("The last battery level of a device can't be read: {error}"),
        }
    }

    /// What it calls itself.
    fn own_name(&self) -> &str {
        let own = [5, 3].into_iter().find_map(|name| self.values.text(0, matter::cluster::INFORMATION, name));
        own.unwrap_or(NEW)
    }

    /// The numbers of its maker and of the product.
    pub fn made(&self) -> (u16, u16) {
        let number = |name| {
            let value = self.values.get(0, matter::cluster::INFORMATION, name).and_then(Value::as_int);
            value.and_then(|value| u16::try_from(value).ok()).unwrap_or(0)
        };
        (number(2), number(4))
    }

    fn last(&self) -> Last {
        let values = self.values.0.iter().map(|(at, (value, since))| (*at, value.clone(), *since));
        Last {
            heard: self.heard,
            values: values.collect(),
            versions: (*self.versions).clone(),
            happened: self.happened.iter().cloned().collect(),
            lost: self.lost.0.iter().copied().collect(),
            radio: self.radio,
        }
    }

    fn remember(&mut self, happened: Happened) {
        happened::add(&mut self.happened, happened);
    }

    /// Looks at the device as the hub sees it, and says what is different.
    fn see_again(&mut self) -> Vec<News> {
        let rows = self.see();
        let changed: Vec<Row> = rows.iter().filter(|row| !self.rows.contains(row)).cloned().collect();
        let is_gone = |old: &&Row| rows.iter().all(|row| row.key != old.key);
        let gone: Vec<String> = self.rows.iter().filter(is_gone).map(|row| row.key.clone()).collect();
        self.rows = rows;
        let changed = (!changed.is_empty()).then_some(News::Changed { rows: changed });
        let gone = (!gone.is_empty()).then_some(News::Gone { keys: gone });
        changed.into_iter().chain(gone).collect()
    }

    /// When something happened. Few devices know what time it is. The others say how long after their start it was, and
    /// also how long ago that is now. Says as well whether it has only just happened.
    fn when(&self, at: Clock, heard: Timestamp) -> (Timestamp, bool) {
        let said = match at {
            Clock::Time(at) => i64::try_from(at).ok().and_then(|at| Timestamp::from_millisecond(at).ok()),
            Clock::SinceStart(after) => {
                let after = SignedDuration::from_millis(i64::try_from(after).unwrap_or(i64::MAX));
                self.started.and_then(|started| started.checked_add(after).ok())
            }
        };
        let said = said.filter(|said| *said <= heard + AHEAD).map(|said| said.min(heard));
        let since = Timestamp::try_from(self.contact.since).unwrap_or(heard);
        let is_connected = self.contact.state == State::Connected && heard.duration_since(since) > FRESH;
        // The clock of a device that has been on for a month may be off by a minute.
        let limit = if is_connected { AHEAD } else { FRESH };
        let is_fresh = said.map_or(is_connected, |said| heard.duration_since(said) <= limit);
        (said.unwrap_or(heard), is_fresh)
    }

    /// The name has changed. In code, the device keeps its name if a rule uses it.
    fn is_renamed(&mut self, rules: &Rules) {
        if self.known.in_code.as_ref().is_some_and(|name| !rules.uses(name)) {
            self.known.in_code = None;
        }
    }
}

impl SmartHome {
    /// Opens the smart home that is in this folder, or begins one.
    pub fn open(folder: &Path) -> Result<Self, SmartHomeError> {
        std::fs::create_dir_all(folder)?;
        let (store, history) = (Store::open(&folder.join(OPEN_FILES[0]))?, History::open(&folder.join(OPEN_FILES[1]))?);
        let secrets = Secrets::open(folder).map_err(|error| SmartHomeError::Safe(error.to_string()))?;
        let devices = store.all()?.into_iter().map(|(known, last)| {
            let mut device = Device::new(known, last);
            device.remember_battery(&history);
            device.rows = device.see();
            (device.known.id, device)
        });
        let devices = Mutex::new(devices.collect());
        let guests = Guests::open(store.guests()?, Timestamp::now());
        let (bridged, players) = (Bridged::load(&store), Players::new(&store));
        let (news, _) = broadcast::channel(1024);
        let home = Self(Arc::new(Inner {
            store,
            history,
            secrets,
            devices,
            matter: RwLock::default(),
            news,
            desk: Desk::default(),
            shelf: Shelf::default(),
            rules: Rules::default(),
            plans: Plans::default(),
            guests,
            players,
            bridged,
            wants_thread: Notify::new(),
            looks: Notify::new(),
            network: Mutex::default(),
            import: Import::default(),
            folder: folder.to_owned(),
        }));
        home.assemble();
        Ok(home)
    }

    /// The keys of its networks.
    pub fn secrets(&self) -> &Secrets {
        &self.0.secrets
    }

    /// Returns when somebody adds a device that may need the Thread network.
    pub async fn wants_thread(&self) {
        self.0.wants_thread.notified().await;
    }

    pub(crate) fn tell(&self, news: News) {
        let _ = self.0.news.send(news);
    }

    /// Adds devices that belong to this home already, by their numbers in its Matter network. Those that are known get the
    /// name.
    pub fn take_over(&self, moves: &BTreeMap<u64, Moves>) -> Result<usize, SmartHomeError> {
        let mut devices = self.0.devices.lock();
        let mut all = Vec::new();
        for (node, Moves { name, room }) in moves {
            match devices.values_mut().find(|device| device.known.node == *node) {
                Some(device) => {
                    // Whoever has chosen a name here means that one.
                    if !device.known.is_named {
                        (device.known.name, device.known.is_named) = (name.clone(), true);
                    }
                    device.known.room.clone_from(room);
                    self.show(device);
                }
                None => {
                    let known = Known { room: room.clone(), ..Self::meet(*node, name, true) };
                    let device = Device::new(known, Last::default());
                    self.tell(News::Changed { rows: device.rows.clone() });
                    devices.insert(device.known.id, device);
                }
            }
        }
        all.extend(devices.values().map(|device| &device.known));
        self.0.store.keep(&all)?;
        Ok(all.len())
    }

    /// The device that has this number in the network.
    pub(crate) fn with_number(&self, node: u64) -> Option<Uuid> {
        self.0.devices.lock().values().find(|device| device.known.node == node).map(|device| device.known.id)
    }

    /// Adds what Home Assistant has recorded about these devices to their history. Says how many values that were.
    pub fn take_over_recorded(&self, file: &Path, entities: &[Entity]) -> Result<usize, RecordedError> {
        let known = |device: &Device| (device.known.node, device.known.id.to_string());
        // This takes long, and nobody waits for it.
        let devices = self.0.devices.lock().values().map(known).collect();
        let count = take_over(file, entities, &devices, &self.0.history)?;
        self.remember_batteries();
        Ok(count)
    }

    pub(crate) fn remember_batteries(&self) {
        for device in self.0.devices.lock().values_mut() {
            device.remember_battery(&self.0.history);
            self.show(device);
        }
    }

    fn meet(node: u64, name: &str, is_named: bool) -> Known {
        let (id, added_at) = (Uuid::now_v7(), Timestamp::now());
        Known {
            id,
            name: name.into(),
            is_named,
            parts: BTreeMap::new(),
            node,
            added_at,
            last_event: None,
            place: None,
            in_code: None,
            room: None,
        }
    }

    /// A new device belongs to the home now.
    pub(crate) fn welcome(&self, node: u64, name: Option<&str>) -> Result<Uuid, SmartHomeError> {
        let device = Device::new(Self::meet(node, name.unwrap_or(NEW), false), Last::default());
        self.0.store.keep(&[&device.known])?;
        let id = device.known.id;
        self.0.devices.lock().insert(id, device);
        tracing::info!(name, "Added a device");
        Ok(id)
    }

    /// Something is different with the software of a device.
    pub(crate) fn look_again(&self, id: Uuid) {
        let mut devices = self.0.devices.lock();
        let Some(device) = devices.get_mut(&id) else { return };
        device.update = self.0.shelf.there_is(device);
        device.is_untold = true;
        self.show(device);
    }

    /// Whether a new device has said what it is.
    pub(crate) fn has_spoken(&self, id: Uuid) -> bool {
        let devices = self.0.devices.lock();
        devices.get(&id).is_none_or(|device| device.contact.state == State::Connected && !device.rows.is_empty())
    }

    /// A device doesn't belong to the home any more.
    pub(crate) fn part_with(&self, id: Uuid) -> Result<(), SmartHomeError> {
        let mut devices = self.0.devices.lock();
        let Some(device) = devices.remove(&id) else { return refused(NO_LONGER) };
        if let Err(error) = self.0.store.remove(id, device.known.node) {
            devices.insert(id, device);
            return Err(error.into());
        }
        let (at, keys) = (Timestamp::now(), device.rows.into_iter().map(|row| row.key).collect::<Vec<_>>());
        self.0.history.silent(&id.to_string(), at);
        self.0.rules.gone(id);
        self.0.rules.hear(self.parts_are_now(&mut self.0.guests.all.lock(), &[], &keys, at));
        self.tell(News::Gone { keys });
        tracing::info!(name = device.known.name, "Removed a device");
        Ok(())
    }

    /// The numbers of all devices that were removed. They may not know it.
    pub fn removed(&self) -> Result<BTreeSet<u64>, SmartHomeError> {
        Ok(self.0.store.removed()?)
    }

    /// All devices in the Matter network, with what is known of each from before.
    pub fn nodes(&self) -> Vec<Node> {
        let devices = self.0.devices.lock();
        let node = |device: &Device| Node {
            number: device.known.node,
            last_event: device.known.last_event,
            place: device.known.place,
            versions: (*device.versions).clone(),
        };
        devices.values().map(node).collect()
    }

    /// Talks with the devices through this controller, and takes in what they say. Returns when it is gone, or when `until`
    /// has come.
    pub async fn live(
        &self,
        matter: Matter,
        mut heard: mpsc::UnboundedReceiver<Heard>,
        until: impl Future<Output = ()>,
    ) {
        let devices = matter.devices.clone();
        let unsaid = self.ask_unsaid(&devices);
        tokio::pin!(until, unsaid);
        *self.0.matter.write() = Some(matter);
        let (mut tell, mut keep) = (interval(TELL_EVERY), interval(KEEP_EVERY));
        for ticks in [&mut tell, &mut keep] {
            ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
        }
        loop {
            tokio::select! {
                one = heard.recv() => match one {
                    Some(one) => self.take(one, Timestamp::now()),
                    None => break,
                },
                () = &mut until => break,
                _ = tell.tick() => self.tell_who_looks(),
                _ = keep.tick() => {
                    self.remember_network();
                    self.keep();
                }
                never = &mut unsaid => match never {},
            }
        }
        while let Ok(one) = heard.try_recv() {
            self.take(one, Timestamp::now());
        }
        *self.0.matter.write() = None;
        self.keep();
    }

    /// Nobody is connected any more, because the home gets other keys.
    pub(crate) fn lets_go(&self) {
        for node in self.nodes() {
            self.take(Heard::Contact { node: node.number, contact: Contact::default() }, Timestamp::now());
        }
        self.keep();
    }

    fn take(&self, heard: Heard, at: Timestamp) {
        let node = match &heard {
            Heard::Said { node, .. } | Heard::Happened { node, .. } | Heard::Contact { node, .. } => *node,
        };
        let mut devices = self.0.devices.lock();
        let id = devices.values().find(|device| device.known.node == node).map(|device| device.known.id);
        let id = match id {
            Some(id) => id,
            // One of the hub's own, which isn't added yet or was just removed.
            None if node >= OWN_NUMBERS || matches!(heard, Heard::Contact { .. }) => return,
            None => {
                let device = Device::new(Self::meet(node, NEW, false), Last::default());
                let id = device.known.id;
                devices.insert(id, device);
                id
            }
        };
        let before = match &heard {
            Heard::Said { said, is_all: true, .. } => self.was_here_before(&mut devices, id, said, at),
            _ => None,
        };
        let Some(device) = devices.get_mut(&before.unwrap_or(id)) else { return };
        device.is_new = true;
        device.is_untold = true;
        match heard {
            Heard::Said { mut said, is_all, versions, .. } => {
                if is_all {
                    device.unsaid.connected(&device.values, &said, at);
                    said.extend(device.values.still(&versions, &said));
                }
                device.versions = versions;
                self.said(device, said, is_all, at);
            }
            Heard::Happened { happened, .. } => self.happened(device, happened, at),
            Heard::Contact { contact, .. } => self.contact(device, contact, at),
        }
        // It may have the new software now.
        device.update = self.0.shelf.there_is(device);
        self.show(device);
        if device.known.in_code.is_none() {
            self.name_in_code(&devices);
        }
    }

    /// A device that was reset and added again has another number, and says nothing about that. It's still the same one, so
    /// it goes on with its name, its room, its history and the automations, and isn't there twice. Returns which one it is,
    /// when it says for the first time who it is.
    fn was_here_before(
        &self,
        devices: &mut BTreeMap<Uuid, Device>,
        id: Uuid,
        said: &[Said],
        at: Timestamp,
    ) -> Option<Uuid> {
        devices.get(&id).filter(|new| new.values.identity().is_none())?;
        let identity = matter::Identity::in_report(said)?;
        let same =
            devices.values().filter(|one| one.known.id != id && one.values.identity().as_ref() == Some(&identity));
        // With several, or one that is there as well, its maker gives the same number to more than one device.
        let same: Vec<_> = same.map(|one| (one.known.id, one.contact.state == State::Connected)).collect();
        let [(before, false)] = same[..] else { return None };
        let (new, old) = (devices.remove(&id)?, devices.get_mut(&before)?);
        let node = old.known.node;
        let (place, last_event) = (new.known.place, new.known.last_event);
        let known = Known { node: new.known.node, place, last_event, ..old.known.clone() };
        if let Err(error) = self.0.store.merge(&known, id, node) {
            tracing::error!(%error, "A device that is back stays there twice");
            devices.insert(id, new);
            return None;
        }
        tracing::info!(name = known.name, "A device was added again, and goes on as it was");
        (old.known, old.radio, old.begun) = (known, new.radio, new.begun);
        // What it said was before the reset.
        (old.values, old.versions, old.started) = (Values::default(), Arc::default(), None);
        self.contact(old, new.contact, at);
        let keys: Vec<String> = new.rows.into_iter().map(|row| row.key).collect();
        self.0.rules.gone(id);
        self.0.rules.hear(self.parts_are_now(&mut self.0.guests.all.lock(), &[], &keys, at));
        self.tell(News::Gone { keys });
        if let Some(matter) = &*self.0.matter.read() {
            matter.devices.forget(node);
        }
        Some(before)
    }

    /// Tells the hub and the rules what is different about a device. Nobody else can change anything meanwhile, so news come
    /// in the order in which they are true.
    pub(crate) fn show(&self, device: &mut Device) {
        let news = device.see_again();
        if news.is_empty() {
            return;
        }
        let gone = news.iter().flat_map(|one| if let News::Gone { keys } = one { keys.clone() } else { Vec::new() });
        let gone: Vec<String> = gone.collect();
        news.into_iter().for_each(|one| self.tell(one));
        let lamps = self.parts_are_now(&mut self.0.guests.all.lock(), &device.rows, &gone, Timestamp::now());
        self.0.rules.hear(told(device).into_iter().chain(lamps).collect());
    }

    /// Takes in what a device says or repeats.
    pub(crate) fn said(&self, device: &mut Device, said: Vec<Said>, repeats: bool, at: Timestamp) {
        device.heard = Some(at);
        let id = device.known.id.to_string();
        for said in said {
            for (series, reading) in matter::readings(&id, &said) {
                // What is the same as before is nothing new.
                let is_known = || self.0.history.latest(&series).is_some_and(|last| last.reading == reading);
                if !(repeats && is_known()) {
                    self.0.history.record(&series, at, reading);
                }
            }
            device.started = runs_since(said.attribute, &said.value, at).or(device.started);
            device.values.take(said, at);
        }
        if !device.known.is_named && device.known.name != device.own_name() {
            device.known.name = device.own_name().to_owned();
            device.is_renamed(&self.0.rules);
        }
    }

    fn happened(&self, device: &mut Device, happened: Vec<Event>, at: Timestamp) {
        device.heard = Some(at);
        let id = device.known.id.to_string();
        for event in happened {
            let (when, is_fresh) = device.when(event.at, at);
            let (series, happened) = matter::happened(&id, &event, when);
            tracing::debug!(
                name = device.known.name,
                what = happened.name,
                part = event.endpoint,
                is_fresh,
                "Happened"
            );
            for what in matter::press(&device.values, &event).iter().filter(|_| is_fresh) {
                self.0.rules.happened(device.known.id, event.endpoint, what);
            }
            let more = match &happened.value {
                Json::Null => Reading::YesOrNo(true),
                more => Reading::Parts(more.to_string().into()),
            };
            self.0.history.record(&series, happened.at, more);
            device.known.last_event = device.known.last_event.max(Some(event.number));
            device.remember(happened);
        }
        // Whoever starts again too early would hear all of it once more.
        if let Err(error) = self.0.store.keep(&[&device.known]) {
            tracing::error!(%error, "What happened at a device isn't kept");
        }
    }

    fn contact(&self, device: &mut Device, contact: Contact, at: Timestamp) {
        let (was, is) = (device.contact.state == State::Connected, contact.state == State::Connected);
        let heard = contact.heard.and_then(|heard| Timestamp::try_from(heard).ok());
        device.heard = device.heard.max(heard);
        device.contact = contact;
        let (now, name) = (&device.contact, &device.known.name);
        let address = now.place.map(|place| place.address.to_string());
        // Only the first time, because a device can be off for months.
        if let Some(problem) = now.problem.as_ref().filter(|_| now.failed == 1) {
            tracing::info!(name, address, "Can't connect: {problem}");
        } else if let Some(problem) = now.problem.as_ref().filter(|_| now.failed > 1) {
            tracing::debug!(name, address, failed = now.failed, "Can't connect: {problem}");
        }
        if is {
            device.known.place = device.contact.place.or(device.known.place);
        }
        if was == is {
            return;
        }
        let id = device.known.id.to_string();
        // Its values were true for as long as it was heard, and not until somebody noticed that it's gone.
        let at = if is { at } else { device.heard.unwrap_or(at).min(at) };
        if !is {
            self.0.history.silent(&id, at);
            if self.is_in_thread() {
                device.lost.lost(at);
            }
        }
        let connected = Series { device: id, name: CONNECTED.into(), unit: None, kind: Kind::Holds };
        self.0.history.record(&connected, at, Reading::YesOrNo(is));
        let (name, node) = (&device.known.name, device.known.node);
        tracing::info!(name, node, address, "{}", if is { "Connected" } else { "Connection lost" });
    }

    fn tell_who_looks(&self) {
        for (id, device) in self.0.devices.lock().iter_mut() {
            if std::mem::take(&mut device.is_untold) {
                self.tell(News::Said { device: *id });
            }
        }
        self.watch_network();
    }

    /// Copies the files that nobody else can read while they are open here. They are the same as if the program had ended.
    pub fn copy_to(&self, folder: &Path) -> Result<(), SmartHomeError> {
        self.keep();
        self.keep_saved();
        self.0.store.copy_to(&folder.join(OPEN_FILES[0]))?;
        Ok(self.0.history.copy_to(&folder.join(OPEN_FILES[1]))?)
    }

    /// Writes down what the devices last said.
    pub fn keep(&self) {
        self.0.guests.keep(&self.0.store);
        let mut devices = self.0.devices.lock();
        let new: Vec<_> = devices.values().filter(|device| device.is_new).collect();
        if new.is_empty() {
            return;
        }
        let new: Vec<_> = new.into_iter().map(|device| (&device.known, device.last())).collect();
        match self.0.store.keep_last(&new) {
            Ok(()) => devices.values_mut().for_each(|device| device.is_new = false),
            Err(error) => tracing::error!(%error, "What the devices last said isn't kept"),
        }
    }

    /// Everything as it is now, and what changes from then on.
    pub fn follow(&self) -> (Vec<Row>, broadcast::Receiver<News>) {
        // Nothing can change in between.
        let devices = self.0.devices.lock();
        let mut rows: Vec<Row> = devices.values().flat_map(|device| device.rows.iter().cloned()).collect();
        let guests = self.0.guests.all.lock();
        // The hub knows the others better.
        rows.extend(guests.values().filter(|one| !one.known.is_of_hub()).map(Visitor::row));
        let news = self.0.news.subscribe();
        drop(guests);
        // What the rules make may come once more in the news, and that's no harm.
        rows.extend(self.0.rules.rows());
        (rows, news)
    }

    /// How those with such a key are now, wherever they come from.
    pub(crate) fn every_row(&self, is_meant: impl Fn(&str) -> bool) -> BTreeMap<String, Row> {
        let devices = self.0.devices.lock();
        let of_devices = devices.values().flat_map(|device| &device.rows).filter(|row| is_meant(&row.key)).cloned();
        let mut rows: Vec<Row> = of_devices.collect();
        drop(devices);
        let guests = self.0.guests.all.lock();
        rows.extend(guests.values().filter(|one| is_meant(&one.known.guest.row.key)).map(Visitor::row));
        drop(guests);
        rows.extend(self.0.rules.rows().into_iter().filter(|row| is_meant(&row.key)));
        rows.into_iter().map(|row| (row.key.clone(), row)).collect()
    }

    /// What rules wanted to tell somebody while no hub was there.
    pub fn messages(&self) -> Vec<News> {
        self.0.rules.take_messages()
    }

    /// Everything about one device. What it doesn't tell by itself comes a moment later, as news.
    pub fn look(&self, id: Uuid) -> Result<Inside, SmartHomeError> {
        let mut devices = self.0.devices.lock();
        let Some(device) = devices.get_mut(&id) else {
            let made = self.0.rules.look(id).or_else(|| self.0.guests.look(id));
            return made.map_or_else(|| refused(NO_LONGER), Ok);
        };
        if device.unsaid.is_looked_at(Timestamp::now()) {
            self.0.looks.notify_one();
        }
        let mut about = matter::about(&device.values);
        let added = device.known.added_at;
        about.push(Fact::new("Added", added.strftime("%-d %B %Y").to_string()));
        Ok(Inside {
            name: device.known.name.clone(),
            about,
            firmware: self.0.shelf.about(device),
            contact: contact_now(
                &device.contact,
                device.heard,
                device.rows.iter().find_map(|row| row.details.battery),
            ),
            values: matter::values(&device.values),
            happened: device.happened.iter().rev().cloned().collect(),
        })
    }

    /// What one value of a device was over a time.
    pub fn graph(&self, id: Uuid, ask: &AskGraph) -> Result<Graph, SmartHomeError> {
        let (name, sides) = match self.0.devices.lock().get(&id) {
            Some(device) => name_of(device, &ask.key),
            None => match self.0.rules.look(id).or_else(|| self.0.guests.look(id)) {
                Some(made) => named(made.values, &ask.key).unwrap_or_default(),
                None => return refused(NO_LONGER),
            },
        };
        let device = id.to_string();
        // A value that has got another unit has two of them, and the last one counts.
        let known = self.0.history.series(&device).into_iter().filter(|series| series.name == ask.key);
        let known = known.filter_map(|series| Some((self.0.history.latest(&series)?, series)));
        let Some((last, series)) = known.max_by_key(|(last, _)| last.at) else {
            return Ok(Graph { name, sides, ..Graph::default() });
        };
        let columns = ask.columns.min(MOST_COLUMNS) as usize;
        let columns = self.0.history.graph(&series, ask.from, ask.to, columns)?;
        let mut moments = self.0.history.moments(&series, ask.from, ask.to, MOST_MOMENTS + 1)?;
        if moments.len() > MOST_MOMENTS {
            moments.clear();
        } else if series.kind != Kind::Happens
            && let Some(before) = self.0.history.at(&series, ask.from)?
            // One that begins together with the graph is there already.
            && moments.first().is_none_or(|first| first.at > before.at)
        {
            moments.insert(0, before);
        }
        // When the device went away, nobody knows what the value is.
        let shown = moments.iter().rev().chain([&last]).find(|moment| moment.reading != Reading::Silence);
        let shows = match shown.map(|moment| &moment.reading) {
            _ if series.kind == Kind::Happens => GraphKind::Events,
            Some(Reading::YesOrNo(_)) => GraphKind::YesOrNo,
            Some(Reading::Text(_) | Reading::Parts(_)) => GraphKind::Words,
            _ => GraphKind::Numbers,
        };
        let columns = columns.into_iter().map(|column| GraphColumn {
            numbers: column.numbers.map(|numbers| [numbers.lowest, numbers.highest, numbers.average]),
            count: column.count,
        });
        Ok(Graph {
            name,
            shows,
            columns: columns.collect(),
            moments: moments.into_iter().map(moment).collect(),
            unit: series.unit.as_deref().and_then(symbol),
            last: Some(moment(last)),
            sides,
        })
    }

    /// Gives a part of a device another name, or without one, the name that it came with.
    pub fn rename(&self, row: &str, name: &str) -> Result<(), SmartHomeError> {
        let name = name.trim();
        if self.rename_player(row, name)? {
            return Ok(());
        }
        let mut devices = self.0.devices.lock();
        let device = part_of(row).and_then(|(id, _)| devices.get_mut(&id));
        let Some(device) = device else { return self.not_ours(|_, one| one.key == row, "Change its name there.") };
        if device.rows.len() < 2 {
            device.known.is_named = !name.is_empty();
            device.known.name = if name.is_empty() { device.own_name() } else { name }.to_owned();
            device.known.parts.clear();
            device.is_renamed(&self.0.rules);
        } else if name.is_empty() {
            device.known.parts.remove(row);
        } else {
            device.known.parts.insert(row.into(), name.into());
        }
        self.0.store.keep(&[&device.known])?;
        self.show(device);
        self.name_in_code(&devices);
        Ok(())
    }

    /// Has a part of a device do something for somebody. Returns when the device has said that it does it.
    pub async fn order(&self, row: &str, command: &Command) -> Result<(), SmartHomeError> {
        self.order_as(row, command, APP).await
    }

    /// The same, with what the history says about who started it.
    pub(crate) async fn order_as(&self, row: &str, command: &Command, by: &'static str) -> Result<(), SmartHomeError> {
        if command.name == AUTOMATIC {
            return self.0.rules.automatic(row, || self.remember(row, command, by, None));
        }
        // What an automation makes has its own plans.
        if let Some(done) = self.act(row, command).await {
            return done;
        }
        if command.name == LATER {
            return self.plan(row, command);
        }
        if let Some(done) = self.order_appliance(row, command, by).await {
            return done;
        }
        self.order_by(row, command, false, by).await?;
        self.0.rules.by_hand(row, command);
        Ok(())
    }

    /// A part of a device is set by hand while a rule wants something else, or it isn't any more.
    pub(crate) fn is_by_hand(&self, row: &str, by_hand: Option<ByHand>) {
        let Some((id, _)) = part_of(row) else { return self.made_is_by_hand(row, by_hand) };
        let mut devices = self.0.devices.lock();
        let Some(device) = devices.get_mut(&id) else { return self.guest_is_by_hand(id, by_hand) };
        match by_hand {
            Some(by_hand) => drop(device.by_hand.insert(row.into(), by_hand)),
            None => drop(device.by_hand.remove(row)),
        }
        self.show(device);
    }

    /// Automations will want this of a part of a device, if nothing happens until then.
    pub(crate) fn will_want(&self, row: &str, automatic: Vec<Later>) {
        let Some((id, _)) = part_of(row) else { return self.made_will_want(row, automatic) };
        let mut devices = self.0.devices.lock();
        let Some(device) = devices.get_mut(&id) else {
            return self.change_guest(id, |visitor| visitor.automatic = automatic);
        };
        match automatic.is_empty() {
            true => drop(device.automatic.remove(row)),
            false => drop(device.automatic.insert(row.into(), automatic)),
        }
        self.show(device);
    }

    /// Shows what is planned now for a part of a device.
    pub(crate) fn has_plans(&self, row: &str) {
        let Some((id, _)) = part_of(row) else { return };
        let later = self.0.plans.of(row);
        let mut devices = self.0.devices.lock();
        let Some(device) = devices.get_mut(&id) else { return self.guest_has_plans(id, later) };
        device.later.insert(row.into(), later);
        self.show(device);
    }

    /// The same for a rule, or for somebody if it's none. It goes into the history of the device, with how it went.
    pub(crate) async fn order_by(
        &self,
        row: &str,
        command: &Command,
        stays_off: bool,
        by: &str,
    ) -> Result<(), SmartHomeError> {
        let done = self.order_now(row, command, stays_off).await;
        if done.is_err() {
            self.settle(Some(row));
        }
        // Nobody looks for each press of a button later.
        if !IN_PASSING.contains(&&*command.name) {
            let problem = done.as_ref().err().map(ToString::to_string);
            self.remember(row, command, by, problem.as_deref());
        }
        done
    }

    /// Writes down what was wanted of a device.
    pub(crate) fn remember(&self, row: &str, command: &Command, by: &str, problem: Option<&str>) {
        let Some((id, part)) = part_of(row) else { return };
        let at = Timestamp::now();
        let (series, happened) = Wanted { command, by, problem }.happened(&id.to_string(), part, at);
        let reading = Reading::Parts(happened.value.to_string().into());
        if let Some(device) = self.0.devices.lock().get_mut(&id) {
            device.remember(happened);
            (device.is_new, device.is_untold) = (true, true);
        } else if let Some(guest) = self.0.guests.all.lock().get_mut(&id) {
            guest.remember(happened);
        } else {
            return;
        }
        self.0.history.record(&series, at, reading);
    }

    async fn order_now(&self, row: &str, command: &Command, stays_off: bool) -> Result<(), SmartHomeError> {
        let Some((id, endpoint)) = part_of(row) else { return refused(NO_LONGER) };
        self.wait_for_power(row).await;
        self.expect(row, command);
        match self.0.guests.is_player(id) {
            Some(true) => return self.order_player(id, command).await,
            Some(false) => return self.ask_hub(id, command).await,
            None => {}
        }
        let (node, name, orders) = {
            let devices = self.0.devices.lock();
            let Some(device) = devices.get(&id) else { return refused(NO_LONGER) };
            let orders = matter::orders(&device.values, endpoint, command, stays_off);
            (device.known.node, device.known.name.clone(), orders)
        };
        if orders.is_empty() {
            return refused(format!("{name} can't do this"));
        }
        let Some(matter) = self.0.matter.read().clone() else { return refused("The smart home is still starting") };
        for order in orders {
            if let Err(error) = carry_out(&matter, node, order).await {
                return refused(format!("{name}: {error}"));
            }
        }
        Ok(())
    }

    /// A device that is on turns itself off after this time, unless it hears this again until then. Fails if it can't do
    /// that. One that doesn't answer hears it the next time.
    pub(crate) async fn turns_off_alone(&self, row: &str, time: Duration) -> Result<(), SmartHomeError> {
        let Some((id, endpoint)) = part_of(row) else { return Ok(()) };
        let cannot = |name: &str| refused(format!("{name} can't turn itself off, so it stays on if the hub stops"));
        let (node, order) = {
            let devices = self.0.devices.lock();
            let Some(device) = devices.get(&id) else {
                let guest = self.0.guests.all.lock().get(&id).map(|guest| guest.known.guest.row.name.clone());
                return guest.map_or(Ok(()), |name| cannot(&name));
            };
            let Some(order) = matter::stays_on(&device.values, endpoint, time) else {
                return cannot(&device.known.name);
            };
            (device.known.node, order)
        };
        let Some(matter) = self.0.matter.read().clone() else { return Ok(()) };
        if let Err(error) = carry_out(&matter, node, order).await {
            tracing::debug!(%error, row, "A device hasn't heard that it may stay on");
        }
        Ok(())
    }
}

async fn carry_out(matter: &Matter, node: u64, order: Order) -> Result<(), MatterError> {
    match order {
        Order::Command { endpoint, cluster, command, fields, is_timed } => {
            matter.devices.command((node, endpoint, cluster, command), fields, is_timed).await.map(drop::<Value>)
        }
        Order::Write(attribute, value) => matter.devices.write(node, vec![(attribute, value)]).await,
    }
}

impl Drop for Inner {
    fn drop(&mut self) {
        let new = self.devices.get_mut().values().filter(|device| device.is_new);
        let new: Vec<_> = new.map(|device| (&device.known, device.last())).collect();
        if !new.is_empty()
            && let Err(error) = self.store.keep_last(&new)
        {
            tracing::error!(%error, "What the devices last said isn't kept");
        }
        self.guests.keep(&self.store);
    }
}

/// What a value or an event is called, without what it belongs to, and its words for no and yes.
type Named = (String, Option<[String; 2]>);

fn named(values: Vec<ValueNow>, key: &str) -> Option<Named> {
    values.into_iter().find(|value| value.key == key).map(|value| (value.name, value.sides))
}

fn name_of(device: &Device, key: &str) -> Named {
    if key == CONNECTED {
        return ("Connected".into(), None);
    }
    let event = || device.happened.iter().find(|happened| happened.key == key).map(|happened| happened.name.clone());
    named(matter::values(&device.values), key).or_else(|| Some((event()?, None))).unwrap_or_default()
}

fn moment(at: Moment) -> GraphMoment {
    GraphMoment { at: at.at, is_gone: at.reading == Reading::Silence, value: written(&at.reading) }
}

pub(crate) fn written(reading: &Reading) -> Json {
    match reading {
        Reading::Silence | Reading::Nothing => Json::Null,
        Reading::YesOrNo(value) => (*value).into(),
        Reading::Whole(value) => (*value).into(),
        Reading::Number(value) => (*value).into(),
        Reading::Text(value) => value.as_ref().into(),
        Reading::Parts(value) => serde_json::from_str(value).unwrap_or_default(),
    }
}

/// Such as `Carbon dioxide` for `carbon_dioxide`.
pub(crate) fn capitalized(name: &str) -> String {
    let mut words = name.replace('_', " ");
    if let Some(first) = words.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    words
}

/// Which device a row is of, and which part of it.
pub(crate) fn part_of(row: &str) -> Option<(Uuid, u16)> {
    let mut parts = row.split('/');
    Some((parts.next()?.parse().ok()?, parts.next()?.parse().ok()?))
}

/// How people write the unit of a series. Those of virtual devices are written like this already.
pub(crate) fn symbol(unit: &str) -> Option<String> {
    let known: Result<hub_matter_standard::Unit, _> = serde_json::from_value(unit.into());
    Some(known.map_or(unit, |unit| unit.symbol()).to_owned()).filter(|symbol| !symbol.is_empty())
}

fn contact_now(contact: &Contact, heard: Option<Timestamp>, battery: Option<f64>) -> ContactNow {
    let is_missing = || format!("It isn't in the network. {}", check_its_power(battery).trim_end_matches('.'));
    let time = |time: SystemTime| Timestamp::try_from(time).unwrap_or_default();
    let mut way = vec![Fact::new("Protocol", "Matter")];
    if let Some(place) = &contact.place {
        way.push(Fact::new("Address", place.address.to_string()));
        if let Some(idle) = place.pace.idle.filter(|_| place.pace.sleeps()) {
            way.push(Fact::new("Wake-up interval", format!("{} s", f64::from(idle) / 1000.)));
        }
    }
    if let Some(every) = contact.every {
        way.push(Fact::new("Report interval", format!("{every} s")));
    }
    ContactNow {
        state: match contact.state {
            State::Connected => ContactState::Connected,
            State::Connecting => ContactState::Connecting,
            State::Silent => ContactState::Silent,
            State::NotFound => ContactState::Missing,
        },
        since: time(contact.since),
        heard,
        failed: contact.failed,
        problem: match contact.is_there.filter(|_| contact.state == State::Silent) {
            Some(true) => {
                Some(format!("It's still in the network but isn't responding. {}", RESTART_IT.trim_end_matches('.')))
            }
            Some(false) => Some(is_missing()),
            None if contact.state == State::NotFound && contact.problem.is_none() => Some(is_missing()),
            None => contact.problem.as_ref().map(ToString::to_string),
        },
        way,
    }
}
