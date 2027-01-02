//! What a change of the rules would do, tried with the last days out of the history.
//!
//! The history has every value of every device. From that come the devices as they were at each moment, and then the rules
//! live through it twice (`hub_automations::play`): the way they are, and after the change.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::Duration,
};

use hub_automations::{
    Past, Played, RuleFile, TestHome, Then, Told,
    appliance::{made_of, see},
    play, try_out,
};
use hub_history::{History, HistoryError, Kind, Moment, Reading, Series};
use hub_house_line::{PreviewRow, Row, RulesPreview, RulesTried};
use hub_matter::{Attribute, Said, Value};
use hub_protocol::house::{COMMANDS, Command, DeviceKind, PreviewMessage, Takes};
use jiff::{SignedDuration, Timestamp};
use serde_json::{Map, Value as Json};
use tokio::sync::oneshot;
use uuid::Uuid;

use crate::{
    SmartHome, SmartHomeError,
    automations::{APP, PLAN, in_words, offset, reading, told},
    guests::{Visitor, put, says, series},
    home::{CONNECTED, Device, part_of, refused, written},
    matter::{self, Values},
};

const MOST_DAYS: u32 = 30;
/// Nobody waits any longer for it. What there is until then is shown.
const LONGEST: Duration = Duration::from_secs(20);
/// So many values of one series are looked at. A plug that says its power each second has more in a week.
const MOST_VALUES: usize = 200_000;
/// Looks at so much of the time before, because a rule may ask since when something has been the way it is.
const LEAD: SignedDuration = SignedDuration::from_hours(24);
/// What is measured is only brought so often, in milliseconds. A plug says its power each second.
const OFTEN: i64 = 60_000;
/// The engine needs half a megabyte of it.
const STACK: usize = 4 * 1024 * 1024;

/// The values of each file, by their names.
type Kept = BTreeMap<String, Map<String, Json>>;

/// What changed about a device.
enum Change {
    Value(Attribute, Value),
    /// A guest said this under this name.
    Says(String, Json),
    Connected(bool),
    Happened {
        part: u16,
        event: &'static str,
    },
    /// A rule told this part to do something.
    Ordered {
        part: u16,
        command: Command,
    },
}

/// How a device was at a moment.
#[derive(Clone)]
enum Was {
    Matter(Values),
    /// One that the hub reaches in another way.
    Guest(Box<Row>),
}

/// A device, and all that is known about how it was.
struct Recorded {
    told: Told,
    id: Uuid,
    was: Was,
}

impl SmartHome {
    /// What would have been different in the last days if these files had run. `about` are those that somebody wants to
    /// change. What others at home have for themselves runs along, and nothing of it is told.
    pub async fn preview(
        &self,
        files: Vec<RuleFile>,
        about: &[String],
        days: u32,
    ) -> Result<RulesPreview, SmartHomeError> {
        let _only_one = self.0.rules.previews.lock().await;
        let (home, before) = (self.clone(), self.0.rules.files());
        let private: BTreeSet<String> =
            before.iter().chain(&files).filter(|file| file.is_private).map(|file| file.name.clone()).collect();
        let (done, played) = oneshot::channel();
        let work = move || {
            let past = home.past(days);
            // Nobody has to wait for one after the other.
            let played = past.map(|past| {
                std::thread::scope(|scope| {
                    let thread = std::thread::Builder::new().name("preview".into()).stack_size(STACK);
                    let other = thread.spawn_scoped(scope, || play(&past, before, LONGEST));
                    let after = play(&past, files, LONGEST);
                    let before = other.ok().and_then(|other| other.join().ok()).unwrap_or_default();
                    (past.from, past.to, before, after)
                })
            });
            let _ = done.send(played);
        };
        std::thread::Builder::new().name("preview".into()).stack_size(STACK).spawn(work)?;
        let Ok(played) = played.await else { return refused("The preview didn't work") };
        let (from, to, before, after) = played?;
        let is_about = |file: &String| about.contains(file);
        // What is somebody's own is only told to them, and they only ask about their own.
        let is_seen = |file: &String| is_about(file) || !private.contains(file);
        Ok(compare((from, to), before, after, is_about, is_seen))
    }

