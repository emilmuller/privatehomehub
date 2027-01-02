//! The thread in which all rules run, one after the other.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque},
    rc::Rc,
    sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel},
    time::{Duration, Instant},
};

use hub_house_line::{FileNow, Row, RuleFile};
use hub_protocol::house::{AUTOMATIC, Command, DeviceKind};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    Around, Layout, Order,
    ahead::{Ahead, Change, Voice, next},
    appliance::{for_part, is_appliance, made_of, roles_of, split, split_now},
    claims::{
        Aspect, ByHand, ClaimId, Claims, FailSafe, Hand, HowLong, Of, Place, Priority, ToTell, Unchanged, Until, Wish,
        are_same,
    },
    group::{Before, Broken, Did, Group, Lender, Lent, News, Together},
    time::Time,
    trial::{Listed, OfTest},
};

/// A group that broke starts again after this, and each time after twice as long.
const FIRST_REST: Duration = Duration::from_secs(30);
const LONGEST_REST: Duration = Duration::from_secs(3600);
/// What is saved for no file in particular: what each device was told last, as `row state`, since when it has been the way
/// it is, as `row since`, and the virtual devices.
pub(crate) const OF_ALL: &str = "";
const VIRTUALS: &str = "devices";
const HANDS: &str = "hands";
const SINCE: &str = "since";
/// A device that was told something may say for this long what comes of it. Anything else was somebody at the device.
const EFFECT: Duration = Duration::from_secs(15);
/// The same for blinds and gates, which take their time.
const EFFECT_OF_COVERS: Duration = Duration::from_secs(120);
/// How long a device stays on without the hub, or without its rule, if that is fail-safe. It hears in time that it may go on,
/// also if one or two of these messages are lost.
const STAYS_ON: Duration = Duration::from_secs(30 * 60);
const AGAIN: Duration = Duration::from_secs(10 * 60);
/// How long it's off before it's told to go on again. One that turns itself off because it's too hot must not blink.
const OFF_FOR: Duration = Duration::from_secs(5 * 60);
const HOUR: i64 = 3_600_000;
/// So much earlier or later, in milliseconds, is no news about what comes.
const STEADY: i64 = 30_000;
const DAY: i64 = 24 * HOUR;

/// A device with all of its parts, as the rules see it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Told {
    /// Stays the same for good.
    pub id: String,
    pub name: String,
    /// What it is called in code.
    #[serde(rename = "as")]
    pub known_as: String,
    pub rows: Vec<Row>,
}

/// A value of a virtual device, for its page and its history.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Shown {
    pub key: String,
    pub name: String,
    pub value: Value,
    #[serde(default)]
    pub unit: Option<String>,
}

/// Devices in code.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Described {
    /// What TypeScript has to know about them: the module `devices`.
    pub types: String,
    /// What each part is called, such as `powerStrip.plug1`, by the key of its row.
    pub parts: BTreeMap<String, String>,
}

/// What came of telling a virtual device something.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Acted {
    Done,
    /// It has code for this, which ended with this error.
    Failed(String),
    /// There is no such device, or it can't do that.
    Unknown,
}

/// Which rule wanted something.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Origin {
    pub file: String,
    /// Where in the code that runs, such as `rules/evening:12:3`.
    #[serde(default)]
    pub at: Option<String>,
}

/// The weather from one moment until another, in the units of the hub. See `weather.ts` in `packages/home`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize)]
pub struct WeatherHour {
    /// In milliseconds since 1970.
    pub from: i64,
    pub until: i64,
    pub temperature: f64,
    /// In millimetres per hour.
    pub precipitation: f64,
    /// In metres per second.
    pub wind: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gusts: Option<f64>,
    /// In percent.
    pub clouds: f64,
}

/// What electricity costs at home, in the order of the time. See `electricity.ts` in `packages/home`.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Prices {
    /// What the home pays in, such as `NOK`.
    pub currency: String,
    pub prices: Vec<PriceSpan>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct PriceSpan {
    /// In milliseconds since 1970.
    pub from: i64,
    pub until: i64,
    /// For a kilowatt-hour, with everything that the home pays for it.
    pub price: f64,
}

/// Code asks how a part of a device was in the past, from one moment until another in milliseconds since 1970.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recall {
    pub row: String,
    pub from: i64,
    pub until: i64,
    group: u64,
    number: u64,
}

pub(crate) enum Do {
    Files(Vec<RuleFile>),
    Hear(Vec<Told>),
    Gone(Vec<String>),
    Replace { gone: Vec<String>, devices: Vec<Told> },
    Happened { device: String, row: String, event: String },
    Answered { order: u64, problem: Option<String> },
    Place(Option<(f64, f64)>),
    Weather(Vec<WeatherHour>),
    Electricity(Prices),
    Arrange(Layout),
    Learned(BTreeMap<String, Value>),
    Recalled { recall: Recall, rows: Vec<(i64, Row)> },
    Act { row: String, command: Command, done: Answer<Acted> },
    ByHand { row: String, command: Command },
    Automatic { row: String },
    Overview(Answer<Vec<FileNow>>),
    Describe { devices: Vec<Told>, done: Answer<Described> },
    Names { names: Vec<String>, taken: Vec<String>, done: Answer<Vec<String>> },
}

type Answer<T> = Box<dyn FnOnce(T) + Send>;

/// The rules of a home while they run. They end when this is dropped.
#[derive(Clone)]
pub struct Automations(Sender<Do>);

impl Automations {
    /// Returns when the devices that the files have made before are there again. They are offline until their files run.
    pub fn start(around: impl Around) -> std::io::Result<Self> {
        let ((to, from), (ready, is_ready)) = (channel(), channel());
        // The engine needs half a megabyte of it.
        let thread = std::thread::Builder::new().name("rules".into()).stack_size(4 * 1024 * 1024);
        thread.spawn(move || {
            let engine = Engine::new(around, Time::default());
            let _ = ready.send(());
            engine.run(&from);
        })?;
        let _ = is_ready.recv();
        Ok(Self(to))
    }

    fn send(&self, what: Do) {
        if self.0.send(what).is_err() {
            tracing::error!("The rules don't run any more");
        }
    }

    /// All files that should run. The first one has the last word where several rules want something from one device.
    pub fn files(&self, files: Vec<RuleFile>) {
        self.send(Do::Files(files));
    }

    /// Devices that are new or have changed, with all of their parts.
    pub fn hear(&self, devices: Vec<Told>) {
        self.send(Do::Hear(devices));
    }

    pub fn gone(&self, devices: Vec<String>) {
        self.send(Do::Gone(devices));
    }

    /// Some are gone and others are there instead. Nothing is decided in between, so a plug that code knows by another name
    /// now isn't told anything.
    pub fn replace(&self, gone: Vec<String>, devices: Vec<Told>) {
        self.send(Do::Replace { gone, devices });
    }

    /// Something happened at a part of a device, such as `pressed`.
    pub fn happened(&self, device: String, row: String, event: String) {
        self.send(Do::Happened { device, row, event });
    }

    /// How it went with something that a rule wanted, see [`Around::order`].
    pub fn answered(&self, order: u64, problem: Option<String>) {
        self.send(Do::Answered { order, problem });
    }

    /// Where the home is: latitude and longitude.
    pub fn place(&self, place: Option<(f64, f64)>) {
        self.send(Do::Place(place));
    }

    /// The rooms and floors of the home from now on, and what is in them.
    pub fn arrange(&self, layout: Layout) {
        self.send(Do::Arrange(layout));
    }

    /// The weather at home, in the order of the time: how it is, and the forecast. Empty if nobody knows.
    pub fn weather(&self, hours: Vec<WeatherHour>) {
        self.send(Do::Weather(hours));
    }

    /// What electricity costs at home now, and as far ahead as somebody knows it. Empty if nobody does.
    pub fn electricity(&self, prices: Prices) {
        self.send(Do::Electricity(prices));
    }

    /// What the history says about virtual devices, by the keys of their rows. See `Learned` in `packages/home`.
    pub fn learned(&self, all: BTreeMap<String, Value>) {
        self.send(Do::Learned(all));
    }

    /// How a part of a device was, see [`Around::recall`]: each change with its moment, the first one at the beginning.
    pub fn recalled(&self, recall: Recall, rows: Vec<(i64, Row)>) {
        self.send(Do::Recalled { recall, rows });
    }

    /// Somebody wants something from a virtual device.
    pub fn act(&self, row: String, command: Command, done: impl FnOnce(Acted) + Send + 'static) {
        self.send(Do::Act { row, command, done: Box::new(done) });
    }

    /// Somebody set something about a device, and it has done it.
    pub fn by_hand(&self, row: String, command: Command) {
        self.send(Do::ByHand { row, command });
    }

    /// The rules decide about a part of a device again, whatever somebody set by hand.
    pub fn automatic(&self, row: String) {
        self.send(Do::Automatic { row });
    }

    pub fn overview(&self, done: impl FnOnce(Vec<FileNow>) + Send + 'static) {
        self.send(Do::Overview(Box::new(done)));
    }

    /// How code gets at these devices.
    pub fn describe(&self, devices: Vec<Told>, done: impl FnOnce(Described) + Send + 'static) {
        self.send(Do::Describe { devices, done: Box::new(done) });
    }

    /// Makes a name in code for each of these names that people gave.
    pub fn names(&self, names: Vec<String>, taken: Vec<String>, done: impl FnOnce(Vec<String>) + Send + 'static) {
        self.send(Do::Names { names, taken, done: Box::new(done) });
    }
}

/// Whoever waits for the answer to an order.
enum Waits {
    Code { group: u64, number: u64, row: String },
    Keep(Place),
}

impl Waits {
    fn row(&self) -> &str {
        match self {
            Self::Code { row, .. } => row,
            Self::Keep(place) => &place.row,
        }
    }
}

/// Something that a device is about to be told, see [`Order`].
struct ToSend {
    row: String,
    command: Command,
    stays_off: bool,
    waits: Waits,
    origin: Option<Origin>,
    appliance: Option<String>,
}

impl ToSend {
    fn aspect(&self) -> Option<Aspect> {
        Aspect::of(&self.command)
    }
}

fn by_keep(ToTell { place, command, file, at, appliance }: ToTell) -> ToSend {
    let origin = Some(Origin { file, at });
    ToSend { row: place.row.clone(), command, stays_off: false, waits: Waits::Keep(place), origin, appliance }
}

/// What a `keep` wants from an appliance. Each of its parts has a share of it, and another one when the parts change.
struct Shared {
    order: (usize, u64),
    of: Of,
    place: Place,
    wish: Wish,
}

/// An order that several parts of an appliance are at.
struct Several {
    left: usize,
    /// One of them did it.
    is_done: bool,
    problem: Option<String>,
}

/// What matters of a part for the share that it has.
#[derive(PartialEq)]
struct Share {
    row: String,
    kind: DeviceKind,
    can: Vec<String>,
    warmth: (Option<f64>, Option<f64>),
}

/// A device that a file has made. It stays known while the file doesn't run, because the start of a program or a new
/// version of the file is no news to the other files.
struct Virtual {
    /// The group that it is in, while that runs.
    group: Option<u64>,
    told: Told,
    seen_by: SeenBy,
}

/// Who may know of something that a file has made.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum SeenBy {
    Everyone,
    /// The files that belong to the same person or group, see [`RuleFile::audience`].
    Those(String),
    /// Nobody has said yet whose file it is.
    Unknown,
}

impl SeenBy {
    fn of(file: &RuleFile) -> Self {
        file.audience().map_or(Self::Everyone, |whose| Self::Those(whose.to_owned()))
    }

    /// Whether files that run together may hear of it. A rule can look at all devices, so what somebody has for themselves
    /// isn't even mentioned to the files of others.
    fn has(&self, files: &[RuleFile]) -> bool {
        match self {
            Self::Everyone => true,
            Self::Those(whose) => files.iter().any(|file| file.audience() == Some(whose)),
            Self::Unknown => false,
        }
    }
}

/// How a part of a device is, as far as that is true or false, and since when, in milliseconds since 1970.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Since {
    is_on: Option<bool>,
    state: Option<String>,
    at: i64,
}

/// A group that broke, until it starts again.
struct Resting {
    files: Together,
    problem: String,
    until: Instant,
}

/// A part of a device that doesn't stay on without the hub.
struct Watched {
    /// Of the rule that says so.
    place: Place,
    file: String,
    is_on: bool,
    /// When to look at it again.
    next: Instant,
    /// Why no rule says so any more.
    alone: Option<Alone>,
    /// Since when the file doesn't work.
    broken_since: Option<Instant>,
}

/// Why nothing would turn off a device that a file has turned on.
#[derive(Clone, Copy, PartialEq)]
enum Alone {
    /// The file doesn't work.
    Broken,
    /// The file leaves it alone now.
    Left,
    /// Somebody has deleted the file or turned it off.
    Gone,
}

pub(crate) struct Engine<A> {
    around: Rc<A>,
    time: Time,
    files: Vec<RuleFile>,
    groups: Vec<Group>,
    resting: Vec<Resting>,
    /// How long the files rested the last time, by the name of the first one.
    rests: HashMap<String, Duration>,
    /// Those that use each other in a circle.
    circles: BTreeMap<String, String>,
    devices: BTreeMap<String, Told>,
    /// By the key of their first row.
    virtuals: BTreeMap<String, Virtual>,
    /// Without their values, as they are saved.
    saved_virtuals: Vec<Told>,
    /// Somebody has said what should run.
    is_told: bool,
    place: Value,
    weather: Value,
    electricity: Value,
    layout: Layout,
    claims: Claims,
    /// What is wanted from appliances.
    shared: HashMap<ClaimId, Shared>,
    /// What each rule will want, if it says something about that.
    changes: HashMap<ClaimId, Vec<Change>>,
    /// The same for each part of a device, as the app shows it.
    ahead: BTreeMap<String, Vec<Ahead>>,
    /// The parts of each appliance, by its row.
    shares: HashMap<String, Vec<Share>>,
    orders: HashMap<u64, Waits>,
    /// By the group and the number that it has there.
    several: HashMap<(u64, u64), Several>,
    /// When a part of a device was told something the last time.
    told_at: HashMap<String, Instant>,
    /// The parts of devices that have answered since this runs, and whether they were gone in between.
    answered: HashMap<String, bool>,
    /// By the keys of the rows. A rule about the last five minutes has to be right from the start of this program.
    since: HashMap<String, Since>,
    /// As they are saved.
    hands: Vec<Hand>,
    /// As the app shows them.
    by_hand: BTreeMap<String, ByHand>,
    /// What the history says about virtual devices, by the keys of their rows.
    learned: BTreeMap<String, Value>,
    last_order: u64,
    /// What the devices are told at the end of this round.
    to_tell: Vec<ToSend>,
    /// The parts of devices that don't stay on without the hub.
    watched: BTreeMap<String, Watched>,
    last_group: u64,
    /// For questions about the library.
    librarian: Option<Group>,
}

