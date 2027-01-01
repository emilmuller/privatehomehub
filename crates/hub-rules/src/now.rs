//! What the automations are doing, in the words of the hub: with the places in the code that somebody wrote, and with the
//! devices as the hub knows them.

use std::collections::HashMap;

use hub_house_line::{Ask, FileNow, InCode, Row, RuleLine, RulesNow};
use hub_protocol::house::{Device, DeviceDetails, Next, OWN, Reason, RuleDid, RuleKind, RuleNow};
use hub_typescript::Places;
use jiff::Timestamp;
use serde::Deserialize;
use serde_json::Value;
use uuid::Uuid;

use crate::{Automations, Running, trying::line_of};

/// How everything is at one moment.
#[derive(Default)]
pub(crate) struct Now {
    files: HashMap<String, FileNow>,
    lines: Vec<RuleLine>,
    /// By their keys in the smart home.
    devices: HashMap<String, (Uuid, String)>,
    /// The ids in the smart home, by the names in code.
    in_code: HashMap<String, Uuid>,
    /// For each file, where something in the code that runs was in the code that somebody wrote.
    places: HashMap<String, Places>,
}

/// As the library says it, see `RuleNow` in `packages/home`. Times are in milliseconds.
#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct SaidRule {
    kind: RuleKind,
    label: Option<String>,
    at: Option<String>,
    state: String,
    keeps: Option<SaidReason>,
    next: Option<SaidNext>,
    decided_by: Option<String>,
    times: u32,
    started_at: Option<f64>,
    ended_at: Option<f64>,
    problem: Option<String>,
    because: Vec<SaidReason>,
}

#[derive(Deserialize)]
struct SaidNext {
    at: f64,
    value: Value,
    unit: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct SaidReason {
    kind: String,
    label: Option<String>,
    row: Option<String>,
    state: Option<String>,
    value: Value,
    unit: Option<String>,
    problem: Option<String>,
    since: Option<f64>,
    changes_at: Option<f64>,
    because: Vec<SaidReason>,
}

fn time(milliseconds: Option<f64>) -> Option<Timestamp> {
    Timestamp::from_millisecond(milliseconds? as i64).ok()
}

/// Stays the same for as long as the file has this device.
fn id_of(key: &str) -> Uuid {
    let mut bytes = [0; 16];
    bytes.copy_from_slice(&blake3::hash(key.as_bytes()).as_bytes()[..16]);
    Uuid::new_v8(bytes)
}

/// What only a private file has. Nobody can look into it, because everybody could ask for that by its id.
fn device(row: &Row) -> Device {
    let row = row.clone();
    Device {
        id: id_of(&row.key),
        plugin: OWN,
        name: row.name,
        kind: row.kind,
        what: row.what,
        room: None,
        room_id: row.room_id,
        state: row.state,
        is_on: row.is_on,
        level: row.level,
        value: row.value,
        unit: row.unit,
        target: row.target,
        mode: row.mode,
        details: DeviceDetails { inside: None, ..row.details },
        can: row.can,
        careful: row.careful,
        reachable: row.reachable,
        minor: false,
        hidden: false,
        changed_at: Timestamp::now(),
        silent_since: None,
        parts: None,
        part_of: None,
    }
}

impl Now {
    pub async fn of(automations: &Automations) -> Self {
        let plugins = &automations.0.plugins;
        let mut devices = plugins.devices_by_key().await.unwrap_or_default();
        let places =
            |running: &Running| Some((running.row.file.clone(), running.compiled.as_ref().ok()?.places.clone()));
        let places = automations.0.running.read().iter().filter_map(places).collect();
        let (now, in_code) = futures::join!(
            plugins.ask_smart_home::<RulesNow>(&Ask::RulesNow),
            plugins.ask_smart_home::<InCode>(&Ask::InCode)
        );
        let Ok(RulesNow { files, lines }) = now else { return Self { devices, places, ..Self::default() } };
        let in_code = in_code.map(|in_code| in_code.names).unwrap_or_default();
        let own = files.iter().flat_map(|file| &file.own);
        devices.extend(own.map(|row| (row.key.clone(), (id_of(&row.key), row.name.clone()))));
        Self {
            files: files.into_iter().map(|file| (file.file.clone(), file)).collect(),
            lines,
            devices,
            in_code: in_code.into_iter().map(|(id, name)| (name, id)).collect(),
            places,
        }
    }

    fn in_words(&self, text: &str) -> String {
        Places::in_words(text, |file| self.places.get(file))
    }

