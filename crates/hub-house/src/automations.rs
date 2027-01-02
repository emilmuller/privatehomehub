//! The rules of the home next to its devices (`hub-automations`), and the devices that the rules make.
//!
//! The hub sends the files, and they stay here, so that everything goes on while the hub is updated or broken. The rules
//! run in a thread of their own. They hear of each change of a device, and what they want goes through [`Doors`].

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, VecDeque, hash_map::Entry},
    sync::{
        Arc, Weak,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use futures::{StreamExt, stream::FuturesUnordered};
use hub_automations::{
    Acted, Ahead, Around, Automations, Described, Layout, Order, Origin, Prices, Recall, RuleFile, Shown, Spot, Told,
    WeatherHour,
};
use hub_history::{Kind, Reading, Series};
use hub_house_line::{InCode, News, Place, Rooms, Row, RuleLine, RulesNow};
use hub_protocol::house::{
    AUTOMATIC, ByAutomation, ByHand, Command, Contact, ContactState, Fact, Happened, Inside, LATER, Later, ValueNow,
};
use jiff::{Timestamp, tz::TimeZone};
use parking_lot::{Mutex, RwLock};
use serde::Deserialize;
use serde_json::{Map, Value as Json, json};
use tokio::{
    runtime::Handle,
    sync::{mpsc, oneshot},
    time::{MissedTickBehavior, interval},
};
use uuid::Uuid;

use crate::{
    SmartHome, SmartHomeError, electricity, happened,
    home::{CONNECTED, Device, Inner, NEW, NO_LONGER, capitalized, part_of, refused},
    weather::{self, WEATHER},
};

/// So many of the last things that the rules of a file did are kept.
const LINES: usize = 30;
/// So many messages wait while no hub is there.
const MESSAGES: usize = 50;
/// What the rules keep is written after this, and whoever looks at them hears of something new as often.
const LOOK_EVERY: Duration = Duration::from_secs(1);
/// What started something that a person or the assistant did.
pub(crate) const APP: &str = "App";
/// For what somebody has planned in the app, when it's time.
pub(crate) const PLAN: &str = "Schedule";
const FILES: &str = "files";
const PLACE: &str = "place";
const ROOMS: &str = "rooms";

#[derive(Default)]
pub(crate) struct Rules {
    run: RwLock<Option<Automations>>,
    files: RwLock<Vec<RuleFile>>,
    zone: RwLock<Option<TimeZone>>,
    /// Latitude and longitude of the home.
    at: RwLock<Option<(f64, f64)>>,
    /// The weather at home, for as long as the forecast says it.
    pub weather: RwLock<Vec<WeatherHour>>,
    /// What electricity costs, and what it cost in the last weeks.
    pub electricity: RwLock<Prices>,
    pub layout: RwLock<Layout>,
    /// Somebody looks at what a change would do. One after the other, because each takes a processor for some seconds.
    pub previews: tokio::sync::Mutex<()>,
    /// The devices that they make, by the key of the first row.
    made: Mutex<BTreeMap<String, Made>>,
    saved: Mutex<Saved>,
    lines: Mutex<Lines>,
    /// The files with news that nobody was told yet.
    untold: Mutex<BTreeSet<String>>,
    /// Messages that no hub has heard yet.
    messages: Mutex<VecDeque<News>>,
    /// The parts of devices that can't turn themselves off although the rules of a file want that.
    cannot: Mutex<BTreeSet<(String, String)>>,
    /// Names in code are being found.
    is_naming: AtomicBool,
}

/// What the rules have kept, and what of it isn't written yet.
#[derive(Default)]
struct Saved {
    all: BTreeMap<String, Map<String, Json>>,
    new: BTreeMap<(String, String), Option<Json>>,
}

/// What the rules did last.
#[derive(Default)]
struct Lines {
    /// By file, the newest last. The numbers go up.
    of: BTreeMap<String, VecDeque<(u64, RuleLine)>>,
    last: u64,
    /// What isn't written yet, and what is to be forgotten.
    new: BTreeMap<(String, u64), Option<RuleLine>>,
}

impl Lines {
    fn add(&mut self, line: RuleLine) {
        self.last += 1;
        let file = line.file.clone().unwrap_or_default();
        self.new.insert((file.clone(), self.last), Some(line.clone()));
        let of = self.of.entry(file.clone()).or_default();
        of.push_back((self.last, line));
        while of.len() > LINES
            && let Some((number, _)) = of.pop_front()
        {
            self.new.insert((file.clone(), number), None);
        }
    }
}

/// A virtual device, or a value of the home that people can change.
struct Made {
    /// It comes from the key, so that it stays the same.
    id: Uuid,
    file: String,
    rows: Vec<Row>,
    values: Vec<ValueNow>,
    /// The rows that somebody set by hand while another automation wants something else.
    by_hand: BTreeMap<String, ByHand>,
    /// What another automation will want of a row.
    automatic: BTreeMap<String, Vec<Later>>,
    happened: VecDeque<Happened>,
    /// Since when it answers, or doesn't.
    since: Timestamp,
    is_untold: bool,
}

impl Made {
    fn is_there(&self) -> bool {
        self.rows.iter().any(|row| row.reachable)
    }

    fn name(&self) -> &str {
        self.rows.first().map(|row| row.name.as_str()).unwrap_or_default()
    }

    fn look(&self) -> Inside {
        Inside {
            name: self.name().to_owned(),
            about: vec![Fact::new("Type", "Virtual device"), Fact::new("Automation", self.file.clone())],
            contact: Contact {
                state: if self.is_there() { ContactState::Connected } else { ContactState::Missing },
                since: self.since,
                heard: self.values.iter().map(|value| value.at).max(),
                failed: 0,
                problem: (!self.is_there()).then(|| "The automation that makes this device isn't running".into()),
                way: Vec::new(),
            },
            firmware: None,
            values: self.values.clone(),
            happened: self.happened.iter().rev().cloned().collect(),
        }
    }
}

/// Something that somebody or a rule wanted from a device, for its history.
pub(crate) struct Wanted<'a> {
    pub command: &'a Command,
    /// In words for people.
    pub by: &'a str,
    pub problem: Option<&'a str>,
}