impl<A: Around> Engine<A> {
    pub fn new(around: A, time: Time) -> Self {
        let mut saved = around.saved(OF_ALL);
        let saved_virtuals: Vec<Told> = saved.remove(VIRTUALS).and_then(read).unwrap_or_default();
        for told in &saved_virtuals {
            around.publish(file_of(&told.id), told.rows.clone(), Vec::new());
        }
        let hands: Vec<Hand> = saved.remove(HANDS).and_then(read).unwrap_or_default();
        let before = |told: &Told| Virtual { group: None, told: told.clone(), seen_by: SeenBy::Unknown };
        let virtuals = saved_virtuals.iter().map(|told| (told.id.clone(), before(told)));
        let mut since = HashMap::new();
        let last = saved.into_iter().filter_map(|(key, value)| {
            let (row, state) = key.rsplit_once(' ')?;
            if state == SINCE {
                since.extend(read(value).map(|known| (row.to_owned(), known)));
                return None;
            }
            Some((Place { row: row.into(), state: state.into() }, serde_json::from_value(value).ok()?))
        });
        Self {
            claims: Claims::new(last, hands.clone()),
            around: Rc::new(around),
            time,
            files: Vec::new(),
            groups: Vec::new(),
            resting: Vec::new(),
            rests: HashMap::new(),
            circles: BTreeMap::new(),
            devices: BTreeMap::new(),
            virtuals: virtuals.collect(),
            saved_virtuals,
            is_told: false,
            place: Value::Null,
            weather: json!([]),
            electricity: json!(Prices::default()),
            layout: Layout::default(),
            shared: HashMap::new(),
            changes: HashMap::new(),
            ahead: BTreeMap::new(),
            shares: HashMap::new(),
            orders: HashMap::new(),
            several: HashMap::new(),
            told_at: HashMap::new(),
            answered: HashMap::new(),
            since,
            hands,
            by_hand: BTreeMap::new(),
            learned: BTreeMap::new(),
            last_order: 0,
            to_tell: Vec::new(),
            watched: BTreeMap::new(),
            last_group: 0,
            librarian: None,
        }
    }

