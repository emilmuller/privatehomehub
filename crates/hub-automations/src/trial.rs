//! Runs the tests that files bring along, see `packages/home/src/tests.ts`.
//!
//! Each test gets a home that only exists for it. It has the same devices as the real one, but they are at rest: lamps are
//! off, doors are closed and nobody moves. Its clock goes on when the test says so. So a test says the same tomorrow,
//! whatever somebody has turned on until then. Only the files that belong together run in it.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::{Duration, Instant},
};

use hub_house_line::{Row, RuleFile, RulesTried, TestProblem, TriedTest};
use hub_protocol::house::{Command, DeviceKind, PreviewStep};
use jiff::{Timestamp, civil::Date, tz::TimeZone};
use serde::Deserialize;

use crate::{
    Layout, Offset, Past, PriceSpan, Prices, Then, Told, WeatherHour,
    appliance::{is_appliance, made_of, split_now},
    past::{Play, PlayedRow, obey},
};

/// A Wednesday on which day and night are about equally long everywhere. A test can ask for another day.
const DAY: &str = "2027-03-17";
/// So long everything has been the way it is when a test begins.
const AT_REST_FOR: i64 = 30 * 24 * 3_600_000;
/// What a test waits for without saying how long has to happen until then.
const LONGEST_WAIT: i64 = 7 * 24 * 3_600_000;
/// So much of what has happened is enough to see what went wrong.
const MOST_LINES: usize = 40;

/// What the homes for the tests are made of.
pub struct TestHome {
    pub devices: Vec<Told>,
    /// Latitude and longitude.
    pub place: Option<(f64, f64)>,
    pub layout: Layout,
    pub offset: Offset,
}

/// What the code of a test wants from the home that it runs in.
#[derive(Debug)]
pub enum OfTest {
    Step {
        number: u64,
        step: Box<Step>,
        words: String,
    },
    /// It's over, and this is what was wrong.
    Over(Option<Wrong>),
}

/// See `Step` in `packages/home/src/host.ts`.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Step {
    until: Option<f64>,
    row: Option<Row>,
    command: Option<Command>,
    of: Option<String>,
    event: Option<String>,
    rows: Vec<String>,
    connected: bool,
}

#[derive(Debug, Deserialize)]
pub struct Wrong {
    words: String,
    #[serde(default)]
    at: Option<String>,
}

/// A test as its file says it.
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct Listed {
    words: String,
    #[serde(default)]
    on: Option<String>,
    #[serde(default)]
    at: Option<String>,
}

/// Starts these files in a home that doesn't exist, and runs the tests of those that it's about. Gives up after `longest`.
/// This needs a stack of 4 MB.
pub fn try_out(home: &TestHome, files: &[RuleFile], about: &[String], longest: Duration) -> RulesTried {
    let began = Instant::now();
    let mut tried = RulesTried::default();
    let day = midnight(DAY, &home.offset).unwrap_or_default();
    let mut first = Play::begin(&home.at_rest(day), files.to_vec());
    let broken = first.engine.broken();
    tried.broken = broken.into_iter().filter(|(file, _)| about.contains(file)).collect();
    for file in about {
        for (index, test) in first.engine.tests_of(file).unwrap_or_default().into_iter().enumerate() {
            let problem = match test.on.as_deref().map_or(Some(day), |on| midnight(on, &home.offset)) {
                _ if began.elapsed() >= longest => Some(only("The tests before this took too long, so it didn't run")),
                Some(day) => {
                    let play = Play::begin(&home.at_rest(day), files.to_vec());
                    Trial { play, day, set: Vec::new(), lines: Vec::new() }.run(
                        file,
                        (index, test.clone()),
                        home,
                        || began.elapsed() < longest,
                    )
                }
                None => Some(only("There is no such day")),
            };
            tried.tests.push(TriedTest { file: file.clone(), words: test.words, place: test.at, problem });
        }
    }
    tried
}

fn only(words: &str) -> TestProblem {
    TestProblem { words: words.into(), ..TestProblem::default() }
}