    /// Starts these files in a home with the same devices that doesn't exist, and runs the tests of those that it's about.
    pub async fn try_out(&self, files: Vec<RuleFile>, about: Vec<String>) -> Result<RulesTried, SmartHomeError> {
        let _only_one = self.0.rules.previews.lock().await;
        let rules = &self.0.rules;
        let zone = rules.zone();
        let home = TestHome {
            devices: self.0.devices.lock().values().filter_map(told).chain(self.0.guests.told()).collect(),
            place: rules.place(),
            layout: rules.layout.read().clone(),
            offset: Arc::new(move |at| offset(&zone, at)),
        };
        let (done, tried) = oneshot::channel();
        let work = move || drop(done.send(try_out(&home, &files, &about, LONGEST)));
        std::thread::Builder::new().name("tests".into()).stack_size(STACK).spawn(work)?;
        tried.await.or_else(|_| refused("The tests didn't run"))
    }

    /// The last days of all devices, the way the rules would have seen them.
    fn past(&self, days: u32) -> Result<Past, HistoryError> {
        let to = Timestamp::now();
        let from = to - SignedDuration::from_hours(24 * i64::from(days.clamp(1, MOST_DAYS)));
        let mut devices: Vec<Recorded> = self.0.devices.lock().values().filter_map(Recorded::of).collect();
        let (mut first, mut since, mut then) = (Vec::new(), BTreeMap::new(), Vec::new());
        {
            // How a lamp was comes from what its plug did.
            let guests = self.0.guests.all.lock();
            let (lamps, guests): (Vec<_>, Vec<_>) = guests.values().partition(|one| one.known.appliance.is_some());
            devices.extend(guests.into_iter().filter_map(Recorded::of_guest));
            first.extend(lamps.into_iter().filter_map(Visitor::told));
        }
        let early = from - LEAD;
        for device in devices {
            let (mut begin, changes) = device.past(&self.0.history, early, to)?;
            since.extend(begin.rows.iter().map(|row| (row.key.clone(), early.as_millisecond())));
            for (at, change) in changes {
                match change {
                    change if at > from.as_millisecond() => then.push((at, change)),
                    Then::Said(told) => {
                        for row in &told.rows {
                            let is_same = |before: &&Row| {
                                before.key == row.key && (before.is_on, &before.state) == (row.is_on, &row.state)
                            };
                            if !begin.rows.iter().any(|before| is_same(&before)) {
                                since.insert(row.key.clone(), at);
                            }
                        }
                        begin = told;
                    }
                    _ => {}
                }
            }
            first.push(begin);
        }
        let (saved, set) = self.kept(from, to)?;
        then.extend(set);
        // It keeps the order of what came at the same time.
        then.sort_by_key(|(at, _)| *at);
        let (rules, zone) = (&self.0.rules, self.0.rules.zone());
        Ok(Past {
            from: from.as_millisecond(),
            to: to.as_millisecond(),
            devices: first,
            since,
            then,
            place: rules.place(),
            weather: self.past_weather(from, to)?,
            electricity: rules.electricity.read().clone(),
            layout: rules.layout.read().clone(),
            offset: Arc::new(move |at| offset(&zone, at)),
            saved,
            earlier: {
                let home = self.clone();
                Arc::new(move |row, from, until| home.recall(row, from, until))
            },
        })
    }

    /// How a part of a device was from one moment until another, in milliseconds since 1970: each change with its moment.
    pub(crate) fn recall(&self, row: &str, from: i64, until: i64) -> Vec<(i64, Row)> {
        let Some((id, _)) = part_of(row) else { return Vec::new() };
        let device = self.0.devices.lock().get(&id).and_then(Recorded::of);
        let device = device.or_else(|| self.0.guests.all.lock().get(&id).and_then(Recorded::of_guest));
        let time = |at| Timestamp::from_millisecond(at).unwrap_or_default();
        let Some(device) = device else { return Vec::new() };
        let history = &self.0.history;
        let past = device.begins(history, time(from), time(until)).and_then(|begins| match begins {
            Some(begins) => Ok(Some((begins, device.past(history, begins, time(until))?))),
            None => Ok(None),
        });
        let (begins, (begin, changes)) = match past {
            Ok(Some(past)) => past,
            Ok(None) => return Vec::new(),
            Err(error) => {
                tracing::warn!(%error, row, "An automation can't look at the history");
                return Vec::new();
            }
        };
        let changes = changes.into_iter().filter_map(|(at, then)| match then {
            Then::Said(told) => Some((at, told)),
            _ => None,
        });
        let mut all: Vec<(i64, Row)> = Vec::new();
        for (at, told) in std::iter::once((begins.as_millisecond(), begin)).chain(changes) {
            let Some(now) = told.rows.into_iter().find(|one| one.key == row) else { continue };
            let is_new = all.last().is_none_or(|(before, last)| {
                let of_interest = |row: &Row| (row.reachable, row.is_on, row.state.clone(), row.mode.clone());
                of_interest(last) != of_interest(&now) || *last != now && at - before >= OFTEN
            });
            if is_new {
                all.push((at, now));
            }
        }
        all
    }