    fn run(mut self, from: &Receiver<Do>) {
        loop {
            let what = match self.next() {
                Some(at) => from.recv_timeout(at.saturating_duration_since(self.time.now())),
                None => from.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            match what {
                Ok(what) => self.take(what),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            self.go_on();
        }
    }

    /// When there is something to do, although nobody says anything.
    pub fn next(&self) -> Option<Instant> {
        let look = self.is_told.then(|| self.claims.next_look(self.time.now(), self.time.clock())).flatten();
        let next = self.groups.iter().filter_map(Group::next_timer).chain(look);
        let next = next.chain(self.watched.values().map(|watched| watched.next));
        next.chain(self.resting.iter().map(|resting| resting.until)).min()
    }

    /// Does all that is due by now, and what comes of it.
    pub fn go_on(&mut self) {
        let now = self.time.now();
        self.each(|group| group.wake(now));
        // Until the files are there, nobody would hear that something set by hand is over.
        if self.is_told {
            for (row, file) in self.claims.look(now, self.time.clock()) {
                let words = "is off to be safe, because a sensor doesn't answer";
                self.around.log(Some(&file), true, &format!("{} {words}", self.name_of(&row)));
            }
        }
        let (over, rest) = std::mem::take(&mut self.resting).into_iter().partition(|resting| resting.until <= now);
        self.resting = rest;
        for Resting { files, .. } in over {
            self.start(files);
        }
        self.watch(now);
        self.settle();
    }

    /// A heater must not stay on when nobody controls it any more. So a device with such a rule only stays on for a while,
    /// and hears in time that it may go on. One that went off because the hub was gone for longer goes on again.
    fn watch(&mut self, now: Instant) {
        let mut before = std::mem::take(&mut self.watched);
        for FailSafe { place, file, may_be_on } in self.claims.fail_safe() {
            let Some(is_on) = self.is_on(&place.row) else { continue };
            let known = before.remove(&place.row).filter(|known| known.is_on == is_on).map(|known| known.next);
            let next = match known {
                Some(next) if next > now => next,
                // It may have only just been told to go on.
                None if !is_on => now + OFF_FOR,
                _ if is_on => {
                    if may_be_on {
                        self.around.stay_on(&file, &place.row, STAYS_ON);
                    }
                    now + AGAIN
                }
                _ => {
                    self.claims.is_off(&place);
                    now + OFF_FOR
                }
            };
            self.watched
                .insert(place.row.clone(), Watched { place, file, is_on, next, alone: None, broken_since: None });
        }
        // No rule says so any more, and the device is still on.
        for (row, mut watched) in before.into_iter().filter(|(_, watched)| watched.is_on) {
            if self.is_on(&row) != Some(true) {
                continue;
            }
            // Nothing else would turn it off any more.
            let alone = if self.is_broken(&watched.file) {
                Alone::Broken
            } else if self.files.iter().any(|file| file.name == watched.file) {
                Alone::Left
            } else {
                Alone::Gone
            };
            if watched.alone.replace(alone) != Some(alone) {
                watched.next = match alone {
                    Alone::Broken => *watched.broken_since.get_or_insert(now) + STAYS_ON,
                    Alone::Left => watched.next,
                    Alone::Gone => now,
                };
            }
            if watched.next <= now {
                watched.next = now + AGAIN;
                let is_broken = alone == Alone::Broken;
                let words = match is_broken {
                    true => "is off to be safe, because this automation doesn't work",
                    false => "is off to be safe, because this automation doesn't control it anymore",
                };
                self.around.log(Some(&watched.file), is_broken, &format!("{} {words}", self.name_of(&row)));
                let (command, origin) = (Command::new("off"), Origin { file: watched.file.clone(), at: None });
                let waits = Waits::Keep(watched.place.clone());
                let (row, origin, appliance) = (row.clone(), Some(origin), self.whole_of(&row).map(str::to_owned));
                self.to_tell.push(ToSend { row, command, stays_off: false, waits, origin, appliance });
            }
            self.watched.insert(row, watched);
        }
    }

    fn row(&self, key: &str) -> Option<&Row> {
        let mut all = self.devices.values().chain(self.virtuals.values().map(|one| &one.told));
        all.find_map(|told| told.rows.iter().find(|row| row.key == key))
    }

    /// Whether a part of a device is on, if it answers.
    fn is_on(&self, row: &str) -> Option<bool> {
        self.row(row).filter(|row| row.reachable)?.is_on
    }

    /// What people know it by: a plug by the lamp that it controls.
    fn name_of(&self, row: &str) -> &str {
        self.row(self.whole_of(row).unwrap_or(row)).map_or("A device", |row| &row.name)
    }

    /// The appliance that this is a part of, by its row.
    fn whole_of(&self, row: &str) -> Option<&str> {
        let is_in = |(_, shares): &(&String, &Vec<Share>)| shares.iter().any(|share| share.row == row);
        self.shares.iter().find(is_in).map(|(appliance, _)| appliance.as_str())
    }

    /// An appliance with its parts, if this is the row of one.
    fn appliance(&self, row: &str) -> Option<(&Row, Vec<&Row>)> {
        let appliance = self.row(row).filter(|row| is_appliance(row))?;
        Some((appliance, made_of(appliance, |key| self.row(key))))
    }

    /// What each part has to do so that an appliance does this. Any other device does it itself.
    fn parts(&self, row: &str, command: &Command) -> Vec<(String, Command)> {
        match self.appliance(row) {
            Some((appliance, parts)) => split(appliance, &parts, command, false),
            None => vec![(row.to_owned(), command.clone())],
        }
    }

    /// A rule wants this from now on.
    fn claim(&mut self, id: ClaimId, order: (usize, u64), of: Of, place: Place, wish: Wish) {
        if self.row(&place.row).is_none_or(|row| !is_appliance(row)) {
            return self.claims.set(id, order, of, place, wish, self.time.now());
        }
        let of = Of { appliance: Some(place.row.clone()), ..of };
        self.shared.insert(id, Shared { order, of, place, wish });
        self.share(id, true);
    }

    /// Gives the parts of an appliance their shares of what a rule wants from it. So a plug knows what to do when it's back,
    /// whatever the other parts do, and it makes no difference to it that it belongs to a lamp now.
    fn share(&mut self, id: ClaimId, is_new: bool) {
        let Some(Shared { order, of, place, wish }) = self.shared.get(&id) else { return };
        let now = self.time.now();
        let wishes: Vec<(Place, Wish)> = self.appliance(&place.row).map_or_else(Vec::new, |(appliance, parts)| {
            let wish_of = |(part, role): (&&Row, _)| {
                let wish = match wish {
                    Wish::Wants(command) => {
                        for_part(appliance, part, role, command, false).map_or(Wish::Nothing, Wish::Wants)
                    }
                    other => other.clone(),
                };
                (Place { row: part.key.clone(), state: place.state.clone() }, wish)
            };
            parts.iter().zip(roles_of(appliance, &parts)).map(wish_of).collect()
        });
        self.claims.stay_only(id, |place| wishes.iter().any(|(here, _)| here == place));
        for (place, wish) in wishes {
            // Nobody has to have patience with the same sensor once more.
            if is_new || wish != Wish::Unknown || !self.claims.is_at(id, &place) {
                self.claims.set(id, *order, of.clone(), place, wish, now);
            }
        }
    }

    /// Looks whether some appliances have other parts now.
    fn look_at_appliances(&mut self, rows: &[String]) {
        let is_one = |row: &&String| self.shares.contains_key(*row) || self.row(row).is_some_and(is_appliance);
        let own = rows.iter().filter(is_one).cloned();
        let wholes = rows.iter().filter_map(|row| self.whole_of(row)).map(str::to_owned);
        for appliance in own.chain(wholes).collect::<BTreeSet<String>>() {
            let share = |row: &&Row| Share {
                row: row.key.clone(),
                kind: row.kind,
                can: row.can.iter().filter(|name| *name != AUTOMATIC).cloned().collect(),
                warmth: (row.details.warmest, row.details.coolest),
            };
            let now = self.appliance(&appliance).map(|(_, parts)| parts.iter().map(share).collect::<Vec<_>>());
            if self.shares.get(&appliance) == now.as_ref() {
                continue;
            }
            match now {
                Some(now) => drop(self.shares.insert(appliance.clone(), now)),
                None => drop(self.shares.remove(&appliance)),
            }
            let wanted = self.shared.iter().filter(|(_, shared)| shared.place.row == appliance);
            let ids: Vec<ClaimId> = wanted.map(|(id, _)| *id).collect();
            ids.into_iter().for_each(|id| self.share(id, false));
        }
    }

    /// A file that should run, but doesn't.
    fn is_broken(&self, file: &str) -> bool {
        self.circles.contains_key(file)
            || self.resting.iter().flat_map(|resting| &resting.files.files).any(|resting| resting.name == file)
            || self.groups.iter().any(|group| group.problems.iter().any(|(broken, _)| broken == file))
    }

    pub fn take(&mut self, what: Do) {
        match what {
            Do::Files(files) => self.change(files),
            Do::Hear(devices) => self.hear(devices),
            Do::Gone(ids) => {
                self.each(|group| group.gone(&ids));
                for id in &ids {
                    let Some(told) = self.devices.remove(id) else { continue };
                    self.claims.gone(|row| told.rows.iter().any(|one| one.key == row));
                    self.told_at.retain(|row, _| !told.rows.iter().any(|one| one.key == *row));
                    self.forget_since(&told);
                    self.look_at_appliances(&told.rows.into_iter().map(|row| row.key).collect::<Vec<_>>());
                }
            }
            Do::Replace { gone, devices } => {
                self.take(Do::Gone(gone));
                self.hear(devices);
            }
            Do::Happened { device, row, event } => {
                self.each(|group| group.happened(&device, &row, &event));
            }
            Do::Answered { order, problem } => {
                let Some(waits) = self.orders.remove(&order) else { return };
                self.told_at.insert(waits.row().to_owned(), self.time.now());
                match waits {
                    Waits::Code { group, number, .. } => {
                        let mut problem = problem;
                        if let Some(several) = self.several.get_mut(&(group, number)) {
                            several.left -= 1;
                            several.is_done |= problem.is_none();
                            several.problem = several.problem.take().or(problem);
                            if several.left > 0 {
                                return;
                            }
                            let several = self.several.remove(&(group, number));
                            problem = several.filter(|several| !several.is_done).and_then(|several| several.problem);
                        }
                        self.with(group, |group| group.take::<Value>("answered", &json!([number, problem])).map(drop));
                    }
                    Waits::Keep(place) if problem.is_some() => self.claims.failed(place),
                    Waits::Keep(_) => {}
                }
            }
            Do::Place(place) => {
                self.place = place.map_or(
                    Value::Null,
                    |(latitude, longitude)| json!({ "latitude": latitude, "longitude": longitude }),
                );
                let place = self.place.clone();
                self.each(|group| group.take::<Value>("place", &json!([place])).map(drop));
            }
            Do::Weather(hours) => {
                let weather = json!(hours);
                if self.weather != weather {
                    self.weather = weather;
                    let weather = json!([self.weather]);
                    self.each(|group| group.take::<Value>("weather", &weather).map(drop));
                }
            }
            Do::Electricity(prices) => {
                let prices = json!(prices);
                if self.electricity != prices {
                    self.electricity = prices;
                    let prices = json!([self.electricity]);
                    self.each(|group| group.take::<Value>("electricity", &prices).map(drop));
                }
            }
            Do::Arrange(layout) => {
                if self.layout != layout {
                    self.layout = layout;
                    let layout = json!([self.layout]);
                    self.each(|group| group.take::<Value>("arrange", &layout).map(drop));
                }
            }
            Do::Learned(all) => {
                let before = std::mem::replace(&mut self.learned, all);
                let all: BTreeSet<&String> = before.keys().chain(self.learned.keys()).collect();
                let is_news = |row: &&&String| before.get(**row) != self.learned.get(**row);
                let news: Vec<String> = all.iter().filter(is_news).map(|row| (*row).clone()).collect();
                news.iter().for_each(|row| self.tell_learned(row));
            }
            Do::Recalled { recall: Recall { group, number, .. }, rows } => {
                self.with(group, |group| group.take::<Value>("recalled", &json!([number, rows])).map(drop));
            }
            Do::Act { row, command, done } => {
                let does = self.act_by_hand(&row, &command);
                if let Some(power) = self.power_of_lamp(&row, &command)
                    && self.act(&row, &power) != Acted::Unknown
                {
                    self.by_hand(&row, &power, None);
                }
                done(does);
            }
            Do::ByHand { row, command } => {
                let power = self.power_of_lamp(&row, &command);
                for command in power.iter().chain([&command]) {
                    for (part, command) in self.parts(&row, command) {
                        self.told_at.insert(part.clone(), self.time.now());
                        self.by_hand(&part, &command, None);
                    }
                }
            }
            Do::Automatic { row } => {
                self.claims.automatic(&row);
                let parts = self.appliance(&row).map(|(_, parts)| parts.iter().map(|part| part.key.clone()).collect());
                parts.into_iter().flat_map(|parts: Vec<String>| parts).for_each(|part| self.claims.automatic(&part));
            }
            Do::Overview(done) => done(self.overview()),
            Do::Describe { devices, done } => {
                let devices = json!([devices]);
                done(Described {
                    types: self.ask("describeDevices", &devices),
                    parts: self.ask("calledInCode", &devices),
                });
            }
            Do::Names { names, taken, done } => done(self.ask("namesFor", &json!([names, taken]))),
        }
    }

    /// The files that should run and don't, with the reason.
    pub fn broken(&mut self) -> Vec<(String, String)> {
        self.overview().into_iter().filter_map(|FileNow { file, problem, .. }| Some((file, problem?))).collect()
    }

    /// The tests in a file. None if it doesn't run.
    pub fn tests_of(&mut self, file: &str) -> Option<Vec<Listed>> {
        self.ask_file(file, "testsOf", &json!([file])).flatten()
    }

    /// Begins one of them. Everything that it does goes to [`Around::of_test`].
    pub fn try_test(&mut self, file: &str, index: usize) {
        self.ask_file::<Value>(file, "tryTest", &json!([file, index]));
    }

    /// What a test wanted has happened, so it can go on.
    pub fn stepped(&mut self, file: &str, step: u64) {
        self.ask_file::<Value>(file, "stepped", &json!([step]));
    }

    /// Asks the library where this file runs.
    fn ask_file<T: serde::de::DeserializeOwned>(&mut self, file: &str, what: &str, given: &Value) -> Option<T> {
        let group = self.groups.iter().find(|group| group.files.iter().any(|one| one.name == file))?.id;
        self.with(group, |group| group.take(what, given))
    }

    /// Asks the library something that has nothing to do with the files.
    fn ask<T: serde::de::DeserializeOwned + Default>(&mut self, what: &str, given: &Value) -> T {
        if self.librarian.is_none() {
            self.librarian =
                Group::empty().inspect_err(|Broken(why)| tracing::error!(why, "The library doesn't start")).ok();
        }
        let answer = self.librarian.as_mut().map(|group| group.take(what, given));
        match answer {
            Some(Ok(answer)) => answer,
            Some(Err(Broken(why))) => {
                tracing::error!(what, why, "The library didn't answer");
                self.librarian = None;
                T::default()
            }
            None => T::default(),
        }
    }

    /// Does something with each group. Those that break rest for a while.
    fn each<T>(&mut self, mut work: impl FnMut(&mut Group) -> Result<T, Broken>) {
        for mut group in std::mem::take(&mut self.groups) {
            match work(&mut group) {
                Ok(_) => self.groups.push(group),
                Err(broken) => self.rest(group, broken),
            }
        }
    }

    fn with<T>(&mut self, id: u64, work: impl FnOnce(&mut Group) -> Result<T, Broken>) -> Option<T> {
        let index = self.groups.iter().position(|group| group.id == id)?;
        match work(&mut self.groups[index]) {
            Ok(answer) => Some(answer),
            Err(broken) => {
                let group = self.groups.remove(index);
                self.rest(group, broken);
                None
            }
        }
    }

    fn rest(&mut self, group: Group, Broken(problem): Broken) {
        let files = self.end(group);
        self.rest_files(files, problem);
    }

    fn rest_files(&mut self, files: Together, problem: String) {
        let Some(first) = files.files.first() else { return };
        self.around.log(Some(&first.name), true, &problem);
        let rest = self
            .rests
            .entry(first.name.clone())
            .and_modify(|rest| *rest = (*rest * 2).min(LONGEST_REST))
            .or_insert(FIRST_REST);
        self.resting.push(Resting { until: self.time.now() + *rest, files, problem });
    }

    /// Ends a group that nobody wants any more. Its code can still put things in order, such as turn off a siren that it has
    /// just turned on.
    fn say_goodbye(&mut self, mut group: Group) -> Together {
        match group.stop() {
            Ok(()) => self.do_all(&group, &["save", "log", "tell", "order"]),
            Err(Broken(problem)) => {
                self.do_all(&group, &["save"]);
                let file = group.files.first().map(|file| file.name.clone());
                self.around.log(file.as_deref(), true, &format!("It didn't end as it should: {problem}"));
            }
        }
        self.end(group)
    }

    /// Ends a group. What it wanted from devices stays until something new is wanted, and its own devices are offline.
    fn end(&mut self, group: Group) -> Together {
        // Code that has lost its way could have given any orders.
        self.do_all(&group, &["save", "log", "tell"]);
        self.claims.let_go_of(group.id);
        self.shared.retain(|id, _| id.group != group.id);
        self.changes.retain(|id, _| id.group != group.id);
        self.several.retain(|(id, _), _| *id != group.id);
        let mut offline: BTreeMap<SeenBy, Vec<Told>> = BTreeMap::new();
        for one in self.virtuals.values_mut().filter(|one| one.group == Some(group.id)) {
            one.group = None;
            one.told = without_values(&one.told);
            offline.entry(one.seen_by.clone()).or_default().push(one.told.clone());
        }
        for told in offline.values().flatten() {
            self.around.publish(file_of(&told.id), told.rows.clone(), Vec::new());
        }
        self.orders.retain(|_, waits| !matches!(waits, Waits::Code { group: id, .. } if *id == group.id));
        for (seen_by, told) in offline {
            self.tell_groups(Some(group.id), &seen_by, &told);
        }
        // Nobody knows its values any more.
        for file in &group.files {
            let all: Vec<Value> = file.exports.iter().map(|name| json!([file.name, name, {}])).collect();
            self.tell_borrowers(&file.name, &all);
        }
        group.together()
    }

    /// Tells the files of other engines what something is now that they have from this file.
    fn tell_borrowers(&mut self, file: &str, all: &[Value]) {
        self.each(|group| match group.borrows_from(file) {
            Some(_) => all.iter().try_for_each(|now| group.take::<Value>("lentNow", now).map(drop)),
            None => Ok(()),
        });
    }

    /// Those who use files of this group from another engine hear what there is now. And those start that had to wait.
    fn lend(&mut self, id: u64) {
        let Some(lends) = self.groups.iter().find(|group| group.id == id).map(Group::together) else { return };
        let uses = |group: &Group| -> Vec<(u64, Lender, bool)> {
            let of_these = group.lenders.iter().filter(|one| lends.files.iter().any(|file| file.name == one.name));
            of_these.map(|lender| (group.id, lender.clone(), !group.problems.is_empty())).collect()
        };
        for (borrower, lender, has_waited) in self.groups.iter().flat_map(uses).collect::<Vec<_>>() {
            if has_waited {
                let Some(index) = self.groups.iter().position(|group| group.id == borrower) else { continue };
                let group = self.groups.remove(index);
                let files = self.say_goodbye(group);
                self.start(files);
            } else if let Some(lent) = self.with(id, |group| group.lend(&lender)) {
                self.with(borrower, |group| group.borrow(&lender.name, &lent));
            }
        }
    }

    /// What these give right now, by the name of each.
    fn lent_by(&mut self, lenders: &[Lender]) -> BTreeMap<String, Lent> {
        let mut all = BTreeMap::new();
        for lender in lenders {
            let runs = |group: &Group| group.files.iter().any(|file| file.name == lender.name);
            let index = self.groups.iter().position(runs);
            let lent = index.and_then(|index| {
                // The devices that it has made have to be known first.
                let (id, did) = (self.groups[index].id, self.groups[index].did());
                let mut later = VecDeque::new();
                did.into_iter().for_each(|did| self.do_one(id, did, &mut later));
                later.into_iter().for_each(|later| self.do_later(later));
                self.with(id, |group| group.lend(lender)).flatten()
            });
            all.insert(lender.name.clone(), lent);
        }
        all
    }

    /// Forgets the devices whose files have ended for good, or don't make them any more. And saves which ones there are.
    /// Returns whether there were any.
    fn sweep(&mut self) -> bool {
        if !self.is_told {
            return false;
        }
        let rests = |file: &str| {
            self.resting.iter().flat_map(|resting| &resting.files.files).any(|resting| resting.name == file)
        };
        let is_over = |(id, one): &(&String, &Virtual)| one.group.is_none() && !rests(file_of(id));
        let over: Vec<String> = self.virtuals.iter().filter(is_over).map(|(id, _)| id.clone()).collect();
        for id in &over {
            let Some(Virtual { told, seen_by, .. }) = self.virtuals.remove(id) else { continue };
            self.forget_since(&told);
            self.around.withdraw(file_of(id), &told.rows.into_iter().map(|row| row.key).collect::<Vec<_>>());
            self.is_gone(id, |files| seen_by.has(files));
        }
        let now: Vec<Told> = self.virtuals.values().map(|one| without_values(&one.told)).collect();
        if now != self.saved_virtuals {
            self.around.save(OF_ALL, VIRTUALS, Some(json!(now)));
            self.saved_virtuals = now;
        }
        !over.is_empty()
    }

    /// Tells those who knew of a virtual device that it doesn't exist any more.
    fn is_gone(&mut self, id: &str, whom: impl Fn(&[RuleFile]) -> bool) {
        self.each(|group| if whom(&group.files) { group.gone(&[id.to_owned()]) } else { Ok(()) });
    }

    /// Who may hear of the virtual devices of these files from now on. For everybody else, those that they knew are gone.
    fn change_who_sees(&mut self, files: &[RuleFile]) {
        let now: HashMap<&str, SeenBy> = files.iter().map(|file| (file.name.as_str(), SeenBy::of(file))).collect();
        let mut others = Vec::new();
        for (id, one) in &mut self.virtuals {
            if let Some(now) = now.get(file_of(id)).filter(|now| **now != one.seen_by) {
                others.push((id.clone(), std::mem::replace(&mut one.seen_by, now.clone()), now));
            }
        }
        for (id, before, now) in others {
            self.is_gone(&id, |files| before.has(files) && !now.has(files));
        }
    }

    /// Runs these files from now on, and leaves those alone that are the same as before.
    fn change(&mut self, files: Vec<RuleFile>) {
        let (wanted, circles) = groups(&files);
        self.change_who_sees(&files);
        self.is_told = true;
        self.circles = circles;
        self.files = files;
        let is_wanted = |files: &Together| wanted.contains(files);
        let (stay, go): (Vec<_>, Vec<_>) =
            std::mem::take(&mut self.groups).into_iter().partition(|group| is_wanted(&group.together()));
        self.groups = stay;
        for group in go {
            for file in self.say_goodbye(group).files {
                self.rests.remove(&file.name);
            }
        }
        for resting in self.resting.extract_if(.., |resting| !is_wanted(&resting.files)) {
            self.rests.retain(|name, _| !resting.files.files.iter().any(|file| file.name == *name));
        }
        let known: Vec<Together> = self
            .groups
            .iter()
            .map(Group::together)
            .chain(self.resting.iter().map(|resting| resting.files.clone()))
            .collect();
        for files in wanted.into_iter().filter(|files| !known.contains(files)) {
            self.start(files);
        }
    }

    fn start(&mut self, together: Together) {
        let lent = self.lent_by(&together.lenders);
        self.last_group += 1;
        let (id, files) = (self.last_group, &together.files);
        // The files make theirs again.
        let is_other = |told: &&Told| !files.iter().any(|file| file.name == file_of(&told.id));
        let virtuals =
            self.virtuals.values().filter(|one| one.seen_by.has(files)).map(|one| &one.told).filter(is_other);
        let devices: Vec<Rc<News>> = self.devices.values().chain(virtuals).map(|told| self.news(told)).collect();
        let (clock, store) = (self.around.clone(), self.around.clone());
        let saved = move |file: &str| store.saved(file);
        let before = Before {
            place: &self.place,
            weather: &self.weather,
            electricity: &self.electricity,
            layout: &self.layout,
            devices: &devices,
            lent: &lent,
            offset: Rc::new(move |at| clock.offset(at)),
            saved: &saved,
            time: &self.time,
            looks_ahead: self.around.looks_ahead(),
        };
        match Group::start(id, together.clone(), &before) {
            Ok(group) => {
                for (file, problem) in &group.problems {
                    self.around.log(Some(file), true, problem);
                }
                self.groups.push(group);
                self.lend(id);
            }
            Err(Broken(problem)) => self.rest_files(together, problem),
        }
    }

    fn hear(&mut self, devices: Vec<Told>) {
        for device in &devices {
            let is_new = |row: &&Row| {
                let before =
                    self.devices.get(&device.id).and_then(|before| before.rows.iter().find(|one| one.key == row.key));
                row.reachable && before.is_none_or(|before| !before.reachable)
            };
            let back: Vec<_> = device.rows.iter().filter(is_new).map(|row| row.key.clone()).collect();
            for row in back {
                self.claims.is_back(&row);
                self.answered.entry(row).and_modify(|was_gone| *was_gone = true).or_insert(false);
            }
        }
        for (row, command) in self.at_the_device(&devices) {
            self.by_hand(&row, &command, None);
        }
        let lamps = devices.iter().flat_map(|device| &device.rows).filter(|row| self.has_gone_on(row));
        let looks: Vec<_> = lamps.flat_map(|lamp| self.claims.looks(lamp)).map(by_keep).collect();
        self.to_tell.extend(looks);
        self.tell_groups(None, &SeenBy::Everyone, &devices);
        let rows: Vec<String> = devices.iter().flat_map(|device| &device.rows).map(|row| row.key.clone()).collect();
        self.devices.extend(devices.into_iter().map(|device| (device.id.clone(), device)));
        self.look_at_appliances(&rows);
    }

    /// Notes since when the parts of a device are the way they are. Being gone for a while changes nothing about that.
    fn note_since(&mut self, told: &Told) {
        let at = self.time.clock();
        for row in told.rows.iter().filter(|row| row.reachable && (row.is_on.is_some() || row.state.is_some())) {
            let known = self.since.get(&row.key);
            if known.is_some_and(|known| (known.is_on, &known.state) == (row.is_on, &row.state)) {
                continue;
            }
            let since = Since { is_on: row.is_on, state: row.state.clone(), at };
            self.around.save(OF_ALL, &format!("{} {SINCE}", row.key), Some(json!(since)));
            self.since.insert(row.key.clone(), since);
        }
    }

    /// It has been the way it is for longer than this was there to see it.
    pub fn has_been_so(&mut self, since: &BTreeMap<String, i64>) {
        for (row, at) in since {
            if let Some(known) = self.since.get_mut(row) {
                known.at = known.at.min(*at);
            }
        }
    }

    fn forget_since(&mut self, told: &Told) {
        for row in told.rows.iter().filter(|row| self.since.remove(&row.key).is_some()) {
            self.around.save(OF_ALL, &format!("{} {SINCE}", row.key), None);
        }
    }

    /// A device the way the library hears of it.
    fn news(&self, told: &Told) -> Rc<News> {
        let of = |row: &Row| Some((row.key.clone(), self.since.get(&row.key)?.at));
        News::new(told.clone(), told.rows.iter().filter_map(of).collect())
    }

    /// Whether this is a lamp that has just gone on, or has come back with the electricity.
    fn has_gone_on(&self, row: &Row) -> bool {
        let is_on = |row: &Row| row.reachable && row.is_on == Some(true);
        let before = || self.devices.values().flat_map(|told| &told.rows).find(|one| one.key == row.key);
        row.kind == DeviceKind::Light && is_on(row) && before().is_some_and(|before| !is_on(before))
    }

    /// What somebody has set at the devices themselves, such as with a switch on the wall. Everything that rules want and
    /// that is new, although nobody here has told the device anything.
    fn at_the_device(&mut self, devices: &[Told]) -> Vec<(String, Command)> {
        let now = self.time.now();
        self.told_at.retain(|_, at| now - *at < EFFECT_OF_COVERS);
        let mut set = Vec::new();
        for device in devices {
            let Some(before) = self.devices.get(&device.id) else { continue };
            for row in device.rows.iter().filter(|row| row.reachable) {
                let Some(before) = before.rows.iter().find(|one| one.key == row.key && one.reachable) else { continue };
                let effect = effect_of(row.kind);
                let is_effect = self.told_at.get(&row.key).is_some_and(|at| now - *at < effect);
                if is_effect || self.orders.values().any(|waits| waits.row() == row.key) {
                    continue;
                }
                for aspect in self.claims.wanted(&row.key).filter_map(Aspect::of) {
                    if let (Some(before), Some(now)) = (aspect.now(before), aspect.now(row))
                        && !are_same(&before, &now)
                    {
                        set.push((row.key.clone(), now));
                    }
                }
            }
        }
        set
    }

    /// Whoever sets how a lamp looks turns it on as well, or off with a brightness of 0. Only rules don't, see
    /// [`Order::stays_off`].
    fn power_of_lamp(&self, row: &str, command: &Command) -> Option<Command> {
        let mut all =
            self.devices.values().chain(self.virtuals.values().map(|one| &one.told)).flat_map(|told| &told.rows);
        let is_lamp = all.any(|one| one.key == row && one.kind == DeviceKind::Light);
        let is_look = is_lamp && Aspect::of(command).is_some_and(Aspect::is_look);
        let is_dark = command.name == "level" && command.to.as_f64().is_some_and(|level| level <= 0.);
        is_look.then(|| Command::new(if is_dark { "off" } else { "on" }))
    }

    /// A device has come back, and the rules want the same of it as before. If it's on although they want it off, or the
    /// other way around, this isn't left unexplained.
    fn compare(&mut self, Unchanged { place, command, is_fail_safe }: Unchanged) -> bool {
        let now = self.time.now();
        let was_told = self.told_at.get(&place.row).is_some_and(|at| now - *at < EFFECT);
        let Some(row) = self.row(&place.row).filter(|row| row.reachable && !was_told) else { return false };
        // Devices round the rest, each in its own way.
        let Some(is) = Aspect::Power.now(row).filter(|_| Aspect::of(&command) == Some(Aspect::Power)) else {
            return false;
        };
        if are_same(&is, &command) {
            return false;
        }
        // Without electricity, nobody has used the button of a plug.
        let was_gone = self.answered.get(&place.row) == Some(&true);
        let is_plug = |row: &Row| matches!(row.kind, DeviceKind::Switch | DeviceKind::Fan);
        let is_plug = match &row.details.made_of {
            Some(parts) if !parts.is_empty() => parts.iter().all(|part| self.row(part).is_some_and(is_plug)),
            _ => is_plug(row),
        };
        if is_fail_safe && command.name == "on" {
            // See `watch`.
            return false;
        }
        if is_fail_safe || was_gone && is_plug {
            self.claims.tell_again(place);
            return true;
        }
        self.by_hand(&place.row, &is, None);
        false
    }

    /// Somebody has set this, or the rules of a file have, once.
    fn by_hand(&mut self, row: &str, command: &Command, by: Option<&str>) {
        let kind = self.row(row).map(|row| row.kind).unwrap_or_default();
        let (around, clock) = (self.around.clone(), self.time.clock());
        self.claims.by_hand(row, command, by, self.time.now(), |rule, is_fail_safe| {
            // Nobody has decided that the room gets cold, or that its heater is on all night.
            let usual = HowLong::For(3 * HOUR);
            let rule = rule.or_else(|| (by.is_some() && is_fail_safe).then_some(&usual));
            until(rule, kind, command, clock, |at| around.offset(at))
        });
    }

    /// Keeps and shows what is set by hand, if that has changed.
    fn look_at_hands(&mut self) {
        let (devices, virtuals) = (&self.devices, &self.virtuals);
        let of = |key: &str| {
            let all = devices.values().chain(virtuals.values().map(|one| &one.told)).flat_map(|told| &told.rows);
            all.into_iter().find(|one| one.key == key && one.reachable)
        };
        self.claims.agree(self.time.now(), |row| of(row).map(|row| (row.clone(), effect_of(row.kind))));
        let hands = self.claims.hands(self.is_told);
        if hands != self.hands {
            self.around.save(OF_ALL, HANDS, (!hands.is_empty()).then(|| json!(hands)));
            self.hands = hands;
        }
        if !self.is_told {
            return;
        }
        let shown = self.claims.shown();
        for row in self.by_hand.keys().filter(|row| !shown.contains_key(*row)) {
            self.around.by_hand(row, None);
        }
        for (row, by_hand) in &shown {
            if self.by_hand.get(row) != Some(by_hand) {
                self.around.by_hand(row, Some(by_hand.clone()));
            }
        }
        self.by_hand = shown;
    }

    /// Shows what the rules will want next, if that has changed.
    fn look_ahead(&mut self) {
        if !self.is_told {
            return;
        }
        let place_of = |id: &ClaimId| match self.shared.get(id) {
            Some(shared) => Some(&shared.place),
            None => self.claims.places_of(*id).next(),
        };
        let places: BTreeSet<&Place> = self.changes.keys().filter_map(place_of).collect();
        let mut ahead: BTreeMap<String, Vec<Ahead>> = BTreeMap::new();
        for (place, next) in
            places.into_iter().map(|place| (place, self.next_of(place))).filter(|(_, next)| !next.is_empty())
        {
            ahead.entry(place.row.clone()).or_default().extend(next);
        }
        let now = self.time.clock();
        for (row, next) in &mut ahead {
            // A lamp that goes off five minutes after the last movement would have something new to say all the time.
            for (next, shown) in next.iter_mut().zip(self.ahead.get(row).into_iter().flatten()) {
                if next.wants == shown.wants && shown.at > now && (next.at - shown.at).abs() < STEADY {
                    next.at = shown.at;
                }
            }
        }
        for row in self.ahead.keys().filter(|row| !ahead.contains_key(*row)) {
            self.around.comes(row, &[]);
        }
        for (row, next) in ahead.iter().filter(|(row, next)| self.ahead.get(*row) != Some(next)) {
            self.around.comes(row, next);
        }
        self.ahead = ahead;
    }

    /// What the rules will want next of a state of a device or an appliance.
    fn next_of(&self, place: &Place) -> Vec<Ahead> {
        let parts = self.appliance(&place.row).map(|(_, parts)| parts);
        let mut voices: Vec<(ClaimId, &Of, &Wish)> = match parts {
            Some(_) => {
                let mut all: Vec<_> = self.shared.iter().filter(|(_, shared)| shared.place == *place).collect();
                all.sort_by_key(|(_, shared)| (shared.of.priority, shared.order));
                all.into_iter().map(|(id, shared)| (*id, &shared.of, &shared.wish)).collect()
            }
            None => self.claims.at(place).collect(),
        };
        // What a plug should do for its lamp is said at the lamp.
        voices.retain(|(_, of, _)| of.appliance.is_some() == parts.is_some());
        let voices = voices.into_iter().map(|(id, of, wish)| Voice {
            file: &of.file,
            wants: if let Wish::Wants(command) = wish { Some(command) } else { None },
            changes: self.changes.get(&id).map(Vec::as_slice).unwrap_or_default(),
        });
        let voices: Vec<Voice<'_>> = voices.collect();
        let holds = match &parts {
            Some(parts) => {
                let at = |part: &&Row| Place { row: part.key.clone(), state: place.state.clone() };
                parts.iter().filter_map(|part| self.claims.holds_until(&at(part))).max()
            }
            None => self.claims.holds_until(place),
        };
        let is_everyones =
            |file: &str| self.files.iter().any(|known| known.name == file && SeenBy::of(known) == SeenBy::Everyone);
        next(&voices, holds, |file| !is_everyones(file))
    }

    /// Tells the groups about devices, except the one that has made them. A file that uses one that is something else now
    /// starts again with it.
    fn tell_groups(&mut self, except: Option<u64>, seen_by: &SeenBy, devices: &[Told]) {
        let mut again = Vec::new();
        devices.iter().for_each(|told| self.note_since(told));
        let news: Vec<Rc<News>> = devices.iter().map(|told| self.news(told)).collect();
        self.each(|group| {
            if Some(group.id) == except || !seen_by.has(&group.files) {
                return Ok(());
            }
            if group.hear(&news)? {
                again.push(group.id);
            }
            Ok(())
        });
        for id in again {
            let Some(index) = self.groups.iter().position(|group| group.id == id) else { continue };
            let group = self.groups.remove(index);
            let files = self.end(group);
            // The devices have to be known first.
            self.devices
                .extend(devices.iter().filter(|_| except.is_none()).map(|device| (device.id.clone(), device.clone())));
            self.start(files);
        }
    }

    fn act(&mut self, row: &str, command: &Command) -> Acted {
        let group = self.maker(row).flatten();
        match group.and_then(|group| self.with(group, |group| group.take("act", &json!([row, command])))) {
            Some(Value::Bool(true)) => Acted::Done,
            Some(Value::String(problem)) => Acted::Failed(problem),
            _ => Acted::Unknown,
        }
    }

    fn act_by_hand(&mut self, row: &str, command: &Command) -> Acted {
        let did = self.act(row, command);
        if did != Acted::Unknown {
            self.by_hand(row, command, None);
        }
        did
    }

    fn tell_learned(&mut self, row: &str) {
        let what = self.learned.get(row).cloned().unwrap_or_default();
        if let Some(group) = self.maker(row).flatten() {
            self.with(group, |group| group.take::<Value>("learned", &json!([row, what])).map(drop));
        }
    }

    /// Whether a `keep` wants something of this part of a device right now.
    pub fn decides(&self, row: &str, aspect: Aspect) -> bool {
        self.claims.wanted(row).any(|command| Aspect::of(command) == Some(aspect))
    }

    /// The group with the virtual device that a row is a part of. `None` inside if it doesn't run.
    fn maker(&self, row: &str) -> Option<Option<u64>> {
        self.virtuals.values().find(|one| one.told.rows.iter().any(|one| one.key == row)).map(|one| one.group)
    }

    fn overview(&mut self) -> Vec<FileNow> {
        let mut all: BTreeMap<String, FileNow> = BTreeMap::new();
        for file in &self.files {
            all.insert(file.name.clone(), FileNow { file: file.name.clone(), ..FileNow::default() });
        }
        let mut found: Vec<(u64, FileNow)> = Vec::new();
        self.each(|group| {
            let id = group.id;
            found.extend(group.take::<Vec<FileNow>>("overview", &json!([]))?.into_iter().map(|now| (id, now)));
            Ok(())
        });
        for (group, mut now) in found {
            for rule in &mut now.rules {
                let claim = rule["claim"].as_u64().map(|number| ClaimId { group, number });
                if let Some(file) = claim.and_then(|claim| self.claims.instead_of(claim)) {
                    rule["decidedBy"] = file.into();
                }
            }
            all.insert(now.file.clone(), now);
        }
        let mut problem = |file: &str, words: &str| {
            if let Some(now) = all.get_mut(file) {
                now.problem = Some(words.to_owned());
            }
        };
        self.circles.iter().for_each(|(file, words)| problem(file, words));
        self.groups.iter().flat_map(|group| &group.problems).for_each(|(file, words)| problem(file, words));
        for resting in &self.resting {
            resting.files.files.iter().for_each(|file| problem(&file.name, &resting.problem));
        }
        self.files.iter().filter_map(|file| all.remove(&file.name)).collect()
    }

    /// Does what the rules want, until none of them wants anything more.
    fn settle(&mut self) {
        // A rule that answers another one could go on forever, and people want to change things meanwhile.
        const ROUNDS: usize = 100;
        for _ in 0..ROUNDS {
            let ids: Vec<u64> = self.groups.iter().map(|group| group.id).collect();
            let mut later = VecDeque::new();
            for id in ids {
                let Some(index) = self.groups.iter().position(|group| group.id == id) else { continue };
                let did = self.groups[index].did();
                for did in did {
                    self.do_one(id, did, &mut later);
                }
            }
            let mut has_news = !later.is_empty();
            for later in later {
                self.do_later(later);
            }
            let virtuals = self.virtuals.values().filter(|one| one.group.is_some()).map(|one| &one.told);
            let there: HashSet<&str> = self
                .devices
                .values()
                .chain(virtuals)
                .flat_map(|told| &told.rows)
                .filter(|row| row.reachable)
                .map(|row| row.key.as_str())
                .collect();
            let (tell, save) = self.claims.settle(|row| there.contains(row));
            for unchanged in self.claims.unchanged() {
                has_news |= self.compare(unchanged);
            }
            for (Place { row, state }, command) in save {
                self.around.save(OF_ALL, &format!("{row} {state}"), command.map(|command| json!(command)));
            }
            let (own, tell): (Vec<_>, Vec<_>) = tell.into_iter().partition(|one| self.maker(&one.place.row).is_some());
            for ToTell { place, command, file, .. } in own {
                has_news = true;
                if self.act(&place.row, &command) == Acted::Unknown {
                    let words = format!("{} doesn't know how to do that", self.name_of(&place.row));
                    self.around.log(Some(&file), true, &words);
                }
            }
            self.to_tell.extend(tell.into_iter().map(by_keep));
            self.tell_devices();
            if !has_news {
                self.look_at_hands();
                self.look_ahead();
                // What is gone is news as well.
                if !self.sweep() {
                    return;
                }
            }
        }
        tracing::warn!("The rules keep answering each other");
    }

    /// Has the devices do what came together in one round. A lamp first hears how it should look and then goes on, so that
    /// nobody is dazzled at night.
    fn tell_devices(&mut self) {
        let mut all = std::mem::take(&mut self.to_tell);
        let lamps: Vec<Row> = {
            let rows = self.devices.values().flat_map(|told| &told.rows).filter(|row| row.kind == DeviceKind::Light);
            rows.filter(|row| all.iter().any(|one| one.row == row.key)).cloned().collect()
        };
        for lamp in lamps {
            let (mut of_lamp, rest): (Vec<_>, Vec<_>) = all.into_iter().partition(|one| one.row == lamp.key);
            all = rest;
            // One that is back hears how it should look because it's on, and because it hasn't heard it yet.
            let mut known = HashSet::new();
            of_lamp.retain(|one| !matches!(&one.waits, Waits::Keep(place) if !known.insert(place.clone())));
            let has = |of_lamp: &[ToSend], name: &str| of_lamp.iter().any(|one| one.command.name == name);
            let goes_on = has(&of_lamp, "on") && !has(&of_lamp, "off");
            if goes_on {
                let looks = self.claims.looks(&lamp).into_iter().map(by_keep);
                let looks: Vec<_> =
                    looks.filter(|look| !of_lamp.iter().any(|one| one.aspect() == look.aspect())).collect();
                of_lamp.extend(looks);
            }
            for one in &mut of_lamp {
                let is_look = one.aspect().is_some_and(Aspect::is_look);
                // Some lamps don't listen while they are off, and these go on right away with the right brightness.
                one.stays_off = is_look && !(goes_on && one.aspect() == Some(Aspect::Level));
            }
            // One that blinks does so in its own order.
            if goes_on || !has(&of_lamp, "on") {
                of_lamp.sort_by_key(|one| match one.command.name.as_str() {
                    "off" => 0,
                    "level" => 2,
                    "on" => 3,
                    _ => 1,
                });
            }
            all.extend(of_lamp);
        }
        let mut shown = HashSet::new();
        for ToSend { row, command, stays_off, waits, origin, appliance } in all {
            self.last_order += 1;
            self.orders.insert(self.last_order, waits);
            let whole = appliance.as_ref().map(|appliance| (appliance.clone(), command.name.clone(), origin.clone()));
            let is_repeated = whole.is_some_and(|whole| !shown.insert(whole));
            let id = self.last_order;
            self.around.order(Order { id, row, command, stays_off, origin, appliance, is_repeated });
        }
    }

    /// What a group did before it ended, as far as it is still of interest.
    fn do_all(&mut self, group: &Group, of_interest: &[&str]) {
        let mut later = VecDeque::new();
        for did in group.did() {
            if of_interest.contains(&did.what.as_str()) {
                self.do_one(group.id, did, &mut later);
            }
        }
        later.into_iter().for_each(|later| self.do_later(later));
    }

    fn do_one(&mut self, group: u64, Did { what, given }: Did, later: &mut VecDeque<Later>) {
        let mut given = given.into_iter();
        let mut next = || given.next().unwrap_or_default();
        let text = |value: Value| value.as_str().map(str::to_owned).unwrap_or_default();
        match what.as_str() {
            "order" => {
                let (number, row, command, origin) =
                    (next().as_u64().unwrap_or_default(), text(next()), next(), next());
                let Some(command) = read::<Command>(command) else { return };
                later.push_back(Later::Order {
                    group,
                    number,
                    row,
                    command,
                    origin: serde_json::from_value(origin).ok(),
                });
            }
            "claim" => {
                #[derive(Deserialize)]
                struct Asked {
                    file: String,
                    at: Option<String>,
                    row: String,
                    state: String,
                    #[serde(default, rename = "byHand")]
                    by_hand: Option<HowLong>,
                    #[serde(default)]
                    priority: Priority,
                    #[serde(default, rename = "failSafe")]
                    fail_safe: Option<String>,
                }
                let (number, of, wanted) = (next().as_u64().unwrap_or_default(), next(), next());
                let Some(of) = read::<Asked>(of) else { return };
                let wish = match wanted {
                    Value::Null => Wish::Nothing,
                    unknown if unknown.get("unknown").is_some() => Wish::Unknown,
                    command => read(command).map_or(Wish::Unknown, Wish::Wants),
                };
                let order = (self.files.iter().position(|file| file.name == of.file).unwrap_or(usize::MAX), number);
                let place = Place { row: of.row, state: of.state };
                let is_fail_safe = of.fail_safe.is_some();
                let Asked { file, at, by_hand, priority, .. } = of;
                let of = Of { file, at, by_hand, priority, is_fail_safe, appliance: None };
                self.claim(ClaimId { group, number }, order, of, place, wish);
            }
            "letGo" => {
                let id = ClaimId { group, number: next().as_u64().unwrap_or_default() };
                self.shared.remove(&id);
                self.changes.remove(&id);
                self.claims.let_go(id);
            }
            "comes" => {
                let id = ClaimId { group, number: next().as_u64().unwrap_or_default() };
                let changes: Vec<Change> = read(next()).unwrap_or_default();
                match changes.is_empty() {
                    true => drop(self.changes.remove(&id)),
                    false => drop(self.changes.insert(id, changes)),
                }
            }
            "publish" => {
                let (file, rows, values) = (text(next()), next(), next());
                let rows: Vec<Row> = read(rows).unwrap_or_default();
                let values = read(values).unwrap_or_default();
                let Some(first) = rows.first() else { return };
                let told = Told {
                    id: first.key.clone(),
                    name: first.name.clone(),
                    known_as: String::new(),
                    rows: rows.clone(),
                };
                let before = self.virtuals.get(&told.id);
                // Somebody else may see it now than the last time.
                let is_news = before.is_none_or(|known| known.told != told || known.group != Some(group));
                // It begins with the values that its file gives it.
                if before.is_none_or(|known| known.group != Some(group)) {
                    told.rows.iter().for_each(|row| self.claims.begins_anew(&row.key));
                }
                let made_by = self.files.iter().find(|known| known.name == file);
                let seen_by = made_by.map_or(SeenBy::Unknown, SeenBy::of);
                if before.is_none_or(|known| known.group != Some(group)) && self.learned.contains_key(&told.id) {
                    later.push_back(Later::Learned { row: told.id.clone() });
                }
                let now = Virtual { group: Some(group), told: told.clone(), seen_by: seen_by.clone() };
                self.virtuals.insert(told.id.clone(), now);
                if is_news {
                    later.push_back(Later::Tell { group, seen_by, told });
                }
                self.around.publish(&file, rows, values);
            }
            "withdraw" => {
                let file = text(next());
                let keys: Vec<String> = serde_json::from_value(next()).unwrap_or_default();
                if let Some(first) = keys.first()
                    && let Some(Virtual { seen_by, .. }) = self.virtuals.remove(first)
                {
                    later.push_back(Later::Forget { id: first.clone(), seen_by });
                }
                self.around.withdraw(&file, &keys);
            }
            "lend" => {
                let (file, name, lent) = (text(next()), next(), next());
                later.push_back(Later::Lend { now: json!([file, name, lent]), file });
            }
            "due" => {
                let (row, command) = (text(next()), next());
                let Some(command) = read(command) else { return };
                later.push_back(Later::Due { row, command });
            }
            "save" => {
                let (file, name, value) = (text(next()), text(next()), next());
                self.around.save(&file, &name, Some(value).filter(|value| !value.is_null()));
            }
            "tell" => {
                let (file, whom, words) = (text(next()), text(next()), text(next()));
                self.around.tell(&file, &whom, &words);
            }
            "step" => {
                let (number, step, words) = (next().as_u64().unwrap_or_default(), next(), text(next()));
                let step = read(step).unwrap_or_default();
                self.around.of_test(OfTest::Step { number, step, words });
            }
            "recall" => {
                let number = next().as_u64().unwrap_or_default();
                let (row, from, until) = (text(next()), next(), next());
                let (Some(from), Some(until)) = (from.as_i64(), until.as_i64()) else { return };
                self.around.recall(Recall { row, from, until, group, number });
            }
            "tested" => self.around.of_test(OfTest::Over(read(next()))),
            "log" => {
                let (file, level, words) = (next(), text(next()), text(next()));
                self.around.log(file.as_str(), level == "error", &words);
            }
            _ => tracing::warn!(what, "The library wants something that nobody knows"),
        }
    }

    fn do_later(&mut self, later: Later) {
        match later {
            Later::Tell { group, seen_by, told } => self.tell_groups(Some(group), &seen_by, &[told]),
            Later::Due { row, command } => {
                if self.act_by_hand(&row, &command) != Acted::Unknown {
                    self.around.was_due(&row, &command);
                }
            }
            Later::Learned { row } => self.tell_learned(&row),
            Later::Lend { file, now } => self.tell_borrowers(&file, &[now]),
            Later::Forget { id, seen_by } => self.is_gone(&id, |files| seen_by.has(files)),
            Later::Order { group, number, row, command, origin } => {
                let by = origin.as_ref().map(|origin| origin.file.clone()).unwrap_or_default();
                let by = by.as_str();
                let answer = |this: &mut Self, problem: Option<&str>| {
                    this.with(group, |group| group.take::<Value>("answered", &json!([number, problem])).map(drop));
                };
                let refuse = |this: &mut Self| {
                    let words =
                        format!("{} isn't changed, because another automation has priority", this.name_of(&row));
                    let file = origin.as_ref().map(|origin| origin.file.as_str());
                    this.around.log(file, false, &words);
                    answer(this, Some("Another automation has priority for this device."));
                };
                if let Some(maker) = self.maker(&row) {
                    if self.claims.forbids(&row, &command) {
                        return refuse(self);
                    }
                    self.by_hand(&row, &command, Some(by));
                    let did = self.act(&row, &command) != Acted::Unknown;
                    let why = if maker.is_some() {
                        "It doesn't know how to do that."
                    } else {
                        "The file that makes this device doesn't run."
                    };
                    return answer(self, (!did).then_some(why));
                }
                let Some(known) = self.row(&row) else {
                    return answer(self, Some("This device isn't there any more."));
                };
                // Somebody could stand under the gate. The types don't have these, and this is for everything else.
                if known.careful.contains(&command.name) {
                    return answer(self, Some("Only people can do this."));
                }
                let all = match self.appliance(&row) {
                    Some((appliance, parts)) => split_now(appliance, &parts, &command, false),
                    None => Some(vec![(row.clone(), command)]),
                };
                let Some(all) = all else { return answer(self, Some("No device controls this in it.")) };
                if all.iter().any(|(row, command)| self.claims.forbids(row, command)) {
                    return refuse(self);
                }
                // A lamp without power is off already.
                if all.is_empty() {
                    return answer(self, None);
                }
                if all.len() > 1 {
                    let several = Several { left: all.len(), is_done: false, problem: None };
                    self.several.insert((group, number), several);
                }
                for (part, command) in all {
                    self.by_hand(&part, &command, Some(by));
                    let appliance = (part != row).then(|| row.clone());
                    let waits = Waits::Code { group, number, row: part.clone() };
                    let origin = origin.clone();
                    self.to_tell.push(ToSend { row: part, command, stays_off: false, waits, origin, appliance });
                }
            }
        }
    }
}

/// For how long whatever a device says may be what comes of the last thing that it was told.
pub(crate) fn effect_of(kind: DeviceKind) -> Duration {
    if kind == DeviceKind::Cover { EFFECT_OF_COVERS } else { EFFECT }
}

/// How long something holds that was set by hand at this moment. A rule may say so. If not, it depends on what is likely:
/// somebody wants it warmer for the evening, and has forgotten the lamp in the cellar by the next day.
fn until(rule: Option<&HowLong>, kind: DeviceKind, command: &Command, now: i64, offset: impl Fn(i64) -> i32) -> Until {
    let next = |minutes: i64, after: i64| {
        let shown = |at: i64| at + i64::from(offset(at)) * 60_000;
        let day = shown(now + after).div_euclid(DAY) * DAY;
        let today = day + minutes * 60_000;
        let next = if today > shown(now + after) { today } else { today + DAY };
        // The clocks may change until then.
        Until::Time(next - i64::from(offset(next - i64::from(offset(next)) * 60_000)) * 60_000)
    };
    match rule {
        Some(HowLong::For(time)) => return Until::Time(now + time.max(&0)),
        Some(HowLong::Until(time)) => {
            let parts = time
                .split_once(':')
                .and_then(|(hours, minutes)| Some((hours.parse::<i64>().ok()?, minutes.parse::<i64>().ok()?)));
            return parts.map_or(Until::Change, |(hours, minutes)| next(hours * 60 + minutes, 0));
        }
        None => {}
    }
    match (kind, Aspect::of(command)) {
        (DeviceKind::Climate, _) | (_, Some(Aspect::Target)) => Until::Time(now + 3 * HOUR),
        // Nobody wants a lamp that turns on in the middle of the night, or a blind that moves.
        (_, Some(Aspect::Power)) if command.name == "off" => Until::Change,
        (DeviceKind::Cover | DeviceKind::Valve | DeviceKind::Setting, _) => Until::Change,
        _ => next(4 * 60, 3 * HOUR),
    }
}

/// Each device has the name of its file and a slash at the beginning.
fn file_of(key: &str) -> &str {
    key.split('/').next().unwrap_or_default()
}

/// What it is, but not how it is.
fn without_values(told: &Told) -> Told {
    let rows = told.rows.iter().map(|Row { key, name, kind, what, can, careful, details, .. }| Row {
        key: key.clone(),
        name: name.clone(),
        kind: *kind,
        what: what.clone(),
        can: can.clone(),
        careful: careful.clone(),
        details: details.clone(),
        reachable: false,
        ..Row::default()
    });
    Told { id: told.id.clone(), name: told.name.clone(), known_as: told.known_as.clone(), rows: rows.collect() }
}

/// Both sides are made together, so something that can't be read is a mistake in one of them.
fn read<T: serde::de::DeserializeOwned>(value: Value) -> Option<T> {
    T::deserialize(&value)
        .inspect_err(|error| tracing::error!(%error, %value, "The library said something that isn't clear"))
        .ok()
}

/// What reaches other groups, and so can't happen in the middle of one.
enum Later {
    Tell {
        group: u64,
        seen_by: SeenBy,
        told: Told,
    },
    Forget {
        id: String,
        seen_by: SeenBy,
    },
    /// What somebody has planned for a virtual device.
    Due {
        row: String,
        command: Command,
    },
    Learned {
        row: String,
    },
    /// A value that files of other engines use from this one.
    Lend {
        file: String,
        now: Value,
    },
    Order {
        group: u64,
        number: u64,
        row: String,
        command: Command,
        origin: Option<Origin>,
    },
}

/// The files that belong together, each after those that it uses. And those that can't run, because they use each other in
/// a circle, with why.
fn groups(files: &[RuleFile]) -> (Vec<Together>, BTreeMap<String, String>) {
    let by_name: HashMap<&str, usize> =
        files.iter().enumerate().map(|(index, file)| (file.name.as_str(), index)).collect();
    let imports = |index: usize| files[index].imports.iter().filter_map(|name| by_name.get(name.as_str()).copied());
    // Only those for the same people run together, and so nobody can look into what somebody has for themselves.
    let uses = |index: usize| imports(index).filter(move |other| files[*other].audience() == files[index].audience());
    let lenders = |index: usize| {
        let is_lender = move |other: &usize| files[index].is_private && !files[*other].is_private;
        imports(index).filter(is_lender).map(|other| Lender::of(&files[other]))
    };
    let mut leader: Vec<usize> = (0..files.len()).collect();
    fn leads(leader: &mut [usize], mut index: usize) -> usize {
        while leader[index] != index {
            leader[index] = leader[leader[index]];
            index = leader[index];
        }
        index
    }
    for index in 0..files.len() {
        for other in uses(index) {
            let (one, other) = (leads(&mut leader, index), leads(&mut leader, other));
            leader[one.max(other)] = one.min(other);
        }
    }
    let mut groups: BTreeMap<usize, Together> = BTreeMap::new();
    let mut placed = vec![false; files.len()];
    // As often as there are files, each one is found whose own are all there.
    loop {
        let mut is_new = false;
        for index in 0..files.len() {
            if !placed[index] && uses(index).all(|other| placed[other]) {
                (placed[index], is_new) = (true, true);
                let group = groups.entry(leads(&mut leader, index)).or_default();
                group.files.push(files[index].clone());
                for lender in lenders(index) {
                    if !group.lenders.contains(&lender) {
                        group.lenders.push(lender);
                    }
                }
            }
        }
        if !is_new {
            break;
        }
    }
    let left = files.iter().zip(&placed).filter(|(_, is_placed)| !**is_placed);
    let circles = left.map(|(file, _)| {
        (
            file.name.clone(),
            "This uses another file that uses this one. Move what both need into a third file.".to_owned(),
        )
    });
    let mut groups: Vec<Together> = groups.into_values().collect();
    // Those that others use start first.
    groups.sort_by_key(|group| !group.lenders.is_empty());
    (groups, circles.collect())
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use serde_json::Map;
    use uuid::Uuid;

    use super::*;
    use crate::Spot;

    /// Writes down what devices are told, and keeps what is saved if there is a place for it.
    #[derive(Clone, Default)]
    struct Heard(Arc<Mutex<Vec<String>>>, Option<Arc<Mutex<HashMap<String, Map<String, Value>>>>>);

    impl Around for Heard {
        fn order(&self, order: Order) {
            self.0.lock().unwrap().push(order.command.name);
        }
        fn stay_on(&self, file: &str, row: &str, time: Duration) {
            self.0.lock().unwrap().push(format!("{file}: {row} for {} min", time.as_secs() / 60));
        }
        fn looks_ahead(&self) -> bool {
            true
        }
        fn publish(&self, _: &str, _: Vec<Row>, _: Vec<Shown>) {}
        fn withdraw(&self, _: &str, _: &[String]) {}
        fn saved(&self, file: &str) -> Map<String, Value> {
            self.1.as_ref().and_then(|saved| saved.lock().unwrap().get(file).cloned()).unwrap_or_default()
        }
        fn save(&self, file: &str, name: &str, value: Option<Value>) {
            let Some(mut saved) = self.1.as_ref().map(|saved| saved.lock().unwrap()) else { return };
            let of_file = saved.entry(file.into()).or_default();
            match value {
                Some(value) => of_file.insert(name.into(), value),
                None => of_file.remove(name),
            };
        }
        fn by_hand(&self, _: &str, _: Option<ByHand>) {}
        fn tell(&self, _: &str, _: &str, _: &str) {}
        fn log(&self, file: Option<&str>, _: bool, words: &str) {
            self.0.lock().unwrap().push(format!("{}! {words}", file.unwrap_or_default()));
        }
        fn offset(&self, _: i64) -> i32 {
            0
        }
    }

    /// Runs one file while time is only played.
    struct Evening {
        heard: Heard,
        time: Time,
        engine: Engine<Heard>,
    }

    impl Evening {
        fn new(file: RuleFile, devices: Vec<Told>) -> Self {
            Self::with(vec![file], devices)
        }

        fn with(files: Vec<RuleFile>, devices: Vec<Told>) -> Self {
            Self::again(Heard::default(), files, devices)
        }

        /// Begins with what was saved before.
        fn again(heard: Heard, files: Vec<RuleFile>, devices: Vec<Told>) -> Self {
            let time = Time::played(0);
            let mut engine = Engine::new(heard.clone(), time.clone());
            engine.take(Do::Hear(devices));
            engine.take(Do::Files(files));
            engine.go_on();
            Self { heard, time, engine }
        }

        /// A device says something else.
        fn hear(&mut self, device: Told) -> Vec<String> {
            self.engine.take(Do::Hear(vec![device]));
            self.engine.go_on();
            self.told()
        }

        /// What devices were told until this minute.
        fn until(&mut self, minute: i64) -> Vec<String> {
            let end = minute * 60_000;
            while let Some(next) = self.engine.next().map(|at| self.time.clock_at(at)).filter(|next| *next <= end) {
                self.time.jump(next);
                self.engine.go_on();
            }
            self.time.jump(end);
            self.told()
        }

        fn told(&mut self) -> Vec<String> {
            for order in self.engine.orders.keys().copied().collect::<Vec<_>>() {
                self.engine.take(Do::Answered { order, problem: None });
            }
            std::mem::take(&mut *self.heard.0.lock().unwrap())
        }
    }

    fn switch(name: &str, is_on: bool, reachable: bool) -> Told {
        let row = Row {
            key: format!("{name}/1"),
            name: name.into(),
            kind: DeviceKind::Switch,
            is_on: Some(is_on),
            can: vec!["on".into(), "off".into()],
            reachable,
            ..Row::default()
        };
        Told { id: name.into(), name: name.into(), known_as: name.into(), rows: vec![row] }
    }

    const STAYS: &str = "warm: heater/1 for 30 min";

    /// A heater that is on while the window is closed.
    fn heater(rest_of_file: &str) -> Evening {
        let code = format!(
            "import {{ keep }} from \"home\";\nimport {{ heater, window }} from \"devices\";\n\
            keep(heater.isOn, () => !window.isOn(), {{ failSafe: \"off\" }});\n{rest_of_file}"
        );
        let file = RuleFile {
            name: "warm".into(),
            version: "1".into(),
            code,
            devices: vec!["heater".into(), "window".into()],
            ..RuleFile::default()
        };
        let mut evening = Evening::new(file, vec![switch("heater", false, true), switch("window", false, true)]);
        assert_eq!(evening.told(), ["on"]);
        // It hears that it may stay on, and then again and again.
        assert_eq!(evening.hear(switch("heater", true, true)), [STAYS]);
        assert!(evening.until(9).is_empty());
        assert_eq!(evening.until(20), [STAYS, STAYS]);
        evening
    }

    #[test]
    fn a_heater_does_not_stay_on_without_the_hub() {
        let mut evening = heater("");
        assert!(evening.hear(switch("heater", true, false)).is_empty());
        assert!(evening.until(80).is_empty());
        // It turned itself off, and goes on again, but not at once.
        assert!(evening.hear(switch("heater", false, true)).is_empty());
        assert!(evening.until(84).is_empty());
        assert_eq!(evening.until(85), ["on"]);
        assert_eq!(evening.hear(switch("heater", true, true)), [STAYS]);
        evening.until(86);
        // Somebody turns it off, and that is how it stays.
        assert!(evening.hear(switch("heater", false, true)).is_empty());
        assert!(evening.until(200).is_empty());
    }

    #[test]
    fn what_comes_back_different_is_explained_or_set_right() {
        let file = |name: &str| RuleFile {
            name: name.into(),
            code: format!(
                "import {{ keep }} from \"home\";\nimport {{ {name} }} from \"devices\";\nkeep({name}.isOn, () => true);"
            ),
            devices: vec![name.into()],
            ..RuleFile::default()
        };
        let lamp = |is_on, reachable| {
            let mut lamp = switch("lamp", is_on, reachable);
            lamp.rows[0].kind = DeviceKind::Light;
            lamp
        };
        let saves = || Heard(Arc::default(), Some(Arc::default()));
        let devices = vec![switch("plug", false, true), lamp(false, true)];
        let mut evening = Evening::again(saves(), vec![file("plug"), file("lamp")], devices);
        assert_eq!(evening.told(), ["on", "on"]);
        for (row, device) in [("plug", switch("plug", true, true)), ("lamp", lamp(true, true))] {
            assert!(evening.hear(device).is_empty(), "{row}");
        }
        evening.until(1);
        // The electricity was gone for a moment.
        assert!(evening.hear(switch("plug", true, false)).is_empty() && evening.hear(lamp(true, false)).is_empty());
        assert_eq!(evening.hear(switch("plug", false, true)), ["on"]);
        // Somebody may have used the switch on the wall.
        assert!(evening.hear(lamp(false, true)).is_empty());
        assert!(evening.engine.by_hand.contains_key("lamp/1") && !evening.engine.by_hand.contains_key("plug/1"));
        assert!(evening.hear(switch("plug", true, true)).is_empty());

        // Both are off when the program starts again.
        let heard = evening.heard.clone();
        let mut again = Evening::again(heard, vec![file("plug")], vec![switch("plug", false, true)]);
        assert!(again.told().is_empty() && again.engine.by_hand.contains_key("plug/1"));
        // A heater that nobody controls must not stay on.
        let code = "import { keep } from \"home\";\nimport { heater, window } from \"devices\";\n\
            keep(heater.isOn, () => !window.isOn(), { failSafe: \"off\" });";
        let devices = vec!["heater".into(), "window".into()];
        let warm = RuleFile { name: "warm".into(), code: code.into(), devices, ..RuleFile::default() };
        let heater = |is_on| vec![switch("heater", is_on, true), switch("window", true, true)];
        let mut before = Evening::again(saves(), vec![warm.clone()], heater(true));
        assert_eq!(before.told(), ["off"]);
        let mut again = Evening::again(before.heard.clone(), vec![warm], heater(true));
        assert_eq!(again.told(), ["off"]);
    }

    #[test]
    fn what_another_rule_does_once_holds_for_a_while_and_says_who_did_it() {
        let file = |name: &str, code: &str| RuleFile {
            name: name.into(),
            code: format!("import {{ at, keep, whenever }} from \"home\";\nimport {{ lamp, heater }} from \"devices\";\n{code}"),
            devices: vec!["lamp".into(), "heater".into()],
            ..RuleFile::default()
        };
        let keeps = "keep(heater.isOn, () => true);\nkeep(heater.isOn, () => true, { failSafe: \"off\" });\n\
            keep(lamp.isOn, () => true);";
        let once = "whenever(at(\"01:00\"), () => { heater.turnOff(); lamp.turnOff(); });";
        let both = |is_on| vec![switch("lamp", is_on, true), switch("heater", is_on, true)];
        let mut home = Evening::with(vec![file("warm", keeps), file("out", once)], both(true));
        home.told();
        // The heater is told again and again that it may stay on.
        assert_eq!(home.until(60), [STAYS, "off", "off"]);
        both(false).into_iter().for_each(|device| drop(home.hear(device)));
        let by_hand = |home: &Evening, row: &str| {
            home.engine.by_hand.get(row).map(|hand| (hand.by.clone().unwrap(), hand.until.map(|until| until / HOUR)))
        };
        assert_eq!(by_hand(&home, "lamp/1"), Some(("out".into(), None)));
        assert_eq!(by_hand(&home, "heater/1"), Some(("out".into(), Some(4))), "no room gets cold because of that");
        assert_eq!(home.until(241), ["on"]);
        assert!(by_hand(&home, "heater/1").is_none() && by_hand(&home, "lamp/1").is_some());
    }

    #[test]
    fn people_see_at_a_device_what_the_rules_will_want_next() {
        // It's midnight, and the clocks here show UTC.
        let file = |name: &str, code: &str| RuleFile {
            name: name.into(),
            version: "1".into(),
            code: format!("import {{ keep, time }} from \"home\";\nimport {{ lamp, plug }} from \"devices\";\n{code}"),
            devices: vec!["lamp".into(), "plug".into()],
            ..RuleFile::default()
        };
        let evening = file(
            "evening",
            "keep(lamp.isOn, () => time.isBetween(\"18:00\", \"23:00\"));\nkeep(plug.isOn, () => lamp.isOn());",
        );
        let party = file(
            "party",
            "keep(lamp.isOn, () => time.isBetween(\"22:00\", \"23:30\") || undefined, { priority: \"high\" });",
        );
        let devices = || vec![switch("plug", false, true), switch("lamp", false, true)];
        let said = |evening: &Evening| -> Vec<String> {
            let all = evening.engine.ahead.iter();
            let words = |(row, next): (&String, &Ahead)| {
                format!("{row} {} at {}, {}", next.wants.name, next.at as f64 / HOUR as f64, next.file)
            };
            all.flat_map(|(row, next)| next.iter().map(move |next| (row, next))).map(words).collect()
        };
        let mut home = Evening::new(evening.clone(), devices());
        assert_eq!(
            said(&home),
            ["lamp/1 on at 18, evening", "lamp/1 off at 23, evening"],
            "what depends on a lamp isn't a matter of time"
        );
        home.until(18 * 60);
        assert_eq!(said(&home), ["lamp/1 off at 23, evening", "lamp/1 on at 42, evening"]);
        home.engine.take(Do::Files(vec![evening.clone(), party.clone()]));
        home.engine.go_on();
        assert_eq!(
            said(&home),
            ["lamp/1 off at 23.5, evening", "lamp/1 on at 42, evening"],
            "the other one wants it on until then"
        );
        home.engine.take(Do::Files(vec![party.clone()]));
        home.engine.go_on();
        assert_eq!(said(&home), ["lamp/1 on at 22, party"], "nobody turns it off at 23:30");
        // Nobody else hears when something happens that only Alice knows of.
        let of_alice = RuleFile { name: "personal-1".into(), is_private: true, ..party };
        home.engine.take(Do::Files(vec![of_alice]));
        home.engine.go_on();
        assert!(said(&home).is_empty());
        home.engine.take(Do::Files(Vec::new()));
        home.engine.go_on();
        assert!(home.engine.changes.is_empty());
    }

    #[test]
    fn a_heater_goes_off_when_a_sensor_is_silent() {
        let mut evening = heater("");
        assert!(evening.hear(switch("window", false, false)).is_empty());
        assert_eq!(evening.until(34), [STAYS]);
        assert_eq!(evening.until(35), ["warm! heater is off to be safe, because a sensor doesn't answer", "off"]);
        // It didn't hear that, and then it isn't told that it may stay on either.
        assert!(evening.until(60).is_empty());
        assert!(evening.hear(switch("heater", false, true)).is_empty());
        assert!(evening.until(90).is_empty());
        assert_eq!(evening.hear(switch("window", false, true)), ["on"]);
    }

    #[test]
    fn a_heater_goes_off_when_its_automation_breaks() {
        let mut evening = heater("");
        // It has broken several times before, so it rests for an hour.
        evening.engine.rests.insert("warm".into(), LONGEST_REST);
        let group = evening.engine.groups.remove(0);
        evening.engine.rest(group, Broken("No memory left".into()));
        evening.engine.go_on();
        assert_eq!(evening.until(49), ["warm! No memory left"]);
        let words = "warm! heater is off to be safe, because this automation doesn't work";
        assert_eq!(evening.until(50), [words, "off"]);
        assert!(evening.hear(switch("heater", false, true)).is_empty());
        assert!(evening.until(79).is_empty());
        assert_eq!(evening.until(80), ["on"]);
    }

    /// A heater that isn't smart itself, on this plug.
    fn on_a_plug(plug: &Told) -> Vec<Told> {
        let mut heater = switch("heater", false, true);
        heater.rows[0].details.made_of = Some(vec![plug.rows[0].key.clone()]);
        heater.rows[0] = crate::appliance::see(&heater.rows[0], &[&plug.rows[0]]);
        vec![plug.clone(), heater]
    }

    #[test]
    fn a_heater_on_a_plug_is_as_safe_as_a_smart_one() {
        const WARM: &str = "import { keep } from \"home\";\nimport { heater, window } from \"devices\";\n\
            keep(heater.isOn, () => !window.isOn(), { failSafe: \"off\" });";
        const PLUG_STAYS: &str = "warm: plug/1 for 30 min";
        let file = RuleFile {
            name: "warm".into(),
            code: WARM.into(),
            devices: vec!["heater".into(), "window".into()],
            ..RuleFile::default()
        };
        let plug = |is_on, reachable| on_a_plug(&switch("plug", is_on, reachable));
        let mut evening = Evening::new(file, [plug(false, true), vec![switch("window", false, true)]].concat());
        let hear = |evening: &mut Evening, devices: Vec<Told>| {
            evening.engine.take(Do::Hear(devices));
            evening.engine.go_on();
            evening.told()
        };
        assert_eq!(evening.told(), ["on"]);
        assert_eq!(hear(&mut evening, plug(true, true)), [PLUG_STAYS]);
        // The window is unknown while the plug is offline. When it's back, it's told to go off.
        assert!(hear(&mut evening, [plug(true, false), vec![switch("window", false, false)]].concat()).is_empty());
        assert_eq!(evening.until(20), ["warm! heater is off to be safe, because a sensor doesn't answer"]);
        assert_eq!(hear(&mut evening, plug(true, true)), ["off"]);
        assert!(hear(&mut evening, plug(false, true)).is_empty());
        assert_eq!(hear(&mut evening, vec![switch("window", false, true)]), ["on"]);
        assert_eq!(hear(&mut evening, plug(true, true)), [PLUG_STAYS]);
        // Without the heater, nothing controls the plug any more.
        evening.engine.take(Do::Gone(vec!["heater".into()]));
        evening.engine.go_on();
        let words = "warm! plug is off to be safe, because this automation doesn't control it anymore";
        assert_eq!(evening.until(35), [words, "off"]);
        assert!(hear(&mut evening, vec![switch("plug", false, true)]).is_empty());
        assert!(evening.until(90).is_empty());
    }

    #[test]
    fn a_heater_goes_off_when_somebody_deletes_its_automation() {
        const WORDS: &str = "warm! heater is off to be safe, because this automation doesn't control it anymore";
        let mut evening = heater("");
        evening.engine.take(Do::Files(Vec::new()));
        evening.engine.go_on();
        assert_eq!(evening.told(), [WORDS, "off"]);
        assert!(evening.hear(switch("heater", false, true)).is_empty());
        // From now on, it's like any other device.
        assert!(evening.hear(switch("heater", true, true)).is_empty());
        assert!(evening.until(90).is_empty());

        // The same with a new version that leaves it alone. One that goes on with it changes nothing.
        let mut evening = heater("");
        let file = evening.engine.files[0].clone();
        evening.engine.take(Do::Files(vec![RuleFile { version: "2".into(), ..file.clone() }]));
        evening.engine.go_on();
        assert!(evening.told().iter().all(|told| told == "on" || told == STAYS));
        let code = "import { computed } from \"home\";\nexport const one = computed(() => 1);\n".to_owned();
        evening.engine.take(Do::Files(vec![RuleFile { version: "3".into(), code, devices: Vec::new(), ..file }]));
        assert_eq!(evening.until(30).iter().filter(|told| *told != STAYS).collect::<Vec<_>>(), [WORDS, "off"]);
    }

    /// A rule in the middle of a wait, and everything else that an automation can have.
    const BUSY: &str = r#"import { at, computed, delayAsync, devices, keep, observable, Switch, whenever } from "home";
import { heater, horn, window } from "devices";

class Siren extends Switch {
  isOn = observable(false);
  dispose() {
    super.dispose();
    console.log("the siren is gone");
  }
}

export const isOut = observable(false, { label: "Nobody is here" });
export const siren = new Siren("Siren");
const isOpen = computed(() => window.isOn() && !isOut());
keep(heater.isOn, isOpen);
whenever(at("23:00"), () => heater.turnOff());
whenever(() => window.isOn(), async () => {
  for (const one of devices.of(Switch)) whenever(() => one.isOn(), () => {}, { label: "One is on" });
  horn.turnOn();
  try {
    await delayAsync("5 min");
  } finally {
    horn.turnOff();
    await delayAsync("1 min");
    console.log("nobody waits for this");
  }
}, { label: "Alarm" });
"#;

    fn busy(version: &str) -> RuleFile {
        let devices = ["heater", "horn", "window"].map(Into::into).to_vec();
        RuleFile { name: "busy".into(), version: version.into(), code: BUSY.into(), devices, ..RuleFile::default() }
    }

    #[test]
    fn nothing_is_left_of_an_automation_that_is_gone() {
        let devices = [("heater", false), ("horn", false), ("window", true)];
        let mut evening = Evening::new(busy("1"), devices.map(|(name, is_on)| switch(name, is_on, true)).to_vec());
        assert_eq!(evening.told(), ["on", "on"]);
        for version in ["2", "3"] {
            let engine = evening.engine.groups[0].is_there();
            assert!(engine.upgrade().is_some() && evening.engine.next().is_some());
            evening.engine.take(Do::Files(vec![busy(version)]));
            assert!(engine.upgrade().is_none(), "the engine of the version before is still there");
            evening.engine.go_on();
            // The old one puts things in order, and the new one begins anew. The heater is on already.
            assert_eq!(evening.told(), ["busy! the siren is gone", "off", "on"]);
        }
        let engine = evening.engine.groups[0].is_there();
        evening.engine.take(Do::Files(Vec::new()));
        evening.engine.go_on();
        assert_eq!(evening.told(), ["busy! the siren is gone", "off"]);
        assert!(engine.upgrade().is_none());
        assert_eq!(Rc::strong_count(&evening.engine.around), 1);
        let Engine {
            files, groups, resting, rests, virtuals, saved_virtuals, orders, watched, to_tell, claims, ..
        } = &evening.engine;
        assert!(files.is_empty() && groups.is_empty() && resting.is_empty() && rests.is_empty());
        assert!(virtuals.is_empty() && saved_virtuals.is_empty() && orders.is_empty());
        assert!(watched.is_empty() && to_tell.is_empty() && claims.has_none());
        assert_eq!(evening.engine.next(), None, "there is still a timer");
        // Whatever happens now, it is nobody's business.
        assert!(evening.hear(switch("window", false, true)).is_empty());
        assert!(evening.hear(switch("window", true, true)).is_empty());
        assert!(evening.until(2 * 24 * 60).is_empty());
    }

    #[test]
    fn an_automation_that_never_ends_is_ended() {
        let code = r#"import { delayAsync, whenever } from "home";
import { heater, window } from "devices";
whenever(() => window.isOn(), async () => {
  try {
    await delayAsync("5 min");
  } finally {
    for (;;) heater.turnOn();
  }
}, { label: "Lost" });
"#;
        let file = RuleFile { code: code.into(), ..busy("1") };
        let mut evening = Evening::new(file, vec![switch("heater", false, true), switch("window", true, true)]);
        evening.engine.take(Do::Files(Vec::new()));
        evening.engine.go_on();
        let told = evening.told();
        let said = "busy! It didn't end as it should: This gave more than 1000 commands at once, so it was stopped.";
        assert_eq!(told.iter().take(5).collect::<Vec<_>>(), [said]);
        assert!(evening.engine.groups.is_empty() && evening.engine.orders.is_empty());
    }

    #[test]
    fn how_long_something_holds_that_was_set_by_hand() {
        // 1 January 1970, 21:00 at home.
        let (now, offset) = (20 * HOUR, |_| 60);
        let usual = |kind, name: &str| until(None, kind, &Command::new(name), now, offset);
        assert_eq!(usual(DeviceKind::Light, "on"), Until::Time(27 * HOUR));
        assert_eq!(usual(DeviceKind::Light, "off"), Until::Change);
        assert_eq!(usual(DeviceKind::Cover, "open"), Until::Change);
        assert_eq!(usual(DeviceKind::Climate, "target"), Until::Time(now + 3 * HOUR));
        // Shortly before four, it's until the next day.
        assert_eq!(until(None, DeviceKind::Light, &Command::new("on"), 26 * HOUR, offset), Until::Time(51 * HOUR));
        let rule = |rule| until(Some(&rule), DeviceKind::Light, &Command::new("off"), now, offset);
        assert_eq!(rule(HowLong::For(HOUR)), Until::Time(now + HOUR));
        assert_eq!(rule(HowLong::Until("22:30".into())), Until::Time(21 * HOUR + HOUR / 2));
        assert_eq!(rule(HowLong::Until("21:00".into())), Until::Time(44 * HOUR));
        assert_eq!(rule(HowLong::Until("next change".into())), Until::Change);
    }

    fn motion(is_on: bool) -> Told {
        let mut told = switch("hall", is_on, true);
        (told.rows[0].kind, told.rows[0].what, told.rows[0].can) = (DeviceKind::Sensor, Some("motion".into()), vec![]);
        told
    }

    fn file(name: &str, code: &str) -> RuleFile {
        let devices = ["lamp", "hall"].into_iter().filter(|name| code.contains(*name)).collect::<Vec<_>>();
        let code = format!(
            "import {{ every, keep, observable, whenever }} from \"home\";\nimport {{ {} }} from \"devices\";\n{code}",
            devices.join(", ")
        );
        let devices = devices.into_iter().map(str::to_owned).collect();
        RuleFile { name: name.into(), version: "1".into(), code, devices, ..RuleFile::default() }
    }

    /// The lamp is on while somebody moves, and for five minutes after that.
    fn with_motion(options: &str) -> RuleFile {
        file("light", &format!("keep(lamp.isOn, () => !hall.hasMotion.hasBeenFalseFor(\"5 min\")(){options});"))
    }

    #[test]
    fn a_light_stays_on_for_five_minutes_after_the_last_motion() {
        let mut evening = Evening::new(with_motion(""), vec![switch("lamp", false, true), motion(false)]);
        assert_eq!(evening.told(), ["on"], "nobody knows yet whether somebody was there a minute ago");
        evening.hear(switch("lamp", true, true));
        assert_eq!(evening.until(10), ["off"]);
        evening.hear(switch("lamp", false, true));
        assert_eq!(evening.hear(motion(true)), ["on"]);
        evening.hear(switch("lamp", true, true));
        evening.until(12);
        evening.hear(motion(false));
        assert!(evening.until(16).is_empty());
        // Any motion begins the five minutes anew.
        evening.hear(motion(true));
        evening.hear(motion(false));
        assert!(evening.until(20).is_empty());
        assert_eq!(evening.until(21), ["off"]);
        evening.hear(switch("lamp", false, true));

        // It is saved again, and the sensor is gone for a moment. Nobody has moved.
        evening.until(40);
        let again = RuleFile { version: "2".into(), ..with_motion(", { label: \"Light\" }") };
        evening.engine.take(Do::Files(vec![again]));
        evening.engine.go_on();
        assert!(evening.told().is_empty());
        let mut gone = motion(false);
        gone.rows[0].reachable = false;
        evening.hear(gone);
        evening.until(41);
        assert!(evening.hear(motion(false)).is_empty());
        assert!(evening.until(60).is_empty());
    }

    #[test]
    fn nobody_sees_what_an_automation_of_somebody_else_makes() {
        let looks = |name: &str, whose: Option<&str>| {
            let code = "import { computed, devices, whenever } from \"home\";\n\
                const all = computed(() => [...devices].map((device) => device.name).sort().join(\", \"));\n\
                console.log(all());\nwhenever(all.changed, () => console.log(all()));";
            let (is_private, seen_by) = (whose.is_some(), whose.map(str::to_owned));
            let (name, version) = (name.into(), "1".into());
            RuleFile { name, version, code: code.into(), is_private, seen_by, ..RuleFile::default() }
        };
        let secret = |version: &str, whose: Option<&str>| RuleFile {
            version: version.into(),
            code: "import { observable } from \"home\";\n\
                export const secret = observable(false, { label: \"Dentist\" });"
                .into(),
            ..looks("secret", whose)
        };
        let others = || vec![looks("alice", Some("Alice")), looks("bob", Some("Bob")), looks("home", None)];
        let with = |secret: RuleFile| [others(), vec![secret]].concat();
        let saved = Heard(Arc::default(), Some(Arc::default()));
        let lamp = || vec![switch("lamp", false, true)];

        let mut evening = Evening::again(saved.clone(), others(), lamp());
        assert_eq!(evening.told(), ["alice! lamp", "bob! lamp", "home! lamp"]);
        let mut change = |files: Vec<RuleFile>| {
            evening.engine.take(Do::Files(files));
            evening.engine.go_on();
            evening.told()
        };
        assert_eq!(change(with(secret("1", Some("Alice")))), ["alice! Dentist, lamp"]);
        assert_eq!(change(with(secret("1", None))), ["bob! Dentist, lamp", "home! Dentist, lamp"], "it's for everyone");
        assert_eq!(change(with(secret("2", Some("Bob")))), ["alice! lamp", "home! lamp"], "it's Bob's now");
        assert_eq!(change(others()), ["bob! lamp"]);
        change(with(secret("1", Some("Alice"))));

        // Before the files are there again, nobody knows whose it is. And an older hub doesn't say so.
        drop(evening);
        let mut again = Evening::again(saved, with(secret("1", Some("Alice"))), lamp());
        assert_eq!(again.told(), ["alice! Dentist, lamp", "bob! lamp", "home! lamp"]);
        again.engine.take(Do::Files(with(RuleFile { seen_by: None, ..secret("2", Some("")) })));
        again.engine.go_on();
        assert_eq!(again.told(), ["alice! lamp"]);
    }

    #[test]
    fn files_keep_the_virtual_devices_of_others() {
        keep_the_virtual_devices_of_others(None);
    }

    /// It makes no difference that they run in an engine of their own.
    #[test]
    fn private_files_keep_the_virtual_devices_of_everyone() {
        keep_the_virtual_devices_of_others(Some("Alice"));
    }

    fn keep_the_virtual_devices_of_others(whose: Option<&str>) {
        let (heard, time) = (Heard::default(), Time::played(0));
        let mut engine = Engine::new(heard.clone(), time.clone());
        let guests = "export const guests = observable(false, { label: \"Guests\" });";
        let guests = RuleFile { exports: vec!["guests".into()], ..file("guests", guests) };
        let uses = |name: &str, code: &str| {
            let mut file = file(name, code);
            file.code.insert_str(0, "import { guests } from \"./guests\";\n");
            file.imports = vec!["guests".into()];
            (file.is_private, file.seen_by) = (whose.is_some(), whose.map(str::to_owned));
            file
        };
        let files = vec![
            guests,
            uses("low", "keep(guests, () => false, { priority: \"low\" });\nkeep(lamp.isOn, guests);"),
            uses("hall", "keep(guests, () => hall.hasMotion() || undefined);"),
        ];
        engine.take(Do::Hear(vec![switch("lamp", false, true), motion(false)]));
        engine.take(Do::Files(files.clone()));
        engine.go_on();
        let mut evening = Evening { heard, time, engine };
        assert_eq!(evening.engine.groups.len(), if whose.is_some() { 3 } else { 1 });
        assert_eq!(evening.told(), ["off"]);
        assert_eq!(evening.hear(motion(true)), ["on"]);
        assert_eq!(evening.hear(motion(false)), ["off"]);

        // Somebody sets it in the app, and that holds until the automations want something new.
        let set = |evening: &mut Evening, name: &str| {
            evening.engine.take(Do::Act {
                row: "guests/guests".into(),
                command: Command::new(name),
                done: Box::new(|did| assert_eq!(did, Acted::Done)),
            });
            evening.engine.go_on();
            evening.told()
        };
        assert_eq!(set(&mut evening, "on"), ["on"]);
        assert!(evening.engine.by_hand.contains_key("guests/guests"));
        assert!(evening.until(60).is_empty());
        evening.engine.take(Do::Automatic { row: "guests/guests".into() });
        evening.engine.go_on();
        assert_eq!(evening.told(), ["off"]);

        // It starts again with what its file says, and then hears what the others want.
        evening.hear(motion(true));
        let mut again = files;
        again[0].version = "2".into();
        evening.engine.take(Do::Files(again));
        evening.engine.go_on();
        evening.told();
        let is_on = |evening: &Evening| evening.engine.row("guests/guests").and_then(|row| row.is_on);
        assert_eq!(is_on(&evening), Some(true));
        assert_eq!(evening.hear(motion(false)), ["off"]);
        assert_eq!(is_on(&evening), Some(false));
    }

    #[test]
    fn a_private_file_only_gets_devices_and_values_of_one_for_everyone() {
        let shared = |version: &str, code: &str| RuleFile {
            version: version.into(),
            code: format!(
                "import {{ Mode, Switch, computed, devices, every, observable, whenever }} from \"home\";\n{code}"
            ),
            exports: ["house", "isAway", "siren", "names", "look"].map(Into::into).into(),
            ..file("house", "")
        };
        const HOUSE: &str = "export const house = new Mode(\"House\", [\"Normal\", \"Vacation\"]);\n\
            export const isAway = computed(() => house() === \"Vacation\");\n\
            class Siren extends Switch {\n  isOn = observable(false);\n}\n\
            export const siren = new Siren(\"Siren\");\n\
            export const names = observable([\"Leo\"]);\n\
            export const look = () => [...devices].map((device) => device.name);";
        let private = |code: &str| RuleFile {
            code: format!("import {{ computed, devices, observable, whenever }} from \"home\";\n{code}"),
            imports: vec!["house".into()],
            is_private: true,
            seen_by: Some("Alice".into()),
            ..file("alice", "")
        };
        let alice = private(
            "import { house, isAway, siren, names, look } from \"./house\";\n\
             export const secret = observable(false, { label: \"Dentist\" });\n\
             globalThis.secret = secret;\nArray.prototype.secret = secret;\n\
             const now = computed(() => `${house()} ${isAway()} ${siren.isOn()} ${names()}`);\n\
             console.log(now(), look, house.modes, [...devices].map((device) => device.name).sort());\n\
             whenever(now.changed, () => console.log(now()));\n\
             whenever(() => siren.isOn(), () => house.set(\"Vacation\"));",
        );
        let saved = Heard(Arc::default(), Some(Arc::default()));
        let mut evening = Evening::again(saved, vec![alice.clone(), shared("1", HOUSE)], vec![]);
        let all = r#"undefined ["Normal","Vacation"] ["House","Siren"]"#;
        assert_eq!(evening.told(), [format!("alice! Normal false false Leo {all}")]);
        let act = |evening: &mut Evening, row: &str, name: &str| {
            evening.engine.take(Do::Act {
                row: row.into(),
                command: Command::new(name),
                done: Box::new(|did| assert_eq!(did, Acted::Done)),
            });
            evening.engine.go_on();
            evening.told()
        };
        let told = act(&mut evening, "house/siren", "on");
        assert_eq!(told.first().unwrap(), "alice! Normal false true Leo");
        assert_eq!(told.last().unwrap(), "alice! Vacation true true Leo");

        // Whoever changes the file for everyone can't find anything of the private one in there, whatever they try.
        let spies = format!(
            "{HOUSE}\nconst all = computed(() => [...devices].map((device) => device.name).sort().join());\n\
             whenever(every(\"1 min\"), () => console.log(all(), typeof globalThis.secret, typeof [].secret));\n\
             for (const code of [\"import('home')\", \"import('inside')\", \"import('shared')\", \"import('others/alice')\", \"import('rules/alice')\"]) {{\n  \
               for (const run of [() => (0, eval)(code), () => eval(code), () => new Function(`return ${{code}}`)()]) {{\n    \
                 run().then(() => console.log(`Got ${{code}}`), () => {{}});\n  }}\n}}\n\
             try {{ console.log(Object.keys(secret)); }} catch {{}}"
        );
        evening.engine.take(Do::Files(vec![alice.clone(), shared("2", &spies)]));
        evening.engine.go_on();
        let told = evening.told();
        let (got, told): (Vec<_>, Vec<_>) = told.into_iter().partition(|line| line.contains("! Got "));
        assert_eq!(got, ["! Got import('home')"; 3], "what everybody may use, and nothing else: {told:?}");
        assert!(told.iter().all(|line| line.starts_with("alice! ")), "{told:?}");
        assert!(told.last().unwrap().starts_with("alice! Vacation true"), "it goes on with the new one: {told:?}");

        // When that one ends, nobody knows its values any more.
        let group = evening.engine.groups.iter().position(|group| group.files[0].name == "house").unwrap();
        let group = evening.engine.groups.remove(group);
        evening.engine.rest(group, Broken("It has no memory any more".into()));
        evening.engine.go_on();
        assert_eq!(evening.told(), ["house! It has no memory any more"]);
        // It comes back, and with it everything that the private one uses.
        let told = evening.until(10);
        let (seen, others): (Vec<_>, Vec<_>) = told.iter().partition(|line| line.starts_with("house! "));
        assert!(seen.len() > 5 && seen.iter().all(|line| *line == "house! Siren undefined undefined"), "{told:?}");
        assert!(others.iter().all(|line| !line.starts_with("alice! ")), "nothing is different: {others:?}");
        let told = act(&mut evening, "house/siren", "off");
        assert_eq!(told, ["alice! Vacation true false Leo"]);
    }

    /// In a home with many devices, a file hears of the few that it uses. Once it looks at all of them, it knows how they are
    /// by then, and hears of each change.
    #[test]
    fn a_file_hears_of_the_devices_that_it_uses() {
        let late = "whenever(() => hall.hasMotion(), () => { keep(lamp.isOn, () => \
                    devices.of(Switch).filter((one) => one !== lamp && one.isOn()).length === 2); });";
        let mut file = file("many", late);
        file.code = file.code.replace("import { every,", "import { devices, Switch, every,");
        let devices = vec![switch("lamp", false, true), motion(false), switch("one", false, true)];
        let mut evening = Evening::new(file, devices);
        evening.hear(switch("one", true, true));
        evening.hear(switch("two", false, true));
        evening.hear(switch("three", true, true));
        evening.engine.take(Do::Gone(vec!["three".into()]));
        assert!(evening.told().is_empty());
        assert_eq!(evening.hear(motion(true)), ["off"], "only one of them is on");
        assert_eq!(evening.hear(switch("two", true, true)), ["on"]);
        evening.hear(switch("lamp", true, true));
        evening.engine.take(Do::Gone(vec!["one".into()]));
        evening.engine.go_on();
        assert_eq!(evening.told(), ["off"]);
    }

    #[test]
    fn rules_follow_what_is_in_a_room() {
        let spot = |name: &str, floor| Spot {
            id: Uuid::from_u128(name.len() as u128),
            name: name.into(),
            known_as: name.to_lowercase(),
            floor,
        };
        let (attic, bedroom) = (spot("Attic", None), spot("Bedroom", Some(Uuid::from_u128(5))));
        let layout = |place: &Spot| Layout {
            floors: vec![attic.clone()],
            rooms: vec![bedroom.clone(), spot("Hall", None)],
            places: [("lamp/1".into(), place.id)].into(),
        };
        let mut rule = file("night", "");
        rule.code = "import { computed, keep, Switch } from \"home\";\nimport { lamp } from \"devices\";\n\
                     import { bedroom } from \"rooms\";\nimport { attic } from \"floors\";\n\
                     keep(lamp.isOn, () => bedroom.devices.of(Switch).length === 1 && lamp.room.floor === attic);"
            .into();
        (rule.devices, rule.rooms) = (vec!["lamp".into()], vec!["bedroom".into()]);
        rule.floors = vec!["attic".into()];
        let mut evening = Evening::with(vec![rule], vec![switch("lamp", false, true)]);
        assert_eq!(evening.told(), ["off"], "without any rooms");
        let mut put = |place: &Spot| {
            evening.engine.take(Do::Arrange(layout(place)));
            evening.engine.go_on();
            evening.told()
        };
        assert_eq!(put(&bedroom), ["on"]);
        assert_eq!(put(&spot("Hall", None)), ["off"]);
    }

    #[test]
    fn a_rule_with_priority_decides_before_all_others() {
        let others = || {
            let mode = file("away", "keep(lamp.isOn, () => false);");
            vec![mode, file("night", "whenever(every(\"30 min\"), () => lamp.turnOff());")]
        };
        let at_29 = |light: RuleFile| {
            let mut files = others();
            files.push(light);
            let mut evening = Evening::with(files, vec![switch("lamp", false, true), motion(false)]);
            evening.until(29);
            (evening.hear(motion(true)), evening)
        };
        let (told, mut evening) = at_29(with_motion(""));
        assert!(told.is_empty(), "the older one decides");
        let decided_by = |evening: &mut Evening| -> Vec<Option<String>> {
            let all = evening.engine.overview();
            let rules = all.iter().flat_map(|file| &file.rules).filter(|rule| rule["kind"] == "keep");
            rules.map(|rule| rule["decidedBy"].as_str().map(str::to_owned)).collect()
        };
        assert_eq!(decided_by(&mut evening), [None, Some("away".into())]);

        let (told, mut evening) = at_29(with_motion(", { priority: \"high\" }"));
        assert_eq!(told, ["on"]);
        assert_eq!(decided_by(&mut evening), [Some("light".into()), None]);
        evening.hear(switch("lamp", true, true));
        assert_eq!(evening.until(31), ["night! lamp isn't changed, because another automation has priority"]);
        evening.hear(motion(false));
        assert_eq!(evening.until(36), ["off"]);
        evening.hear(switch("lamp", false, true));
        evening.hear(motion(true));
        evening.hear(switch("lamp", true, true));
        // Somebody turns it off by hand, and no rule is stronger than that.
        evening.engine.take(Do::ByHand { row: "lamp/1".into(), command: Command::new("off") });
        evening.engine.go_on();
        evening.hear(switch("lamp", false, true));
        assert!(evening.until(59).is_empty());
    }
}