/// When a day begins at home, in milliseconds since 1970.
fn midnight(day: &str, offset: &Offset) -> Option<i64> {
    let shown = day.parse::<Date>().ok()?.to_zoned_datetime(TimeZone::UTC).ok()?.timestamp().as_millisecond();
    Some(shown - i64::from(offset(shown)) * 60_000)
}

impl TestHome {
    fn at_rest(&self, day: i64) -> Past {
        let mut devices = self.devices.clone();
        devices.iter_mut().flat_map(|told| &mut told.rows).for_each(rest);
        let keys = devices.iter().flat_map(|told| &told.rows).map(|row| row.key.clone());
        Past {
            from: day,
            to: i64::MAX,
            since: keys.map(|key| (key, day - AT_REST_FOR)).collect(),
            devices,
            then: Vec::new(),
            place: self.place,
            weather: vec![mild(day)],
            electricity: Prices { currency: String::new(), prices: vec![always_the_same(day)] },
            layout: self.layout.clone(),
            offset: self.offset.clone(),
            saved: BTreeMap::new(),
            // Nothing was before the day of a test.
            earlier: Arc::new(|_, _, _| Vec::new()),
        }
    }
}

/// The weather until a test says something else. `MILD` in `tests.ts` is the same.
fn mild(from: i64) -> WeatherHour {
    let until = from + 30 * 24 * 60 * 60 * 1000;
    WeatherHour { from, until, temperature: 10., precipitation: 0., wind: 2., gusts: None, clouds: 50. }
}

/// What electricity costs until a test says something else.
fn always_the_same(from: i64) -> PriceSpan {
    PriceSpan { from, until: mild(from).until, price: 1. }
}

/// How a part of a device is when nobody does anything with it.
fn rest(row: &mut Row) {
    row.reachable = true;
    let warmth = |celsius: f64| if row.unit.as_deref() == Some("°F") { celsius * 1.8 + 32. } else { celsius };
    let what = row.what.as_deref().unwrap_or_default();
    let (is_on, state) = match (row.kind, what) {
        (DeviceKind::Cover | DeviceKind::Valve, _)
        | (DeviceKind::Sensor, "door" | "window" | "opening" | "garage_door") => (false, "closed"),
        (DeviceKind::Sensor, "moisture" | "precipitation") => (false, "dry"),
        (DeviceKind::Sensor, _) => (false, "clear"),
        (DeviceKind::Lock, _) => (false, "locked"),
        (DeviceKind::Media, _) if row.can.iter().any(|can| can == "off") => (false, "off"),
        (DeviceKind::Media, _) => (false, "paused"),
        (DeviceKind::Vacuum, _) => (false, "docked"),
        // It's ready to heat, and has nothing to do.
        (DeviceKind::Climate, _) => (true, "idle"),
        _ => (false, "off"),
    };
    row.value = row.value.map(|_| match what {
        "temperature" => warmth(20.),
        "humidity" => 50.,
        "illuminance" => 100.,
        _ if row.kind == DeviceKind::Climate => warmth(20.),
        _ => 0.,
    });
    row.target = row.target.map(|_| warmth(20.));
    row.level = row.level.map(|_| if matches!(row.kind, DeviceKind::Cover | DeviceKind::Valve) { 0. } else { 100. });
    row.is_on = row.is_on.map(|_| is_on);
    row.state = row.state.as_ref().map(|_| state.into());
    if let Some(mode) = &mut row.mode {
        let modes = row.details.modes.clone();
        let has = |name: &str| modes.iter().find(|mode| *mode == name).cloned();
        let first = has("heat").or_else(|| has("auto")).or_else(|| modes.first().cloned());
        *mode = first.unwrap_or_else(|| mode.clone());
    }
    let details = &mut row.details;
    (details.app, details.title, details.by, details.album) = (None, None, None, None);
    details.cover = None;
    details.is_muted = details.is_muted.map(|_| false);
    details.power = details.power.map(|_| 0.);
    details.battery = details.battery.map(|_| 100.);
    details.warmth = details.warmth.map(|_| 2700.);
}