impl Wanted<'_> {
    /// How it goes into the history of a device.
    pub fn happened(&self, device: &str, part: u16, at: Timestamp) -> (Series, Happened) {
        let mut value = json!({ "Command": in_words(self.command), "Started by": self.by });
        if let Some(problem) = self.problem {
            value["Problem"] = problem.into();
        }
        let key = format!("{part}/command");
        let series = Series { device: device.into(), name: key.clone(), unit: None, kind: Kind::Happens };
        (series, Happened { key, part, group: "Control".into(), name: "Command".into(), value, at })
    }
}

/// Such as `Target 21`.
pub(crate) fn in_words(Command { name, to }: &Command) -> String {
    let words = capitalized(name);
    match to {
        Json::Null => words,
        Json::String(to) => format!("{words} {to}"),
        to => format!("{words} {to}"),
    }
}

/// What the rules reach. They must not keep the home from ending.
struct Doors {
    home: Weak<Inner>,
    orders: mpsc::UnboundedSender<Errand>,
}

impl Doors {
    fn home(&self) -> Option<SmartHome> {
        self.home.upgrade().map(SmartHome)
    }
}

/// What the rules want of a device.
enum Errand {
    Order(Order),
    /// It turns itself off after this time, unless it hears this again.
    StayOn {
        file: String,
        row: String,
        time: Duration,
    },
}

impl Errand {
    fn row(&self) -> &str {
        match self {
            Self::Order(order) => &order.row,
            Self::StayOn { row, .. } => row,
        }
    }
}

impl Around for Doors {
    fn order(&self, order: Order) {
        let _ = self.orders.send(Errand::Order(order));
    }

    fn stay_on(&self, file: &str, row: &str, time: Duration) {
        let _ = self.orders.send(Errand::StayOn { file: file.into(), row: row.into(), time });
    }

    fn recall(&self, recall: Recall) {
        let Some(home) = self.home() else { return };
        // The history of a day takes a moment, and no rule has to wait for it.
        let work = move || {
            let rows = home.recall(&recall.row, recall.from, recall.until);
            if let Ok(run) = home.run() {
                run.recalled(recall, rows);
            }
        };
        if let Err(error) = std::thread::Builder::new().name("history".into()).spawn(work) {
            tracing::warn!(%error, "An automation can't look at the history");
        }
    }

    fn was_due(&self, row: &str, command: &Command) {
        if let Some(home) = self.home() {
            home.has_acted(row, command, PLAN, None);
        }
    }

    fn publish(&self, file: &str, rows: Vec<Row>, values: Vec<Shown>) {
        if let Some(home) = self.home() {
            home.made(file, rows, values);
        }
    }

    fn withdraw(&self, _: &str, keys: &[String]) {
        let (Some(home), Some(first)) = (self.home(), keys.first()) else { return };
        let mut all = home.0.rules.made.lock();
        let Some(made) = all.remove(first) else { return };
        home.0.history.silent(&made.id.to_string(), Timestamp::now());
        // Whoever never heard of one doesn't mind to hear that it's gone.
        home.tell(News::Gone { keys: made.rows.into_iter().map(|row| row.key).collect() });
    }

    fn saved(&self, file: &str) -> Map<String, Json> {
        self.home().and_then(|home| home.0.rules.saved.lock().all.get(file).cloned()).unwrap_or_default()
    }

    fn save(&self, file: &str, name: &str, value: Option<Json>) {
        let Some(home) = self.home() else { return };
        let mut saved = home.0.rules.saved.lock();
        let all = saved.all.entry(file.into()).or_default();
        match &value {
            Some(value) => drop(all.insert(name.into(), value.clone())),
            None => drop(all.remove(name)),
        }
        saved.new.insert((file.into(), name.into()), value);
    }

    fn by_hand(&self, row: &str, by_hand: Option<hub_automations::ByHand>) {
        let Some(home) = self.home() else { return };
        let public = |file: String| (!home.0.rules.is_private(&file)).then_some(file);
        let by_hand = by_hand.map(|hub_automations::ByHand { until, file, wants, by }| ByHand {
            until: until.and_then(|until| Timestamp::from_millisecond(until).ok()),
            automation: public(file),
            wants,
            by: by.map(|file| ByAutomation { file: public(file) }),
        });
        home.is_by_hand(row, by_hand);
    }

