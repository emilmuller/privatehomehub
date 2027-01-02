//! What rules would have done with a time that was recorded.
//!
//! They run the way they always do, but the time is played, and the devices only exist here: they do at once what they are
//! told. Whatever people did to a device is in it, except where a `keep` decides about it, because one compares what
//! rules want and not who was faster. Nothing here reaches a device or anybody's phone.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, VecDeque},
    sync::Arc,
    time::{Duration, Instant},
};

use hub_house_line::{Row, RuleFile};
use hub_protocol::house::{Command, DeviceKind, PreviewStep};
use jiff::Timestamp;
use parking_lot::Mutex;
use serde_json::{Map, Value};

use crate::{
    Around, Layout, Order,
    appliance::{is_appliance, made_of, see},
    claims::{Aspect, ByHand, are_same},
    engine::{Do, Engine, OF_ALL, Prices, Recall, Shown, Told, WeatherHour, effect_of},
    time::Time,
    trial::OfTest,
};

/// How many minutes the clocks at home are ahead of UTC, at a moment in milliseconds since 1970.
pub type Offset = Arc<dyn Fn(i64) -> i32 + Send + Sync>;

/// How a part of a device was from one moment until another: each change with its moment, the first one at the beginning.
pub type Earlier = Arc<dyn Fn(&str, i64, i64) -> Vec<(i64, Row)> + Send + Sync>;

/// A time that was recorded, the way that rules would have seen it. All moments are in milliseconds since 1970.
#[derive(Clone)]
pub struct Past {
    pub from: i64,
    pub to: i64,
    /// How the devices were when it began.
    pub devices: Vec<Told>,
    /// Since when each of their parts had been like that, by its key.
    pub since: BTreeMap<String, i64>,
    /// What came then, the earliest first.
    pub then: Vec<(i64, Then)>,
    /// Where the home is: latitude and longitude.
    pub place: Option<(f64, f64)>,
    /// How the weather was, in the order of the time.
    pub weather: Vec<WeatherHour>,
    /// What electricity cost.
    pub electricity: Prices,
    /// The rooms as they are today.
    pub layout: Layout,
    pub offset: Offset,
    /// The values that each file begins with, by their names.
    pub saved: BTreeMap<String, Map<String, Value>>,
    /// For rules that go by what was some time ago, which can be before all of this.
    pub earlier: Earlier,
}

#[derive(Debug, Clone)]
pub enum Then {
    /// How a device was from then on.
    Said(Told),
    /// Something happened at a part of a device, such as `pressed`.
    Happened { device: String, row: String, event: String },
    /// A rule told a part of a device to do this, so what the device said next was not somebody's doing.
    Ordered { row: String, command: Command },
    /// Somebody set a value of a file or a virtual device, such as a mode of the house.
    Set { row: String, command: Command },
}

/// What came of it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Played {
    /// Each part of a device that can be set, by its key.
    pub rows: BTreeMap<String, PlayedRow>,
    pub messages: Vec<PlayedMessage>,
    /// What went wrong, with the file that it was in.
    pub problems: Vec<(Option<String>, String)>,
    /// It took too long, so it only went on until here.
    pub until: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct PlayedRow {
    pub name: String,
    pub kind: DeviceKind,
    pub unit: Option<String>,
    /// Those that did something with it, or that have made it.
    pub files: BTreeSet<String>,
    pub steps: Vec<PreviewStep>,
}