/// A test while it runs.
struct Trial {
    play: Play,
    /// When it began.
    day: i64,
    /// What the test has set, because the lines already have that.
    set: Vec<(i64, String)>,
    /// What it did, with the moment.
    lines: Vec<(i64, String)>,
}

impl Trial {
    fn run(
        mut self,
        file: &str,
        (index, test): (usize, Listed),
        home: &TestHome,
        may_go_on: impl Fn() -> bool,
    ) -> Option<TestProblem> {
        self.play.engine.try_test(file, index);
        self.settle();
        let mut waits_since = self.day;
        let wrong = loop {
            let next = self.play.wanted.lock().of_test.pop_front();
            match next {
                Some(OfTest::Over(wrong)) => break wrong,
                Some(OfTest::Step { number, step, words }) => {
                    if !words.is_empty() {
                        self.lines.push((self.play.time.clock(), words));
                    }
                    self.go(*step, &may_go_on);
                    self.play.engine.stepped(file, number);
                    self.settle();
                    waits_since = self.play.time.clock();
                }
                // The code waits for something that is no step, such as `untilAsync`.
                None => match self.play.engine.next().map(|next| self.play.time.clock_at(next)) {
                    Some(_) if !may_go_on() => break Some(Wrong { words: "This took too long".into(), at: test.at }),
                    Some(next) if next < waits_since + LONGEST_WAIT => self.play.go_on_until(next, &may_go_on),
                    _ => {
                        let words = "This waited for a week for something that didn't happen";
                        break Some(Wrong { words: words.into(), at: test.at });
                    }
                },
            }
        };
        let Wrong { words, at } = wrong?;
        let clock = self.play.time.clock();
        let happened = self.happened().into_iter().map(|(at, words)| format!("{}: {words}", self.clock(at, home)));
        Some(TestProblem { words, place: at, clock: self.clock(clock, home), happened: happened.collect() })
    }

    /// Lets the rules do what follows.
    fn settle(&mut self) {
        self.play.engine.go_on();
        self.play.obey();
    }

    fn go(&mut self, step: Step, may_go_on: &impl Fn() -> bool) {
        let Step { until, row, command, of, event, rows, connected } = step;
        if let Some(until) = until {
            return self.play.go_on_until(until as i64, may_go_on);
        }
        if let Some(row) = row {
            return self.is_now(row, command);
        }
        if !rows.is_empty() {
            return self.change(|row| {
                if rows.contains(&row.key) {
                    row.reachable = connected;
                }
            });
        }
        match (of, event, command) {
            (Some(row), Some(event), _) => {
                let device = self.play.here.values().find(|told| told.rows.iter().any(|one| one.key == row));
                let device = device.map(|told| told.id.clone()).unwrap_or_default();
                self.play.take(&Then::Happened { device, row, event });
            }
            (Some(row), None, Some(command)) => self.play.take(&Then::Set { row, command }),
            _ => {}
        }
    }

    /// A device says from now on that it is like this.
    fn is_now(&mut self, now: Row, command: Option<Command>) {
        let (key, clock) = (now.key.clone(), self.play.time.clock());
        let rows = || self.play.here.values().flat_map(|told| &told.rows);
        let Some(known) = rows().find(|row| row.key == key) else {
            // Another file has made this device.
            if let Some(command) = command {
                self.play.take(&Then::Set { row: key, command });
            }
            return;
        };
        self.set.push((clock, key.clone()));
        let parts = made_of(known, |key| rows().find(|row| row.key == key));
        match command.filter(|_| is_appliance(known)) {
            // Somebody has switched its plug or its bulb.
            Some(command) => {
                let all = split_now(known, &parts, &command, true).unwrap_or_default();
                self.set.extend(all.iter().map(|(part, _)| (clock, part.clone())));
                self.change(|row| {
                    for (_, command) in all.iter().filter(|(part, _)| *part == row.key).cloned().collect::<Vec<_>>() {
                        obey(row, &command, false);
                    }
                });
            }
            None => self.change(|row| {
                if row.key == key {
                    row.clone_from(&now);
                }
            }),
        }
    }