    /// A new appliance begins with the past of its parts, so that people can look at the last weeks of a lamp that was a plug
    /// until today. This takes a moment, and nobody waits for it.
    pub(crate) fn bring_past(&self, id: Uuid) {
        let (home, name) = (self.clone(), "past of an appliance".to_owned());
        let work = move || {
            if let Err(error) = home.take_past(id) {
                tracing::warn!(%error, "An appliance begins without the past of its parts");
            }
        };
        if let Err(error) = std::thread::Builder::new().name(name).spawn(work) {
            tracing::warn!(%error, "An appliance begins without the past of its parts");
        }
    }

    fn take_past(&self, id: Uuid) -> Result<(), HistoryError> {
        let devices = self.0.devices.lock();
        let guests = self.0.guests.all.lock();
        let Some(visitor) = guests.get(&id) else { return Ok(()) };
        let (to, lamp) = (visitor.known.added_at, visitor.known.guest.row.clone());
        let mut from = to - SignedDuration::from_hours(24 * i64::from(MOST_DAYS));
        let parts: BTreeSet<Uuid> = visitor.parts.keys().filter_map(|key| Some(part_of(key)?.0)).collect();
        let mut recorded = Vec::new();
        for part in parts {
            // It doesn't matter here what code calls it.
            let named = |rows: &[Row]| Told { rows: rows.to_vec(), ..Told::default() };
            if let Some(Device { known, values, rows, .. }) = devices.get(&part) {
                from = from.max(known.added_at);
                recorded.push(Recorded { told: named(rows), id: part, was: Was::Matter(values.clone()) });
            } else if let Some(Visitor { known, .. }) = guests.get(&part) {
                from = from.max(known.added_at);
                let row = &known.guest.row;
                let was = Was::Guest(Box::new(row.clone()));
                recorded.push(Recorded { told: named(std::slice::from_ref(row)), id: part, was });
            }
        }
        drop(guests);
        drop(devices);
        if recorded.is_empty() || from >= to {
            return Ok(());
        }
        let (mut rows, mut then): (BTreeMap<String, Row>, Vec<_>) = Default::default();
        for part in recorded {
            let (begin, changes) = part.past(&self.0.history, from, to)?;
            rows.extend(begin.rows.into_iter().map(|row| (row.key.clone(), row)));
            then.extend(changes.into_iter().filter_map(|(at, then)| match then {
                Then::Said(told) => Some((at, told.rows)),
                _ => None,
            }));
        }
        then.sort_by_key(|(at, _)| *at);
        let history = &self.0.history;
        let mut last: BTreeMap<&str, (Series, Reading)> = BTreeMap::new();
        for (at, changed) in std::iter::once((from.as_millisecond(), Vec::new())).chain(then) {
            rows.extend(changed.into_iter().map(|row| (row.key.clone(), row)));
            let now = see(&lamp, &made_of(&lamp, |key| rows.get(key)));
            let Ok(at) = Timestamp::from_millisecond(at) else { continue };
            if !now.reachable {
                for (series, _) in std::mem::take(&mut last).into_values() {
                    history.record(&series, at, Reading::Silence);
                }
                continue;
            }
            for one in says(&now) {
                let now = reading(&one.value, one.unit.as_deref());
                if last.get(one.key).is_none_or(|(_, before)| *before != now) {
                    let series = series(id, one.key, one.unit);
                    history.record(&series, at, now.clone());
                    last.insert(one.key, (series, now));
                }
            }
        }
        Ok(())
    }