    fn looks_ahead(&self) -> bool {
        true
    }

    fn comes(&self, row: &str, next: &[Ahead]) {
        let Some(home) = self.home() else { return };
        let later = next.iter().filter_map(|Ahead { at, file, wants }| {
            let at = Timestamp::from_millisecond(*at).ok()?;
            Some(Later { automation: Some(file.clone()), ..Later::new(at, wants.clone()) })
        });
        home.will_want(row, later.collect());
    }

    fn tell(&self, file: &str, whom: &str, words: &str) {
        let Some(home) = self.home() else { return };
        let message = News::Message { file: file.into(), whom: whom.into(), words: words.into() };
        // Whoever begins to follow takes these first.
        let mut waiting = home.0.rules.messages.lock();
        if let Err(message) = home.0.news.send(message) {
            waiting.push_back(message.0);
            let too_many = waiting.len().saturating_sub(MESSAGES);
            waiting.drain(..too_many);
        }
    }

    fn log(&self, file: Option<&str>, is_problem: bool, words: &str) {
        let Some(home) = self.home() else { return };
        // Whoever looks after the hub reads its log, and what a personal automation says is only for its owner.
        if !file.is_some_and(|file| home.0.rules.is_private(file)) {
            match is_problem {
                true => tracing::warn!(rule = file, "{words}"),
                false => tracing::info!(rule = file, "{words}"),
            }
        }
        let (at, file) = (Timestamp::now(), file.map(str::to_owned));
        home.0.rules.note(RuleLine { at, file, is_problem, words: words.into(), ..RuleLine::default() });
    }

    fn offset(&self, at: i64) -> i32 {
        offset(&self.home().map_or_else(TimeZone::system, |home| home.0.rules.zone()), at)
    }
}

/// Whoever has set something by hand can have the rules decide again.
fn set_by_hand(row: &mut Row, by_hand: Option<ByHand>) {
    row.can.retain(|command| command != AUTOMATIC);
    row.can.extend(by_hand.is_some().then(|| AUTOMATIC.to_owned()));
    row.details.by_hand = by_hand;
}

/// How many minutes the clocks of a time zone are ahead of UTC.
pub(crate) fn offset(zone: &TimeZone, at: i64) -> i32 {
    zone.to_offset(Timestamp::from_millisecond(at).unwrap_or_default()).seconds() / 60
}

impl Rules {
    pub fn zone(&self) -> TimeZone {
        self.zone.read().clone().unwrap_or_else(TimeZone::system)
    }

    pub fn place(&self) -> Option<(f64, f64)> {
        *self.at.read()
    }

    pub fn files(&self) -> Vec<RuleFile> {
        self.files.read().clone()
    }

    /// Whoever looks after the hub sees in the log that they run. Nobody hears that somebody has personal ones.
    fn count(&self) {
        let count = self.files.read().iter().filter(|file| !file.is_private).count();
        tracing::info!(count, "Running the automations of the home");
    }

    /// The virtual devices and values of all files: which file it is, the id in the history, and how it is now.
    pub fn virtuals(&self) -> Vec<(String, Uuid, Vec<Row>, Vec<ValueNow>)> {
        self.made
            .lock()
            .values()
            .map(|made| (made.file.clone(), made.id, made.rows.clone(), made.values.clone()))
            .collect()
    }

    /// What each file has kept.
    pub fn saved(&self) -> BTreeMap<String, Map<String, Json>> {
        self.saved.lock().all.clone()
    }

    fn note(&self, line: RuleLine) {
        let file = line.file.clone();
        self.lines.lock().add(line);
        if let Some(file) = file {
            self.untold.lock().insert(file);
        }
    }

    /// Something is new about devices.
    pub fn hear(&self, devices: Vec<Told>) {
        if let Some(run) = &*self.run.read() {
            run.hear(devices);
        }
    }

    pub fn gone(&self, device: Uuid) {
        if let Some(run) = &*self.run.read() {
            run.gone(vec![device.to_string()]);
        }
    }

    /// These are gone, and others are in their place, all at once.
    pub fn replace(&self, gone: &[Uuid], devices: Vec<Told>) {
        if let Some(run) = &*self.run.read() {
            run.replace(gone.iter().map(Uuid::to_string).collect(), devices);
        }
    }

    pub fn happened(&self, device: Uuid, part: u16, what: &str) {
        if let Some(run) = &*self.run.read() {
            run.happened(device.to_string(), format!("{device}/{part}"), what.into());
        }
    }

    /// Somebody set something about a device, not a rule.
    pub fn by_hand(&self, row: &str, command: &Command) {
        if let Some(run) = &*self.run.read() {
            run.by_hand(row.into(), command.clone());
        }
    }

    /// The rules decide about a part of a device again. `begins` writes that down before one of them does something.
    pub fn automatic(&self, row: &str, begins: impl FnOnce()) -> Result<(), SmartHomeError> {
        let Some(run) = self.run.read().clone() else { return refused("The smart home is still starting") };
        begins();
        run.automatic(row.into());
        Ok(())
    }