    /// Whether the smart home runs a file, and why not. None if it doesn't know it (yet).
    pub fn problem(&self, file: &str) -> Option<Option<String>> {
        Some(self.files.get(file)?.problem.as_ref().map(|problem| self.in_words(problem)))
    }

    /// The devices with these names in code, by their ids in the hub.
    pub fn used(&self, names: &[String]) -> Vec<Uuid> {
        let with_id = |id: &Uuid| {
            let id = id.to_string();
            let mut rows: Vec<_> = self.devices.iter().filter(|(key, _)| key.starts_with(&id)).collect();
            rows.sort();
            rows.first().map(|(_, (id, _))| *id)
        };
        names.iter().filter_map(|name| with_id(self.in_code.get(name)?)).collect()
    }

    /// What a private file makes, and what each of them is called in the smart home.
    pub fn own(&self, file: &str) -> Vec<(&str, Device)> {
        let rows = self.files.get(file).map(|file| file.own.as_slice()).unwrap_or_default();
        rows.iter().map(|row| (row.key.as_str(), device(row))).collect()
    }

    pub fn made_by(&self, file: &str) -> Vec<Uuid> {
        let is_from = |key: &str| key.strip_prefix(file).is_some_and(|rest| rest.starts_with('/'));
        let mut all: Vec<_> = self.devices.iter().filter(|(key, _)| is_from(key)).collect();
        all.sort();
        all.into_iter().map(|(_, (id, _))| *id).collect()
    }

    /// The line in the code that somebody wrote, for a place such as `rules/evening:12:3`.
    fn line(&self, place: &str) -> Option<u32> {
        line_of(place, &self.places)
    }

    /// What the hub calls a part of a device.
    pub fn row(&self, key: &str) -> Option<Uuid> {
        self.devices.get(key).map(|(id, _)| *id)
    }

    fn device(&self, row: Option<&String>) -> (Option<Uuid>, Option<String>) {
        row.and_then(|row| self.devices.get(row)).cloned().unzip()
    }

    fn reason(&self, said: SaidReason) -> Reason {
        let (device, device_name) = self.device(said.row.as_ref());
        Reason {
            is_event: !matches!(&*said.kind, "" | "observable" | "computed"),
            label: said.label,
            device,
            device_name,
            state: said.state,
            value: said.value,
            unit: said.unit,
            problem: said.problem.map(|problem| self.in_words(&problem)),
            since: time(said.since),
            changes_at: time(said.changes_at),
            because: said.because.into_iter().map(|reason| self.reason(reason)).collect(),
        }
    }

    /// What the rules of a file are doing. `name` is what this person knows another file by.
    pub fn rules(&self, file: &str, name: impl Fn(&str) -> Option<String>) -> Vec<RuleNow> {
        let Some(now) = self.files.get(file) else { return Vec::new() };
        let read = |rule: &Value| {
            let said = SaidRule::deserialize(rule);
            said.inspect_err(
                |error| tracing::error!(%error, "The smart home says something about a rule that isn't clear"),
            )
            .ok()
        };
        let rules = now.rules.iter().filter_map(read).map(|said| RuleNow {
            kind: said.kind,
            label: said.label,
            line: said.at.and_then(|at| self.line(&at)),
            is_running: said.state == "running",
            keeps: said.keeps.map(|keeps| self.reason(keeps)),
            next: said.next.and_then(|SaidNext { at, value, unit }| Some(Next { at: time(Some(at))?, value, unit })),
            decided_by: said.decided_by.map(|file| name(&file).unwrap_or_default()),
            times: said.times,
            started_at: time(said.started_at),
            ended_at: time(said.ended_at),
            problem: said.problem.map(|problem| self.in_words(&problem)),
            because: said.because.into_iter().map(|reason| self.reason(reason)).collect(),
        });
        rules.collect()
    }

    /// What a file did last, the newest first.
    pub fn did(&self, file: &str) -> Vec<RuleDid> {
        let its = self.lines.iter().rev().filter(|line| line.file.as_deref() == Some(file));
        let did = its.map(|line| {
            let (device, device_name) = self.device(line.row.as_ref());
            RuleDid {
                at: line.at,
                line: line.place.as_deref().and_then(|place| self.line(place)),
                is_problem: line.is_problem,
                words: self.in_words(&line.words),
                device,
                device_name,
                command: line.command.clone(),
            }
        });
        did.collect()
    }

    pub fn ran_at(&self, file: &str) -> Option<Timestamp> {
        let ran = self.rules(file, |_| None).into_iter().filter_map(|rule| rule.started_at).max();
        let did = self.lines.iter().filter(|line| line.file.as_deref() == Some(file)).map(|line| line.at).max();
        ran.max(did)
    }
}