    /// The values of the files. A switch or a mode, such as a vacation, begins the way it was, and changes when somebody
    /// has set it. Numbers and times are those of today, because people want to know what these do.
    fn kept(&self, from: Timestamp, to: Timestamp) -> Result<(Kept, Vec<(i64, Then)>), HistoryError> {
        let (rules, history) = (&self.0.rules, &self.0.history);
        let (mut saved, mut then) = (rules.saved(), Vec::new());
        for (file, id, rows, values) in rules.virtuals() {
            let Some(first) = rows.first() else { continue };
            let series = |name: &str, kind| Series { device: id.to_string(), name: name.into(), unit: None, kind };
            let key = first.key.strip_prefix(&format!("{file}/")).unwrap_or(&first.key);
            for value in values.iter().filter(|value| value.value.is_boolean() || value.value.is_string()) {
                let name = if value.key == key { key.to_owned() } else { format!("{key}.{}", value.key) };
                // What is worked out isn't kept.
                let Some(place) = saved.get_mut(&file).and_then(|all| all.get_mut(&name)) else { continue };
                let series = series(&value.key, Kind::Holds);
                let was = |moment: Moment| match moment.reading {
                    Reading::YesOrNo(is) => Some(Json::from(is)),
                    Reading::Text(is) => Some(Json::from(is.as_ref())),
                    _ => None,
                };
                let first = match history.at(&series, from)?.and_then(was) {
                    None => history.moments(&series, from, to, MOST_VALUES)?.into_iter().find_map(was),
                    first => first,
                };
                *place = first.unwrap_or_else(|| place.clone());
            }
            for moment in history.moments(&series("0/command", Kind::Happens), from, to, MOST_VALUES)? {
                let command = wanted(&moment.reading, |by| [APP, PLAN].contains(&by)).filter(|command| {
                    COMMANDS
                        .iter()
                        .any(|(name, takes)| *name == command.name && matches!(takes, Takes::Nothing | Takes::Mode))
                });
                let Some(command) = command else { continue };
                if let Some(row) = rows.iter().find(|row| row.can.contains(&command.name)) {
                    then.push((moment.at.as_millisecond(), Then::Set { row: row.key.clone(), command }));
                }
            }
        }
        Ok((saved, then))
    }
}

impl Recorded {
    fn of(device: &Device) -> Option<Self> {
        Some(Self { told: told(device)?, id: device.known.id, was: Was::Matter(device.values.clone()) })
    }

    fn of_guest(visitor: &Visitor) -> Option<Self> {
        let guest = &visitor.known.guest;
        Some(Self { told: visitor.told()?, id: guest.id, was: Was::Guest(Box::new(guest.row.clone())) })
    }

    /// How it is with these values. Its names are those of today.
    fn see(&self, was: &Was, is_connected: bool) -> Told {
        let rows = match was {
            Was::Matter(values) => matter::rows(self.id, &self.told.name, values, is_connected),
            Was::Guest(row) => vec![Row { reachable: is_connected, ..(**row).clone() }],
        };
        let mut told = Told { rows, ..self.told.clone() };
        for row in &mut told.rows {
            if let Some(known) = self.told.rows.iter().find(|known| known.key == row.key) {
                row.name.clone_from(&known.name);
            }
        }
        told
    }

    /// From when on something is known about it in this time.
    fn begins(&self, history: &History, from: Timestamp, until: Timestamp) -> Result<Option<Timestamp>, HistoryError> {
        let mut first: Option<Timestamp> = None;
        for series in history.series(&self.id.to_string()) {
            if history.at(&series, from)?.is_some() {
                return Ok(Some(from));
            }
            let moment = history.moments(&series, from, until, MOST_VALUES)?.first().map(|moment| moment.at);
            first = first.into_iter().chain(moment).min();
        }
        Ok(first)
    }