    /// Whether code says this name. Then it can't change any more.
    pub fn uses(&self, name: &str) -> bool {
        self.files.read().iter().flat_map(|file| &file.devices).any(|used| used == name)
    }

    /// Everybody can see what happened at a device, but not what others call their own automations.
    pub fn started_by(&self, by: Option<&Origin>) -> String {
        match by {
            None => APP.into(),
            Some(by) if self.is_private(&by.file) => "A personal automation".into(),
            Some(by) => format!("Automation {}", by.file),
        }
    }

    fn rows_of(&self, file: &str) -> Vec<Row> {
        self.made.lock().values().filter(|made| made.file == file).flat_map(|made| made.rows.clone()).collect()
    }

    fn is_private(&self, file: &str) -> bool {
        self.files.read().iter().any(|one| one.name == file && one.is_private)
    }

    /// All rows of the devices that the rules make for everybody.
    pub fn rows(&self) -> Vec<Row> {
        let made = self.made.lock();
        made.values().filter(|made| !self.is_private(&made.file)).flat_map(|made| made.rows.iter().cloned()).collect()
    }

    pub fn look(&self, id: Uuid) -> Option<Inside> {
        self.made.lock().values().find(|made| made.id == id).map(Made::look)
    }

    /// The messages that nobody has heard yet.
    pub fn take_messages(&self) -> Vec<News> {
        self.messages.lock().drain(..).collect()
    }
}

/// A device as the rules see it, once it has a name in code.
pub(crate) fn told(device: &Device) -> Option<Told> {
    let known = &device.known;
    Some(Told {
        id: known.id.to_string(),
        name: known.name.clone(),
        known_as: known.in_code.clone()?,
        rows: device.rows.clone(),
    })
}

/// Always the same for a row.
pub(crate) fn id_of(key: &str) -> Uuid {
    let mut bytes = [0; 16];
    bytes.copy_from_slice(&blake3::hash(key.as_bytes()).as_bytes()[..16]);
    Uuid::new_v8(bytes)
}

pub(crate) fn reading(value: &Json, unit: Option<&str>) -> Reading {
    match value {
        Json::Null => Reading::Nothing,
        Json::Bool(value) => Reading::YesOrNo(*value),
        Json::Number(value) => match value.as_i64() {
            // What is measured is a whole number only by chance.
            Some(value) if unit.is_none() => Reading::Whole(value),
            _ => Reading::Number(value.as_f64().unwrap_or(f64::NAN)),
        },
        Json::String(value) => Reading::Text(value.as_str().into()),
        parts => Reading::Parts(parts.to_string().into()),
    }
}

impl SmartHome {
    /// Runs the rules from now on, until [`SmartHome::stop_rules`]. The devices that they make are there when this returns,
    /// and answer once their rules run.
    pub fn start_rules(&self) -> Result<(), SmartHomeError> {
        let Inner { store, rules, .. } = &*self.0;
        rules.saved.lock().all = store.saved()?;
        let mut lines = Lines::default();
        let mut cannot = BTreeSet::new();
        for (file, number, line) in store.lines()? {
            lines.last = lines.last.max(number);
            // See `stay_on`. Whoever reads it once knows it.
            if let (true, None, Some(row)) = (line.is_problem, &line.command, &line.row) {
                cannot.insert((file.clone(), row.clone()));
            }
            lines.of.entry(file).or_default().push_back((number, line));
        }
        (*rules.lines.lock(), *rules.cannot.lock()) = (lines, cannot);
        let place: Place = store.rules(PLACE)?.unwrap_or_default();
        let files: Vec<RuleFile> = store.rules(FILES)?.unwrap_or_default();
        rules.files.write().clone_from(&files);
        let (orders, wishes) = mpsc::unbounded_channel();
        let run = Automations::start(Doors { home: Arc::downgrade(&self.0), orders })?;
        run.place(place.at);
        let weather = weather::hours(&store.rules::<Vec<_>>(WEATHER)?.unwrap_or_default());
        run.weather(weather.clone());
        *rules.weather.write() = weather;
        let electricity = electricity::kept(store)?;
        run.electricity(electricity::lately(&electricity));
        *rules.electricity.write() = electricity;
        let layout: Layout = store.rules(ROOMS)?.unwrap_or_default();
        run.arrange(layout.clone());
        *rules.layout.write() = layout;
        (*rules.zone.write(), *rules.at.write()) = (zone(&place), place.at);
        {
            // Nothing can change in between.
            let devices = self.0.devices.lock();
            run.hear(devices.values().filter_map(told).chain(self.0.guests.told()).collect());
            run.files(files);
            *rules.run.write() = Some(run);
            self.name_in_code(&devices);
        }
        self.0.rules.count();
        self.load_plans()?;
        Handle::current().spawn(follow_orders(Arc::downgrade(&self.0), wishes));
        Ok(())
    }

    pub fn stop_rules(&self) {
        *self.0.rules.run.write() = None;
        for made in self.0.rules.made.lock().values() {
            self.0.history.silent(&made.id.to_string(), Timestamp::now());
        }
        self.keep_saved();
    }

    pub(crate) fn run(&self) -> Result<Automations, SmartHomeError> {
        self.0.rules.run.read().clone().map_or_else(|| refused("The smart home is still starting"), Ok)
    }