impl PlayedRow {
    fn is_about(&mut self, row: &Row) {
        (self.name, self.kind, self.unit) = (row.name.clone(), row.kind, row.unit.clone());
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlayedMessage {
    pub at: i64,
    pub file: String,
    pub whom: String,
    pub words: String,
}

/// What the rules want from the devices that only exist here.
#[derive(Default)]
pub(crate) struct Wanted {
    orders: Vec<Order>,
    made: BTreeMap<String, (String, Row)>,
    messages: Vec<(String, String, String)>,
    pub problems: Vec<(Option<String>, String)>,
    pub of_test: VecDeque<OfTest>,
    recalls: Vec<Recall>,
    saved: BTreeMap<String, Map<String, Value>>,
}

pub(crate) struct Stage {
    wanted: Arc<Mutex<Wanted>>,
    offset: Offset,
}

impl Around for Stage {
    fn order(&self, order: Order) {
        self.wanted.lock().orders.push(order);
    }
    fn publish(&self, file: &str, rows: Vec<Row>, _: Vec<Shown>) {
        self.wanted.lock().made.extend(rows.into_iter().map(|row| (row.key.clone(), (file.to_owned(), row))));
    }
    fn withdraw(&self, _: &str, _: &[String]) {}
    fn saved(&self, file: &str) -> Map<String, Value> {
        self.wanted.lock().saved.get(file).cloned().unwrap_or_default()
    }
    fn save(&self, file: &str, name: &str, value: Option<Value>) {
        let mut wanted = self.wanted.lock();
        let all = wanted.saved.entry(file.into()).or_default();
        match value {
            Some(value) => drop(all.insert(name.into(), value)),
            None => drop(all.remove(name)),
        }
    }
    fn stay_on(&self, _: &str, _: &str, _: Duration) {}
    fn recall(&self, recall: Recall) {
        self.wanted.lock().recalls.push(recall);
    }
    fn by_hand(&self, _: &str, _: Option<ByHand>) {}
    fn tell(&self, file: &str, whom: &str, words: &str) {
        self.wanted.lock().messages.push((file.into(), whom.into(), words.into()));
    }
    fn of_test(&self, of_test: OfTest) {
        self.wanted.lock().of_test.push_back(of_test);
    }
    fn log(&self, file: Option<&str>, is_error: bool, words: &str) {
        let mut wanted = self.wanted.lock();
        let new = (file.map(str::to_owned), words.to_owned());
        if is_error && !wanted.problems.contains(&new) {
            wanted.problems.push(new);
        }
    }
    fn offset(&self, at: i64) -> i32 {
        (self.offset)(at)
    }
}

/// Has these files live through it, and gives up after `longest`. This needs a stack of 4 MB.
pub fn play(past: &Past, files: Vec<RuleFile>, longest: Duration) -> Played {
    let began = Instant::now();
    let mut play = Play::begin(past, files);
    for (at, then) in &past.then {
        play.go_on_until((*at).min(past.to), || began.elapsed() < longest);
        if began.elapsed() >= longest || *at > past.to {
            break;
        }
        play.take(then);
    }
    play.go_on_until(past.to, || began.elapsed() < longest);
    let mut played = play.played;
    played.until = (play.time.clock() < past.to).then(|| play.time.clock());
    played.problems = std::mem::take(&mut play.wanted.lock().problems);
    played
}

/// A home that only exists here, while rules run in it.
pub(crate) struct Play {
    pub time: Time,
    pub engine: Engine<Stage>,
    pub wanted: Arc<Mutex<Wanted>>,
    /// How the devices are here, and how they really were.
    pub here: BTreeMap<String, Told>,
    recorded: BTreeMap<String, Told>,
    /// When a rule told a part of a device something in the real past.
    ordered: HashMap<(String, Aspect), i64>,
    earlier: Earlier,
    pub played: Played,
}

impl Play {
    pub fn begin(past: &Past, files: Vec<RuleFile>) -> Self {
        let time = Time::played(past.from);
        let mut saved = past.saved.clone();
        // What the devices were told last, and what no name stands for, is as it is today and not as it was.
        saved.remove(OF_ALL);
        saved.values_mut().for_each(|all| all.retain(|name, _| !name.starts_with(['#', '?'])));
        let wanted = Arc::new(Mutex::new(Wanted { saved, ..Wanted::default() }));
        let mut engine = Engine::new(Stage { wanted: wanted.clone(), offset: past.offset.clone() }, time.clone());
        let mut here: BTreeMap<_, _> = past.devices.iter().map(|told| (told.id.clone(), told.clone())).collect();
        let recorded = here.clone();
        see_appliances(&mut here);
        engine.take(Do::Place(past.place));
        engine.take(Do::Weather(past.weather.clone()));
        engine.take(Do::Electricity(past.electricity.clone()));
        engine.take(Do::Arrange(past.layout.clone()));
        engine.take(Do::Hear(here.values().cloned().collect()));
        let mut since = past.since.clone();
        for row in here.values().flat_map(|told| &told.rows).filter(|row| is_appliance(row)) {
            let parts = row.details.made_of.iter().flatten().filter_map(|part| past.since.get(part));
            since.extend(parts.max().map(|at| (row.key.clone(), *at)));
        }
        engine.has_been_so(&since);
        engine.take(Do::Files(files));
        engine.go_on();
        let (ordered, earlier, played) = (HashMap::new(), past.earlier.clone(), Played::default());
        let mut play = Self { time, engine, wanted, here, recorded, ordered, earlier, played };
        play.obey();
        play
    }

    /// Does what the rules want at some time until then.
    pub fn go_on_until(&mut self, until: i64, may_go_on: impl Fn() -> bool) {
        while let Some(next) = self.engine.next().map(|next| self.time.clock_at(next)).filter(|next| *next <= until) {
            if !may_go_on() {
                return;
            }
            self.time.jump(next);
            self.engine.go_on();
            self.obey();
        }
        self.time.jump(until);
    }

    pub fn take(&mut self, then: &Then) {
        match then {
            Then::Said(told) => {
                let now = self.merged(told);
                self.recorded.insert(told.id.clone(), told.clone());
                if self.here.get(&told.id) == Some(&now) {
                    return;
                }
                self.is_now(now);
            }
            Then::Happened { device, row, event } => {
                self.engine.take(Do::Happened { device: device.clone(), row: row.clone(), event: event.clone() });
            }
            Then::Ordered { row, command } => {
                if let Some(aspect) = Aspect::of(command) {
                    self.ordered.insert((row.clone(), aspect), self.time.clock());
                }
                return;
            }
            Then::Set { row, command } => {
                self.engine.take(Do::Act { row: row.clone(), command: command.clone(), done: Box::new(drop) });
            }
        }
        self.engine.go_on();
        self.obey();
    }

    /// The rules hear that a device is like this.
    pub fn is_now(&mut self, told: Told) {
        self.here.insert(told.id.clone(), told.clone());
        let changed = [vec![told], see_appliances(&mut self.here)].concat();
        self.engine.take(Do::Hear(changed));
    }

    /// How a device is here after it was recorded like this: what it measures is new, and what can be set only is if
    /// somebody has set it.
    fn merged(&self, told: &Told) -> Told {
        let (before, here) = (self.recorded.get(&told.id), self.here.get(&told.id));
        let row_of =
            |told: Option<&Told>, key: &str| told.and_then(|told| told.rows.iter().find(|row| row.key == key).cloned());
        let mut now = told.clone();
        for row in &mut now.rows {
            let (Some(before), Some(here)) = (row_of(before, &row.key), row_of(here, &row.key)) else { continue };
            let effect = effect_of(row.kind).as_millis() as i64;
            let mut is_other = false;
            for aspect in Aspect::ALL {
                let is_new = match (aspect.now(&before), aspect.now(row)) {
                    (Some(before), Some(now)) => !are_same(&before, &now),
                    (before, now) => before.is_some() != now.is_some(),
                };
                let ordered = self.ordered.get(&(row.key.clone(), aspect));
                let was_ordered = ordered.is_some_and(|at| self.time.clock() - at < effect);
                // Nobody has told the lamp here to turn on, or it already has.
                let is_set = is_new && !was_ordered && !self.engine.decides(&row.key, aspect);
                if !is_set && aspect.now(&here).is_some() {
                    is_other |= aspect.now(&here) != aspect.now(row);
                    aspect.copy(&here, row);
                }
            }
            if is_other {
                row.state = here.state.clone();
            }
        }
        now
    }

    /// Has the devices do what the rules want, which may start other rules.
    pub fn obey(&mut self) {
        const ROUNDS: usize = 50;
        for _ in 0..ROUNDS {
            let (orders, recalls) = {
                let mut wanted = self.wanted.lock();
                (std::mem::take(&mut wanted.orders), std::mem::take(&mut wanted.recalls))
            };
            if orders.is_empty() && recalls.is_empty() {
                break;
            }
            for recall in recalls {
                let rows = (self.earlier)(&recall.row, recall.from, recall.until);
                self.engine.take(Do::Recalled { recall, rows });
            }
            let mut changed = Vec::new();
            for Order { id, row: key, command, stays_off, origin, appliance, .. } in orders {
                let found = self.here.values_mut().find(|told| told.rows.iter().any(|row| row.key == key));
                if let Some(told) = found {
                    if let Some(row) = told.rows.iter_mut().find(|row| row.key == key) {
                        obey(row, &command, stays_off);
                        if Aspect::of(&command).is_none() {
                            let played = self.played.rows.entry(key.clone()).or_default();
                            played.is_about(row);
                            played.steps.push(PreviewStep { does: Some(command), ..step(row, self.time.clock()) });
                        }
                    }
                    changed.push(told.clone());
                }
                let seen = self.played.rows.entry(appliance.unwrap_or(key)).or_default();
                seen.files.extend(origin.map(|origin| origin.file));
                self.engine.take(Do::Answered { order: id, problem: None });
            }
            changed.extend(see_appliances(&mut self.here));
            self.engine.take(Do::Hear(changed));
            self.engine.go_on();
        }
        self.look();
    }

    /// Writes down what is different.
    fn look(&mut self) {
        let clock = self.time.clock();
        let mut wanted = self.wanted.lock();
        let messages = std::mem::take(&mut wanted.messages);
        self.played.messages.extend(messages.into_iter().map(|(file, whom, words)| PlayedMessage {
            at: clock,
            file,
            whom,
            words,
        }));
        let made = wanted.made.values().map(|(file, row)| (Some(file), row));
        for (file, row) in self.here.values().flat_map(|told| &told.rows).map(|row| (None, row)).chain(made) {
            let step = step(row, clock);
            if step == (PreviewStep { at: step.at, ..PreviewStep::default() }) {
                continue;
            }
            // Most of the time nothing is new.
            let known = self.played.rows.get_mut(&row.key);
            let played = match known {
                Some(known) => known,
                None => self.played.rows.entry(row.key.clone()).or_default(),
            };
            if played.name != row.name {
                played.is_about(row);
            }
            if let Some(file) = file.filter(|file| !played.files.contains(*file)) {
                played.files.insert(file.clone());
            }
            match played.steps.last_mut() {
                Some(last) if (PreviewStep { at: step.at, does: None, ..last.clone() }) == step => {}
                Some(last) if last.at == step.at && last.does.is_none() => *last = step,
                _ => played.steps.push(step),
            }
        }
    }
}

/// Lamps that aren't smart themselves are the way that their parts are. Returns those that are different now.
fn see_appliances(here: &mut BTreeMap<String, Told>) -> Vec<Told> {
    let is_one = |told: &&Told| told.rows.first().is_some_and(is_appliance);
    let see = |told: &Told| {
        let find = |key: &str| here.values().flat_map(|told| &told.rows).find(|row| row.key == key);
        let now: Vec<Row> = told.rows.iter().map(|row| see(row, &made_of(row, find))).collect();
        (now != told.rows).then(|| Told { rows: now, ..told.clone() })
    };
    let changed: Vec<Told> = here.values().filter(is_one).filter_map(see).collect();
    here.extend(changed.iter().map(|told| (told.id.clone(), told.clone())));
    changed
}

fn step(row: &Row, clock: i64) -> PreviewStep {
    let at = Timestamp::from_millisecond(clock).unwrap_or_default();
    PreviewStep { at, does: None, is_on: row.is_on, level: row.level, target: row.target, mode: row.mode.clone() }
}

/// Has a part of a device be the way that a rule wants it. See [`Order::stays_off`] for the last one.
pub(crate) fn obey(row: &mut Row, command: &Command, stays_off: bool) {
    let number = command.to.as_f64();
    let power = |row: &mut Row, is_on: bool| {
        if stays_off {
            return;
        }
        row.is_on = Some(is_on);
        row.state = Some(match (row.kind, is_on) {
            (DeviceKind::Cover | DeviceKind::Valve, true) => "open".into(),
            (DeviceKind::Cover | DeviceKind::Valve, false) => "closed".into(),
            (_, true) => "on".into(),
            (_, false) => "off".into(),
        });
    };
    match command.name.as_str() {
        "on" => power(row, true),
        "off" => power(row, false),
        "level" | "open" | "close" => {
            let level = match command.name.as_str() {
                "open" => Some(100.),
                "close" => Some(0.),
                _ => number,
            };
            row.level = row.level.and(level);
            if row.kind != DeviceKind::Media {
                power(row, level.is_some_and(|level| level > 0.));
            }
        }
        "target" => row.target = number,
        "mode" => {
            row.mode = command.to.as_str().map(str::to_owned);
            if row.kind == DeviceKind::Climate {
                row.is_on = Some(row.mode.as_deref() != Some("off"));
                row.state = row.mode.clone();
            }
        }
        "warmth" => {
            (row.details.warmth, row.details.color) = (number, None);
            power(row, true);
        }
        "color" => {
            (row.details.color, row.details.warmth) = (command.to.as_str().map(str::to_owned), None);
            power(row, true);
        }
        "lock" => row.state = Some("locked".into()),
        "unlock" => row.state = Some("unlocked".into()),
        "mute" => row.details.is_muted = command.to.as_bool(),
        "app" => {
            power(row, true);
            row.details.app = command.to.as_str().map(str::to_owned);
        }
        "play" => row.state = Some("playing".into()),
        "pause" => row.state = Some("paused".into()),
        _ => {}
    }
}