    /// How it was at the beginning, and what came then.
    fn past(
        mut self,
        history: &History,
        from: Timestamp,
        to: Timestamp,
    ) -> Result<(Told, Vec<(i64, Then)>), HistoryError> {
        let device = self.id.to_string();
        let known: BTreeMap<String, Series> =
            history.series(&device).into_iter().map(|series| (series.name.clone(), series)).collect();
        let mut changes: Vec<(i64, Change)> = Vec::new();
        if let Was::Guest(row) = &mut self.was {
            for series in known.values().filter(|series| series.kind == Kind::Holds && series.name != CONNECTED) {
                let is_told = |moment: &Moment| moment.reading != Reading::Silence;
                let mut moments =
                    history.moments(series, from, to, MOST_VALUES)?.into_iter().filter(is_told).peekable();
                let before = history.at(series, from)?.filter(is_told);
                // What nobody had written down yet was most likely what it was first.
                if let Some(first) = before.as_ref().or_else(|| moments.peek()) {
                    put(row, &series.name, Some(&written(&first.reading)));
                }
                changes.extend(moments.map(|moment| {
                    (moment.at.as_millisecond(), Change::Says(series.name.clone(), written(&moment.reading)))
                }));
            }
        }
        let values = if let Was::Matter(values) = &self.was { values.0.clone() } else { Default::default() };
        for (attribute, (value, since)) in values {
            if !matter::is_told(attribute, &value) {
                continue;
            }
            let said = Said { attribute, value: value.clone() };
            let Some((series, _)) = matter::readings(&device, &said).pop() else { continue };
            let read = |moment: Moment| Some((moment.at, matter::unread(attribute, &moment.reading, &value)?));
            let before = history.at(&series, from)?.and_then(read);
            let mut moments = history.moments(&series, from, to, MOST_VALUES)?.into_iter().filter_map(read).peekable();
            // What nobody had written down yet was most likely what it was first.
            let first = before.or_else(|| moments.peek().cloned());
            if let (Some((_, first)), Was::Matter(values)) = (first, &mut self.was) {
                values.0.insert(attribute, (first, since));
            }
            changes.extend(moments.map(|(at, value)| (at.as_millisecond(), Change::Value(attribute, value))));
        }
        let mut is_connected = true;
        if let Some(series) = known.get(CONNECTED) {
            let is_there = |moment: Moment| if let Reading::YesOrNo(is) = moment.reading { Some(is) } else { None };
            is_connected = history.at(series, from)?.and_then(is_there).unwrap_or(true);
            let moments = history.moments(series, from, to, MOST_VALUES)?.into_iter();
            changes.extend(
                moments.filter_map(|moment| Some((moment.at.as_millisecond(), Change::Connected(is_there(moment)?)))),
            );
        }
        for series in known.values().filter(|series| series.kind == Kind::Happens) {
            for moment in history.moments(series, from, to, MOST_VALUES)? {
                let at = moment.at.as_millisecond();
                changes.extend(self.happened(&series.name, &moment.reading).into_iter().map(|change| (at, change)));
            }
        }
        changes.sort_by_key(|(at, _)| *at);
        let begin = self.see(&self.was, is_connected);
        Ok((begin.clone(), self.then(changes, begin, is_connected)))
    }

    /// What it means for the rules that something happened at the device.
    fn happened(&self, name: &str, reading: &Reading) -> Vec<Change> {
        let value: Json = match reading {
            Reading::Parts(parts) => serde_json::from_str(parts).unwrap_or_default(),
            _ => Json::Null,
        };
        if let (Some(event), Was::Matter(values)) = (matter::happened_then(name, &value), &self.was) {
            let pressed = matter::press(values, &event).iter();
            return pressed.map(|what| Change::Happened { part: event.endpoint, event: what }).collect();
        }
        let Some(part) = name.strip_suffix("/command").and_then(|part| part.parse().ok()) else { return Vec::new() };
        let command = wanted(reading, |by| by != APP);
        command.map(|command| Change::Ordered { part, command }).into_iter().collect()
    }

    fn then(&self, changes: Vec<(i64, Change)>, mut last: Told, mut is_connected: bool) -> Vec<(i64, Then)> {
        let mut was = self.was.clone();
        let mut then = Vec::new();
        let mut changes = changes.into_iter().peekable();
        while let Some((at, change)) = changes.next() {
            match change {
                Change::Value(attribute, value) => {
                    if let Was::Matter(values) = &mut was {
                        values.take(Said { attribute, value }, Timestamp::UNIX_EPOCH);
                    }
                }
                Change::Says(name, value) => {
                    if let Was::Guest(row) = &mut was {
                        put(row, &name, Some(&value));
                    }
                }
                Change::Connected(is) => is_connected = is,
                Change::Happened { part, event } => {
                    let (device, row) = (self.told.id.clone(), format!("{}/{part}", self.id));
                    then.push((at, Then::Happened { device, row, event: event.into() }));
                    continue;
                }
                Change::Ordered { part, command } => {
                    let place = format!("{}/{part}", self.id);
                    let is_part = |row: &&Row| {
                        row.key == place || row.key.strip_prefix(&place).is_some_and(|rest| rest.starts_with('/'))
                    };
                    let rows = last.rows.iter().filter(is_part);
                    then.extend(rows.map(|row| (at, Then::Ordered { row: row.key.clone(), command: command.clone() })));
                    continue;
                }
            }
            // All that it said at once is one piece of news.
            if changes.peek().is_some_and(|(next, change)| {
                *next == at && matches!(change, Change::Value(..) | Change::Says(..) | Change::Connected(_))
            }) {
                continue;
            }
            let now = self.see(&was, is_connected);
            if now != last {
                last.clone_from(&now);
                then.push((at, Then::Said(now)));
            }
        }
        then
    }
}