    /// Runs these files from now on, and only these.
    pub fn set_rules(&self, files: Vec<RuleFile>) -> Result<(), SmartHomeError> {
        let run = self.run()?;
        self.0.store.keep_rules(FILES, &files)?;
        let before = std::mem::replace(&mut *self.0.rules.files.write(), files.clone());
        let is_changed = |file: &&RuleFile| !(before.contains(file) && files.contains(file));
        let changed = before.iter().chain(&files).filter(is_changed).map(|file| file.name.clone());
        self.0.rules.untold.lock().extend(changed);
        self.tell_whose(&before, &files);
        run.files(files);
        self.0.rules.count();
        Ok(())
    }

    /// What a file makes comes and goes for everybody when somebody shares it or keeps it for themselves.
    fn tell_whose(&self, before: &[RuleFile], files: &[RuleFile]) {
        let was = |name: &str| before.iter().find(|file| file.name == name).map(|file| file.is_private);
        for file in files.iter().filter(|file| was(&file.name).is_some_and(|was| was != file.is_private)) {
            let rows = self.0.rules.rows_of(&file.name);
            if rows.is_empty() {
                continue;
            }
            self.tell(match file.is_private {
                true => News::Gone { keys: rows.into_iter().map(|row| row.key).collect() },
                false => News::Changed { rows },
            });
        }
    }

    pub fn set_place(&self, place: &Place) -> Result<(), SmartHomeError> {
        self.0.store.keep_rules(PLACE, place)?;
        (*self.0.rules.zone.write(), *self.0.rules.at.write()) = (zone(place), place.at);
        self.run()?.place(place.at);
        Ok(())
    }

    /// The rooms and floors of the home from now on. Each keeps its name in code for as long as a rule uses that.
    pub async fn set_rooms(&self, rooms: Rooms) -> Result<(), SmartHomeError> {
        let (run, before) = (self.run()?, self.0.rules.layout.read().clone());
        let Rooms { layout, places } = rooms;
        let floors = layout.floors.iter().map(|floor| (floor.id, floor.name.as_str(), None));
        let floors = self.name_spots(&run, floors, &before.floors, |file| &file.floors).await?;
        let rooms = layout.rooms.iter().map(|room| (room.id, room.name.as_str(), room.floor));
        let rooms = self.name_spots(&run, rooms, &before.rooms, |file| &file.rooms).await?;
        let layout = Layout { floors, rooms, places };
        if layout != before {
            self.0.store.keep_rules(ROOMS, &layout)?;
            self.0.rules.layout.write().clone_from(&layout);
            run.arrange(layout);
        }
        Ok(())
    }

    /// Finds a name in code for each that is new or is called differently now.
    async fn name_spots(
        &self,
        run: &Automations,
        all: impl Iterator<Item = (Uuid, &str, Option<Uuid>)>,
        before: &[Spot],
        used: impl Fn(&RuleFile) -> &[String],
    ) -> Result<Vec<Spot>, SmartHomeError> {
        let all: Vec<_> = {
            let files = self.0.rules.files.read();
            let known = |id: Uuid, name: &str| {
                let spot = before.iter().find(|spot| spot.id == id)?;
                let is_used = || files.iter().any(|file| used(file).contains(&spot.known_as));
                (spot.name == name || is_used()).then(|| spot.known_as.clone())
            };
            all.map(|(id, name, floor)| (id, name.to_owned(), floor, known(id, name))).collect()
        };
        let taken = all.iter().filter_map(|(.., known_as)| known_as.clone()).collect();
        let new: Vec<String> =
            all.iter().filter(|(.., known)| known.is_none()).map(|(_, name, ..)| name.clone()).collect();
        let (done, named) = oneshot::channel();
        run.names(new, taken, move |names| drop(done.send(names)));
        let mut named = named.await.or_else(|_| refused("The rules don't run right now"))?.into_iter();
        let spots = all.into_iter().filter_map(|(id, name, floor, known_as)| {
            Some(Spot { id, name, known_as: known_as.or_else(|| named.next())?, floor })
        });
        Ok(spots.collect())
    }

    pub async fn rules_now(&self) -> Result<RulesNow, SmartHomeError> {
        let (done, files) = oneshot::channel();
        self.run()?.overview(move |files| drop(done.send(files)));
        let mut files = files.await.or_else(|_| refused("The rules don't run right now"))?;
        for file in files.iter_mut().filter(|file| self.0.rules.is_private(&file.file)) {
            file.own = self.0.rules.rows_of(&file.file);
        }
        let mut lines: Vec<RuleLine> =
            self.0.rules.lines.lock().of.values().flatten().map(|(_, line)| line.clone()).collect();
        lines.sort_by_key(|line| line.at);
        Ok(RulesNow { files, lines })
    }