    /// Changes some parts of the devices, and tells the rules.
    fn change(&mut self, change: impl Fn(&mut Row)) {
        let changed = self.play.here.values().filter_map(|told| {
            let mut now = told.clone();
            now.rows.iter_mut().for_each(&change);
            (now != *told).then_some(now)
        });
        for now in changed.collect::<Vec<_>>() {
            self.play.is_now(now);
        }
        self.settle();
    }

    /// Everything that somebody would have noticed until now, the last thing last.
    fn happened(&mut self) -> Vec<(i64, String)> {
        let mut all = std::mem::take(&mut self.lines);
        let set: BTreeSet<_> = self.set.drain(..).collect();
        for (key, row) in &self.play.played.rows {
            let steps = row.steps.iter().zip([None].into_iter().chain(row.steps.iter().map(Some)));
            let steps = steps.map(|(step, before)| (step.at.as_millisecond(), words_of(row, step, before)));
            // What is the way it was at the beginning is no news.
            let is_news = |(at, words): &(i64, String)| {
                !words.is_empty() && (*at, words) != (self.day, &words_of(row, &row.steps[0], None))
            };
            let steps = steps.filter(|(at, _)| !set.contains(&(*at, key.clone()))).filter(is_news);
            all.extend(steps.map(|(at, words)| (at, format!("{}: {words}", row.name))));
        }
        let messages = &self.play.played.messages;
        all.extend(messages.iter().map(|one| (one.at, format!("Message to {}: {}", one.whom, one.words))));
        // What came first stays first.
        all.sort_by_key(|(at, _)| *at);
        let now = self.play.time.clock();
        let problems = std::mem::take(&mut self.play.wanted.lock().problems);
        all.extend(problems.into_iter().map(|(_, words)| (now, format!("Problem: {words}"))));
        all.split_off(all.len().saturating_sub(MOST_LINES))
    }

    /// Such as `21:05`, or `Thu 07:00` once it's another day than the one on which the test began.
    fn clock(&self, at: i64, home: &TestHome) -> String {
        let shown =
            |at: i64| Timestamp::from_millisecond(at + i64::from((home.offset)(at)) * 60_000).unwrap_or_default();
        let (day, now) = (TimeZone::UTC.to_datetime(shown(self.day)), TimeZone::UTC.to_datetime(shown(at)));
        now.strftime(if day.date() == now.date() { "%H:%M" } else { "%a %H:%M" }).to_string()
    }
}

/// What is new about a part of a device, such as `on, 40%`.
fn words_of(row: &PlayedRow, step: &PreviewStep, before: Option<&PreviewStep>) -> String {
    let unit = row.unit.as_deref().unwrap_or_default();
    let is_open = matches!(row.kind, DeviceKind::Cover | DeviceKind::Valve);
    let is_on = step.is_on.filter(|_| before.is_none_or(|before| before.is_on != step.is_on));
    let is_on = is_on.map(|is_on| match (is_open, is_on) {
        (true, true) => "open",
        (true, false) => "closed",
        (false, true) => "on",
        (false, false) => "off",
    });
    let level = step.level.filter(|_| before.is_none_or(|before| before.level != step.level));
    let target = step.target.filter(|_| before.is_none_or(|before| before.target != step.target));
    let mode = step.mode.clone().filter(|_| before.is_none_or(|before| before.mode != step.mode));
    let does = step.does.as_ref().map(|command| match &command.to {
        serde_json::Value::Null => command.name.clone(),
        to => format!("{} {to}", command.name),
    });
    let words = [
        does,
        is_on.map(str::to_owned),
        level.map(|level| format!("{level}%")),
        target.map(|target| format!("set to {target} {unit}").trim_end().to_owned()),
        mode,
    ];
    words.into_iter().flatten().collect::<Vec<_>>().join(", ")
}