/// A command in the history that has worked, if it came from one of these.
fn wanted(reading: &Reading, is_by: impl Fn(&str) -> bool) -> Option<Command> {
    let Reading::Parts(parts) = reading else { return None };
    let value: Json = serde_json::from_str(parts).ok()?;
    let has_worked = value.get("Problem").is_none();
    value["Command"]
        .as_str()
        .filter(|_| has_worked && value["Started by"].as_str().is_some_and(is_by))
        .and_then(from_words)
}

/// The way back from `Target 21`. Numbers stay what they are as text, because nobody needs them here.
fn from_words(words: &str) -> Option<Command> {
    let known = COMMANDS.iter().filter_map(|(name, _)| {
        let rest = words.strip_prefix(in_words(&Command::new(name)).as_str())?;
        let to = if rest.is_empty() { Json::Null } else { rest.strip_prefix(' ')?.into() };
        Some(Command { name: (*name).into(), to })
    });
    known.max_by_key(|command| command.name.len())
}

/// Puts both next to each other. Only what those files do is shown that somebody asks about, and what is different
/// because of them.
fn compare(
    (from, to): (i64, i64),
    before: Played,
    after: Played,
    is_about: impl Fn(&String) -> bool,
    is_seen: impl Fn(&String) -> bool,
) -> RulesPreview {
    let time = |at: i64| Timestamp::from_millisecond(at).unwrap_or_default();
    // If one of them took too long, the rest can't be compared.
    let stopped_at = before.until.into_iter().chain(after.until).min();
    let end = stopped_at.unwrap_or(to);
    let (mut before_rows, mut rows) = (before.rows, Vec::new());
    let mut all: Vec<_> =
        after.rows.into_iter().map(|(key, after)| (before_rows.remove(&key).unwrap_or_default(), key, after)).collect();
    all.extend(before_rows.into_iter().map(|(key, before)| (before, key, Default::default())));
    for (mut before, key, mut after) in all {
        for steps in [&mut before.steps, &mut after.steps] {
            steps.retain(|step| step.at.as_millisecond() <= end);
        }
        let files = || before.files.iter().chain(&after.files);
        let is_different = before.steps != after.steps;
        let known = if after.name.is_empty() { &before } else { &after };
        // A setting that nobody has touched is the same today.
        let is_news = is_different || known.kind != DeviceKind::Setting || known.steps.len() > 1;
        if is_news && files().any(&is_about) || is_different && files().any(&is_seen) {
            let (name, kind, unit) = (known.name.clone(), known.kind, known.unit.clone());
            rows.push(PreviewRow { key, name, kind, unit, before: before.steps, after: after.steps });
        }
    }
    let mut messages: Vec<(String, PreviewMessage)> = Vec::new();
    for (played, is_after) in [(before.messages, false), (after.messages, true)] {
        for one in played.into_iter().filter(|one| is_seen(&one.file) && one.at <= end) {
            let new =
                PreviewMessage { at: time(one.at), to: one.whom, words: one.words, before: !is_after, after: is_after };
            let is_same = |(_, known): &&mut (String, PreviewMessage)| {
                !known.after && (known.at, &known.to, &known.words) == (new.at, &new.to, &new.words)
            };
            match messages.iter_mut().find(is_same).filter(|_| is_after) {
                Some((_, known)) => known.after = true,
                None => messages.push((one.file, new)),
            }
        }
    }
    messages.retain(|(file, message)| is_about(file) || message.before != message.after);
    let mut messages: Vec<PreviewMessage> = messages.into_iter().map(|(_, message)| message).collect();
    messages.sort_by_key(|message| message.at);
    let problems = after.problems.into_iter().filter(|(file, _)| file.as_ref().is_some_and(&is_about));
    RulesPreview {
        from: time(from),
        to: time(to),
        stopped_at: stopped_at.map(time),
        rows,
        messages,
        problems: problems.map(|(_, words)| words).collect(),
    }
}