    /// How the devices are called in code, and what they can do there.
    pub async fn in_code(&self) -> Result<InCode, SmartHomeError> {
        let mut devices: Vec<Told> = self.0.devices.lock().values().filter_map(told).collect();
        devices.extend(self.0.guests.told());
        let names = devices.iter().filter_map(|told| Some((told.id.parse().ok()?, told.known_as.clone()))).collect();
        let (done, described) = oneshot::channel();
        self.run()?.describe(devices, move |described| drop(done.send(described)));
        let Described { types, parts } = described.await.or_else(|_| refused("The rules don't run right now"))?;
        let layout = self.0.rules.layout.read();
        let called = |spots: &[Spot]| spots.iter().map(|spot| (spot.id, spot.known_as.clone())).collect();
        Ok(InCode { names, parts, types, rooms: called(&layout.rooms), floors: called(&layout.floors) })
    }

    /// A plan as something that people can read, such as `Schedule: Mode Home on 2027-01-03 at 18:00`. Everything else stays
    /// the same.
    pub(crate) fn readable(&self, command: &Command) -> Command {
        if command.name != LATER {
            return command.clone();
        }
        let words = match Later::deserialize(&command.to) {
            Ok(Later { at, command, cancel, .. }) => {
                let at = at.to_zoned_datetime(self.0.rules.zone()).strftime("%Y-%m-%d at %H:%M");
                let what = if cancel { "Cancel schedule" } else { "Schedule" };
                format!("{what}: {} on {at}", in_words(&command))
            }
            Err(_) => "Cancel all schedules".into(),
        };
        Command::new(&words)
    }

    /// Somebody wants something from a device that a rule makes. None if there is none with this row.
    pub(crate) async fn act(&self, row: &str, command: &Command) -> Option<Result<(), SmartHomeError>> {
        let name = {
            let made = self.0.rules.made.lock();
            made.values().find(|made| made.rows.iter().any(|one| one.key == row))?.name().to_owned()
        };
        let (done, did) = oneshot::channel();
        match self.run() {
            Ok(run) => run.act(row.into(), command.clone(), move |did| {
                let _ = done.send(did);
            }),
            Err(error) => return Some(Err(error)),
        }
        let problem = match did.await {
            Ok(Acted::Done) => None,
            Ok(Acted::Failed(problem)) => Some(format!("{name} has a problem: {problem}")),
            Ok(Acted::Unknown) | Err(_) => Some(format!("{name} can't do this")),
        };
        self.has_acted(row, &self.readable(command), APP, problem.as_deref());
        Some(problem.map_or(Ok(()), refused))
    }

    /// Writes into the history of a device that a rule makes what it was told to do.
    fn has_acted(&self, row: &str, command: &Command, by: &str, problem: Option<&str>) {
        let mut all = self.0.rules.made.lock();
        let Some(made) = all.values_mut().find(|made| made.rows.iter().any(|one| one.key == row)) else { return };
        let at = Timestamp::now();
        let (series, happened) = Wanted { command, by, problem }.happened(&made.id.to_string(), 0, at);
        self.0.history.record(&series, at, Reading::Parts(happened.value.to_string().into()));
        happened::add(&mut made.happened, happened);
        made.is_untold = true;
    }

    /// The same as [`SmartHome::is_by_hand`] for what a rule makes.
    pub(crate) fn made_is_by_hand(&self, key: &str, by_hand: Option<ByHand>) {
        let mut all = self.0.rules.made.lock();
        let Some(made) = all.values_mut().find(|made| made.rows.iter().any(|row| row.key == key)) else { return };
        match &by_hand {
            Some(by_hand) => drop(made.by_hand.insert(key.into(), by_hand.clone())),
            None => drop(made.by_hand.remove(key)),
        }
        let Some(row) = made.rows.iter_mut().find(|row| row.key == key) else { return };
        set_by_hand(row, by_hand);
        let changed = row.clone();
        self.tell_made(&made.file, changed);
    }

    /// The same as [`SmartHome::will_want`] for what a rule makes.
    pub(crate) fn made_will_want(&self, key: &str, automatic: Vec<Later>) {
        let mut all = self.0.rules.made.lock();
        let Some(made) = all.values_mut().find(|made| made.rows.iter().any(|row| row.key == key)) else { return };
        let before = made.automatic.insert(key.into(), automatic).unwrap_or_default();
        let Some(row) = made.rows.iter_mut().find(|row| row.key == key) else { return };
        let mut later = std::mem::take(&mut row.details.later);
        later.retain(|one| !before.contains(one));
        row.details.later = Later::together(later, &made.automatic[key]);
        let changed = row.clone();
        self.tell_made(&made.file, changed);
    }

    fn tell_made(&self, file: &str, row: Row) {
        if self.0.rules.is_private(file) {
            self.0.rules.untold.lock().insert(file.into());
        } else {
            self.tell(News::Changed { rows: vec![row] });
        }
    }

    /// Why a device that isn't one of the network can't be renamed or removed here.
    pub(crate) fn not_ours<T>(&self, is_it: impl Fn(Uuid, &Row) -> bool, what: &str) -> Result<T, SmartHomeError> {
        let made = self.0.rules.made.lock();
        match made.values().find(|made| made.rows.iter().any(|row| is_it(made.id, row))) {
            Some(made) => refused(format!("{} is made by the automation {}. {what}", made.name(), made.file)),
            None if self.0.guests.all.lock().iter().any(|(id, one)| is_it(*id, &one.known.guest.row)) => {
                refused("Only a Matter device can do this")
            }
            None => refused(NO_LONGER),
        }
    }

    /// A virtual device is there, or has changed.
    fn made(&self, file: &str, mut rows: Vec<Row>, values: Vec<Shown>) {
        let Some(key) = rows.first().map(|row| row.key.clone()) else { return };
        let (at, history) = (Timestamp::now(), &self.0.history);
        let mut all = self.0.rules.made.lock();
        let made = all.entry(key.clone()).or_insert_with(|| Made {
            id: id_of(&key),
            file: file.into(),
            rows: Vec::new(),
            values: Vec::new(),
            by_hand: BTreeMap::new(),
            automatic: BTreeMap::new(),
            happened: VecDeque::new(),
            since: at,
            is_untold: false,
        });
        let device = made.id.to_string();
        for row in &mut rows {
            row.details.inside = Some(made.id);
            row.details.made_by = Some(file.into());
            set_by_hand(row, made.by_hand.get(&row.key).cloned());
            if let Some(automatic) = made.automatic.get(&row.key) {
                row.details.later = Later::together(std::mem::take(&mut row.details.later), automatic);
            }
        }
        let was_there = made.is_there();
        let before = std::mem::replace(&mut made.rows, rows);
        let is_there = made.is_there();
        if was_there != is_there {
            made.since = at;
            if !is_there {
                history.silent(&device, at);
            }
            let connected = Series { device: device.clone(), name: CONNECTED.into(), unit: None, kind: Kind::Holds };
            history.record(&connected, at, Reading::YesOrNo(is_there));
        }
        if is_there {
            for Shown { key, name, value, unit } in values {
                let reading = reading(&value, unit.as_deref());
                let series =
                    Series { device: device.clone(), name: key.clone(), unit: unit.clone(), kind: Kind::Holds };
                if history.latest(&series).is_some_and(|last| last.reading == reading) {
                    continue;
                }
                history.record(&series, at, reading);
                let now = ValueNow {
                    key,
                    part: 0,
                    group: String::new(),
                    name,
                    value,
                    unit,
                    at,
                    is_technical: false,
                    sides: None,
                };
                match made.values.iter_mut().find(|known| known.key == now.key) {
                    Some(known) => *known = now,
                    None => made.values.push(now),
                }
                made.is_untold = true;
            }
        }
        if self.0.rules.is_private(file) {
            // It's part of what its automation is doing.
            self.0.rules.untold.lock().insert(file.into());
            return;
        }
        // While nobody else can change anything, so that news come in the order in which they are true.
        let changed: Vec<Row> = made.rows.iter().filter(|row| !before.contains(row)).cloned().collect();
        let is_gone = |old: &Row| made.rows.iter().all(|row| row.key != old.key);
        let gone: Vec<String> = before.into_iter().filter(is_gone).map(|row| row.key).collect();
        if !changed.is_empty() {
            self.tell(News::Changed { rows: changed });
        }
        if !gone.is_empty() {
            self.tell(News::Gone { keys: gone });
        }
    }

    /// Finds a name in code for each device that has none yet. How it is made is a matter of the library.
    pub(crate) fn name_in_code(&self, devices: &BTreeMap<Uuid, Device>) {
        let rules = &self.0.rules;
        let guests = self.0.guests.all.lock();
        let known = devices.values().map(|device| (device.known.id, &device.known.name, &device.known.in_code));
        let known = known.chain(guests.iter().map(|(id, one)| (*id, &one.known.guest.row.name, &one.known.in_code)));
        let known: Vec<_> = known.collect();
        let is_ready = |(_, name, in_code): &&(Uuid, &String, &Option<String>)| in_code.is_none() && *name != NEW;
        let ready: Vec<(Uuid, String)> =
            known.iter().filter(is_ready).map(|(id, name, _)| (*id, (*name).clone())).collect();
        let Some(run) = rules.run.read().clone().filter(|_| !ready.is_empty()) else { return };
        if rules.is_naming.swap(true, Ordering::Relaxed) {
            return;
        }
        let names = ready.iter().map(|(_, name)| name.clone()).collect();
        let taken = known.iter().filter_map(|(.., in_code)| (*in_code).clone()).collect();
        let home = Arc::downgrade(&self.0);
        run.names(names, taken, move |found| {
            if let Some(inner) = home.upgrade() {
                SmartHome(inner).named(&ready, found);
            }
        });
    }

    fn named(&self, asked: &[(Uuid, String)], found: Vec<String>) {
        let mut devices = self.0.devices.lock();
        self.0.rules.is_naming.store(false, Ordering::Relaxed);
        if found.len() != asked.len() {
            return;
        }
        let mut told_now = Vec::new();
        let mut guests = self.0.guests.all.lock();
        for ((id, name), in_code) in asked.iter().zip(found) {
            // Somebody may have given it another name meanwhile.
            let kept = if let Some(device) = devices.get_mut(id).filter(|device| device.known.name == *name) {
                device.known.in_code = Some(in_code);
                told_now.extend(told(device));
                self.0.store.keep(&[&device.known])
            } else if let Some(guest) = guests.get_mut(id).filter(|one| one.known.guest.row.name == *name) {
                guest.known.in_code = Some(in_code);
                told_now.extend(guest.told());
                self.0.store.keep_guests(&[&guest.known])
            } else {
                continue;
            };
            if let Err(error) = kept {
                tracing::error!(%error, "The name of a device in code isn't kept");
            }
        }
        drop(guests);
        self.0.rules.hear(told_now);
        // Others may have come meanwhile.
        self.name_in_code(&devices);
    }

    /// Writes down what the rules want to keep, and what they did.
    pub(crate) fn keep_saved(&self) {
        let lines = std::mem::take(&mut self.0.rules.lines.lock().new);
        if !lines.is_empty()
            && let Err(error) = self.0.store.keep_lines(&lines)
        {
            tracing::error!(%error, "What the rules did isn't kept");
        }
        let new = std::mem::take(&mut self.0.rules.saved.lock().new);
        if !new.is_empty()
            && let Err(error) = self.0.store.save(&new)
        {
            tracing::error!(%error, "What the rules want to keep isn't kept");
        }
    }

    /// Whoever looks at the rules and their devices hears that there is something new.
    fn tell_about_rules(&self) {
        for made in self.0.rules.made.lock().values_mut().filter(|made| made.is_untold) {
            made.is_untold = false;
            // Nobody else knows that there is one.
            if !self.0.rules.is_private(&made.file) {
                self.tell(News::Said { device: made.id });
            }
        }
        let files = std::mem::take(&mut *self.0.rules.untold.lock());
        if !files.is_empty() {
            self.tell(News::Rules { files: files.into_iter().collect() });
        }
    }
}

fn zone(place: &Place) -> Option<TimeZone> {
    let name = place.time_zone.as_deref()?;
    TimeZone::get(name).inspect_err(|error| tracing::warn!(%error, "The time zone of the home isn't known")).ok()
}

/// Has the devices do what the rules want, until the rules end. Each device does one after the other, so that a lamp knows
/// how bright it should be before it goes on. One that takes long holds up none of the others.
async fn follow_orders(home: Weak<Inner>, mut orders: mpsc::UnboundedReceiver<Errand>) {
    let mut at_work = FuturesUnordered::new();
    let mut waiting: HashMap<Option<Uuid>, VecDeque<Errand>> = HashMap::new();
    let begin = |home: SmartHome, errand: Errand| async move {
        let device = part_of(errand.row()).map(|(device, _)| device);
        match errand {
            Errand::Order(order) => home.fulfil(order).await,
            Errand::StayOn { file, row, time } => home.stay_on(&file, &row, time).await,
        }
        device
    };
    let mut look = interval(LOOK_EVERY);
    look.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            order = orders.recv() => {
                let (Some(order), Some(home)) = (order, home.upgrade().map(SmartHome)) else { return };
                match waiting.entry(part_of(order.row()).map(|(device, _)| device)) {
                    Entry::Occupied(mut others) => others.get_mut().push_back(order),
                    Entry::Vacant(place) => {
                        place.insert(VecDeque::new());
                        at_work.push(begin(home, order));
                    }
                }
            }
            Some(device) = at_work.next() => {
                let next = waiting.get_mut(&device).and_then(VecDeque::pop_front);
                match (next, home.upgrade().map(SmartHome)) {
                    (Some(order), Some(home)) => at_work.push(begin(home, order)),
                    _ => drop(waiting.remove(&device)),
                }
            }
            _ = look.tick() => {
                let Some(home) = home.upgrade().map(SmartHome) else { return };
                home.tell_about_rules();
                home.look_after_guests();
                home.keep_saved();
            }
        }
    }
}

impl SmartHome {
    /// It isn't in the history of the device, because nothing about it changes.
    async fn stay_on(self, file: &str, row: &str, time: Duration) {
        let Err(error) = self.turns_off_alone(row, time).await else { return };
        // It's the same every time.
        if self.0.rules.cannot.lock().insert((file.to_owned(), row.to_owned())) {
            let (at, words) = (Timestamp::now(), error.to_string());
            let file = Some(file.to_owned());
            self.0.rules.note(RuleLine {
                at,
                file,
                is_problem: true,
                words,
                row: Some(row.into()),
                ..RuleLine::default()
            });
        }
    }

    async fn fulfil(self, Order { id, row, command, stays_off, origin, appliance, is_repeated }: Order) {
        let done = self.order_by(&row, &command, stays_off, &self.0.rules.started_by(origin.as_ref())).await;
        let problem = done.err().map(|error| error.to_string());
        // Three bulbs of a lamp do something, and people read once that the lamp does.
        if !is_repeated || problem.is_some() {
            if let Some(appliance) = &appliance {
                self.remember(appliance, &command, &self.0.rules.started_by(origin.as_ref()), problem.as_deref());
            }
            let (file, place) = origin.map_or((None, None), |origin| (Some(origin.file), origin.at));
            self.0.rules.note(RuleLine {
                at: Timestamp::now(),
                file,
                place,
                is_problem: problem.is_some(),
                words: problem.clone().unwrap_or_default(),
                row: Some(appliance.unwrap_or(row)),
                command: Some(command),
            });
        }
        if let Ok(run) = self.run() {
            run.answered(id, problem);
        }
    }
}
