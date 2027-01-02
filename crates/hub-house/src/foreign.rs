//! What Home Assistant did automatically, out of a backup. The hub can't run any of it. So the code stays the way it is,
//! with what the names in it stand for, and the assistant writes it anew.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use hub_house_line::OldDevice;
use hub_protocol::house::{Link, Meaning, OldAutomation, OldKind, OtherSystem};
use serde_json::{Value as Json, json};

use crate::{Entity, lamps::Registry};

/// They come with Home Assistant, or are no devices.
const NOT_ONE: &[&str] = &[
    "matter",
    "thread",
    "otbr",
    "mobile_app",
    "sun",
    "met",
    "backup",
    "hassio",
    "homeassistant",
    "google_translate",
    "radio_browser",
    "shopping_list",
    "local_todo",
    "local_calendar",
    "hacs",
    "analytics_insights",
    "cloud",
    "go2rtc",
    "homeassistant_hardware",
    "homeassistant_green",
    "homeassistant_yellow",
    "homeassistant_sky_connect",
    "homeassistant_connect_zbt2",
    "bluetooth",
    "workday",
    "season",
    "moon",
    "time_date",
    "version",
    "upnp",
    "dhcp",
];
/// They work something out, and are no devices either.
const HELPERS: &[&str] = &[
    "derivative",
    "filter",
    "generic_hygrostat",
    "generic_thermostat",
    "group",
    "history_stats",
    "integration",
    "min_max",
    "mold_indicator",
    "random",
    "statistics",
    "switch_as_x",
    "template",
    "threshold",
    "tod",
    "trend",
    "utility_meter",
];
const THERMOSTATS: &[&str] = &["generic_thermostat", "generic_hygrostat"];
/// Values that people set, each kind in a file of its own.
const VALUES: &[&str] = &[
    "counter",
    "input_boolean",
    "input_button",
    "input_datetime",
    "input_number",
    "input_select",
    "input_text",
    "schedule",
    "timer",
];
/// What nobody else has to know, in case somebody has written it down there.
const SECRETS: &[&str] = &["code", "pin", "password", "token", "api_key", "access_token", "webhook_id"];
/// Longer ones aren't written by people.
const LONGEST: usize = 40_000;

/// The files that matter here, as they are in the backup.
#[derive(Default)]
pub struct Files {
    pub automations: String,
    pub scripts: String,
    pub scenes: String,
    /// By the names that automations use for them.
    pub blueprints: BTreeMap<String, String>,
    pub devices: Json,
    pub entities: Json,
    /// What Home Assistant is connected with.
    pub entries: Json,
    /// How everything was when it stopped.
    pub states: Json,
    /// By their kind.
    pub values: BTreeMap<String, Json>,
}

impl Files {
    /// Takes a file if it is one of these. Says whether it was.
    pub fn take(&mut self, path: &str, read: impl FnOnce() -> Option<String>) -> bool {
        let Some(path) = path.strip_prefix("./").unwrap_or(path).strip_prefix("data/") else { return false };
        let as_json = |text: Option<String>| text.and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default();
        if let Some(name) = path.strip_prefix(".storage/") {
            match name {
                "core.config_entries" => self.entries = as_json(read()),
                "core.restore_state" => self.states = as_json(read()),
                name if VALUES.contains(&name) => {
                    self.values.insert(name.to_owned(), as_json(read()));
                }
                _ => return false,
            }
            return true;
        }
        let is_code = path.ends_with(".yaml") || path.ends_with(".yml");
        let place = match path.split_once('/') {
            _ if !is_code => return false,
            None if path == "automations.yaml" => &mut self.automations,
            None if path == "scripts.yaml" => &mut self.scripts,
            None if path == "scenes.yaml" => &mut self.scenes,
            // Some have a file for each.
            Some(("automations", _)) => &mut self.automations,
            Some(("scripts", _)) => &mut self.scripts,
            Some(("scenes", _)) => &mut self.scenes,
            Some(("blueprints", rest)) => {
                let name = rest.split_once('/').map_or(rest, |(_, name)| name).to_owned();
                self.blueprints.entry(name).or_default()
            }
            _ => return false,
        };
        if let Some(text) = read() {
            place.push_str(text.trim_end());
            place.push('\n');
        }
        true
    }

    /// Everything that did something, in the order in which it was there.
    pub fn automations(&self, part: impl Fn(u64, u16) -> Option<String>) -> Vec<OldAutomation> {
        let names = Names::new(self, part);
        let is_off = self.turned_off();
        let mut all = Vec::new();
        for (text, kind) in
            [(&self.automations, OldKind::Automation), (&self.scripts, OldKind::Script), (&self.scenes, OldKind::Scene)]
        {
            for item in items(text, kind != OldKind::Script) {
                let id = match kind {
                    OldKind::Script => item.split(':').next().map(str::to_owned),
                    _ => word(item, "id"),
                };
                let name = word(item, "alias").or_else(|| word(item, "name")).or_else(|| id.clone());
                let (Some(name), true) = (name, item.len() < LONGEST) else { continue };
                let key = id.unwrap_or_else(|| name.clone());
                let mut code = without_secrets(item);
                if let Some(blueprint) = word(item, "path").and_then(|path| Some((self.blueprints.get(&path)?, path))) {
                    code += &format!("\n# The blueprint {}:\n{}", blueprint.1, without_secrets(blueprint.0));
                }
                all.push(OldAutomation {
                    is_on: !is_off.contains(key.as_str()),
                    key: format!("{} {key}", said(kind)),
                    name,
                    kind,
                    means: names.means(&code),
                    code,
                });
            }
        }
        for entry in list(&self.entries, "entries") {
            if !THERMOSTATS.contains(&text(entry, "domain")) || !entry["disabled_by"].is_null() {
                continue;
            }
            let mut code = json!({ "platform": entry["domain"], "name": entry["title"], "options": entry["options"] });
            // The target that it had last.
            let entity = list(&self.entities, "entities").find(|one| one["config_entry_id"] == entry["entry_id"]);
            let states = self.states["data"].as_array().into_iter().flatten().map(|one| &one["state"]);
            let last = entity.and_then(|one| states.into_iter().find(|state| state["entity_id"] == one["entity_id"]));
            if let Some(target) = last.and_then(|last| last["attributes"]["temperature"].as_f64()) {
                code["target"] = target.into();
            }
            let code = serde_json::to_string_pretty(&code).unwrap_or_default();
            all.push(OldAutomation {
                key: format!("{} {}", said(OldKind::Thermostat), text(entry, "entry_id")),
                name: text(entry, "title").to_owned(),
                kind: OldKind::Thermostat,
                is_on: true,
                means: names.means(&code),
                code,
            });
        }
        all
    }

    /// The ids of the automations that somebody has turned off.
    fn turned_off(&self) -> BTreeSet<&str> {
        let states = self.states["data"].as_array().into_iter().flatten().map(|one| &one["state"]);
        let off = states.filter(|one| text(one, "entity_id").starts_with("automation.") && one["state"] == "off");
        off.filter_map(|one| one["attributes"]["id"].as_str()).collect()
    }

    /// What Home Assistant is connected with and nobody has turned off.
    fn in_use(&self) -> impl Iterator<Item = &Json> {
        list(&self.entries, "entries").filter(|entry| entry["disabled_by"].is_null() && entry["source"] != "ignore")
    }

    /// What it has kept for each connection with this service, which can be a password.
    pub fn saved_for(&self, service: &str) -> Vec<Json> {
        self.in_use().filter(|entry| text(entry, "domain") == service).map(|entry| entry["data"].clone()).collect()
    }

    /// The devices of a connection.
    fn devices_of<'a>(&'a self, entry: &'a Json) -> impl Iterator<Item = &'a Json> {
        list(&self.devices, "devices").filter(|device| {
            // In newer versions a device belongs to one connection. In older ones, it has a list.
            let before = device["config_entries"].as_array().into_iter().flatten();
            let mut belongs_to = before.chain([&device["config_entry_id"]]);
            device["entry_type"].is_null() && belongs_to.any(|one| *one == entry["entry_id"])
        })
    }

    /// What people called the devices of this service, and in which of the `rooms` they were.
    pub fn called(&self, service: &str, rooms: &Json) -> Vec<OldDevice> {
        let entries = self.in_use().filter(|entry| text(entry, "domain") == service);
        let room = |device: &Json| {
            let area = device["area_id"].as_str()?;
            let room = list(rooms, "areas").find(|room| room["id"] == area)?;
            Some(text(room, "name").to_owned())
        };
        let all = entries.flat_map(|entry| self.devices_of(entry)).map(|device| OldDevice {
            name: text(device, "name").to_owned(),
            called: device["name_by_user"].as_str().map(str::to_owned),
            room: room(device),
        });
        all.filter(|one| !one.name.is_empty()).collect()
    }

    /// Everything else that has devices, those with the most first.
    pub fn others(&self) -> Vec<OtherSystem> {
        let mut all = BTreeMap::<&str, usize>::new();
        for entry in self.in_use() {
            let domain = text(entry, "domain");
            if NOT_ONE.contains(&domain) || HELPERS.contains(&domain) {
                continue;
            }
            match self.devices_of(entry).count() {
                0 => tracing::info!("{domain} has no devices in the backup of Home Assistant"),
                devices => *all.entry(domain).or_default() += devices,
            }
        }
        let mut all: Vec<_> = all
            .into_iter()
            .map(|(key, devices)| OtherSystem { key: key.into(), name: name_of(key), devices, link: Link::Unknown })
            .collect();
        all.sort_by_key(|one| std::cmp::Reverse(one.devices));
        all
    }
}

fn said(kind: OldKind) -> &'static str {
    match kind {
        OldKind::Automation => "automation",
        OldKind::Script => "script",
        OldKind::Scene => "scene",
        OldKind::Thermostat => "thermostat",
        OldKind::Other => "other",
    }
}

pub(crate) fn text<'a>(of: &'a Json, name: &str) -> &'a str {
    of[name].as_str().unwrap_or_default()
}

pub(crate) fn list<'a>(file: &'a Json, name: &str) -> impl Iterator<Item = &'a Json> {
    file["data"][name].as_array().into_iter().flatten()
}

/// What people call the most common ones.
fn name_of(domain: &str) -> String {
    let known = [
        ("cast", "Google Cast"),
        ("deconz", "deCONZ (Zigbee)"),
        ("dirigera", "IKEA Dirigera"),
        ("esphome", "ESPHome"),
        ("homekit_controller", "HomeKit"),
        ("hue", "Philips Hue"),
        ("lg_thinq", "LG ThinQ"),
        ("melcloud", "MELCloud"),
        ("melcloud_home", "MELCloud Home"),
        ("melcloudhome", "MELCloud Home"),
        ("mqtt", "MQTT"),
        ("smartthings", "SmartThings"),
        ("tplink", "TP-Link"),
        ("tradfri", "IKEA Trådfri"),
        ("unifi", "UniFi"),
        ("zha", "Zigbee"),
        ("zwave_js", "Z-Wave"),
    ];
    let name = known.iter().find(|(key, _)| *key == domain).map(|(_, name)| (*name).to_owned());
    name.unwrap_or_else(|| {
        let words = domain.replace('_', " ");
        let mut letters = words.chars();
        letters.next().map(|first| first.to_uppercase().chain(letters).collect()).unwrap_or_default()
    })
}

/// The pieces of a file, one for each entry of the list or the table that it is.
fn items(text: &str, is_list: bool) -> Vec<&str> {
    let begins = |line: &str| match is_list {
        true => line.starts_with("- "),
        false => line.starts_with(|first: char| first.is_alphanumeric() || first == '_'),
    };
    let mut starts = Vec::new();
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        if begins(line) {
            starts.push(at);
        }
        at += line.len();
    }
    let ends = starts.iter().skip(1).copied().chain([text.len()]);
    starts.iter().zip(ends).map(|(start, end)| text[*start..end].trim_end()).collect()
}

/// What stands behind the first such name, if that is one line.
fn word(item: &str, name: &str) -> Option<String> {
    item.lines().find_map(|line| {
        let line = line.trim_start().trim_start_matches("- ");
        let value = line.strip_prefix(name)?.strip_prefix(':')?.trim();
        let is_quoted = |quote: char| value.len() > 1 && value.starts_with(quote) && value.ends_with(quote);
        let plain = match value {
            "" | "|" | ">" | "|-" | ">-" => return None,
            _ if is_quoted('\'') => value[1..value.len() - 1].replace("''", "'"),
            // The same escapes as in JSON, for all that people type.
            _ if is_quoted('"') => serde_json::from_str(value).unwrap_or_else(|_| value.to_owned()),
            _ => value.to_owned(),
        };
        Some(plain).filter(|plain| !plain.trim().is_empty())
    })
}

fn without_secrets(code: &str) -> String {
    let lines = code.lines().map(|line| {
        let begin = line.trim_start().trim_start_matches("- ");
        match begin.split_once(':') {
            // What is worked out there or stands in another file says nothing.
            Some((name, value)) if SECRETS.contains(&name) && !value.trim().is_empty() && !value.contains("{{") => {
                format!("{}{name}: (left out)", &line[..line.len() - begin.len()])
            }
            _ => line.to_owned(),
        }
    });
    lines.collect::<Vec<_>>().join("\n")
}

/// What all names in the code are, which Home Assistant has several of for one thing.
struct Names<'a> {
    all: HashMap<&'a str, Named<'a>>,
}

#[derive(Clone)]
struct Named<'a> {
    what: String,
    /// The part of a device that it is here.
    part: Option<String>,
    /// The parts that a helper is made of here, if there are several.
    parts: Vec<String>,
    /// How it works, for a helper.
    how: Option<&'a Json>,
}

impl<'a> Names<'a> {
    fn new(files: &'a Files, part_of: impl Fn(u64, u16) -> Option<String>) -> Self {
        let mut all = HashMap::new();
        let mut called = HashMap::new();
        let registry = Registry::new(files);
        for device in list(&files.devices, "devices") {
            let name = device["name_by_user"].as_str().or(device["name"].as_str()).unwrap_or_default();
            called.insert(text(device, "id"), name);
            let what = format!("the device “{name}”");
            all.insert(text(device, "id"), Named { what, part: None, parts: Vec::new(), how: None });
        }
        for entity in list(&files.entities, "entities") {
            let (id, from) = (text(entity, "entity_id"), text(entity, "platform"));
            let own = entity["name"].as_str().or(entity["original_name"].as_str()).filter(|name| !name.is_empty());
            let device = entity["device_id"].as_str().and_then(|device| called.get(device));
            let what = match (own, device) {
                (Some(own), Some(device)) => format!("“{own}” of the device “{device}”"),
                (Some(name), None) => format!("“{name}”"),
                (None, Some(device)) => format!("the device “{device}”"),
                (None, None) => id.to_owned(),
            };
            let how = match from {
                kind if HELPERS.contains(&kind) => list(&files.entries, "entries")
                    .find(|entry| entry["entry_id"] == entity["config_entry_id"])
                    .map(|entry| &entry["options"]),
                kind if VALUES.contains(&kind) => files
                    .values
                    .get(kind)
                    .and_then(|file| list(file, "items").find(|item| item["id"] == entity["unique_id"])),
                _ => None,
            };
            let matter = Some(text(entity, "unique_id")).filter(|_| from == "matter");
            let part = matter.and_then(|unique| Entity::read(id, unique));
            let part = part.and_then(|one| part_of(one.node, one.attribute.endpoint));
            let mut parts = registry.parts(entity, &part_of);
            let only = if parts.len() == 1 { parts.pop() } else { None };
            let named = Named { what: format!("{what}, from {}", name_of(from)), part: part.or(only), parts, how };
            // An automation that was made in the app names the entity by its id.
            all.insert(text(entity, "id"), named.clone());
            all.insert(id, named);
        }
        all.remove("");
        Self { all }
    }

    fn means(&self, code: &str) -> Vec<Meaning> {
        let mut found = Vec::new();
        let mut known = BTreeSet::new();
        // What a helper is made of has names in it as well.
        let mut texts = vec![code.to_owned()];
        while let Some(text) = texts.pop() {
            for name in text.split(|letter: char| !letter.is_ascii_alphanumeric() && letter != '_' && letter != '.') {
                let name = name.trim_matches('.');
                let Some(named) = self.all.get(name).filter(|_| !known.contains(name)) else { continue };
                known.insert(name.to_owned());
                let how = named.how.map(Json::to_string);
                let what = match &how {
                    Some(how) => format!("{}: {how}", named.what),
                    None => named.what.clone(),
                };
                let (part, parts) = (named.part.clone(), named.parts.clone());
                found.push(Meaning { name: name.to_owned(), what, part, parts });
                texts.extend(how);
            }
        }
        found.sort_by(|one, other| one.name.cmp(&other.name));
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files() -> Files {
        let mut files = Files::default();
        let mut take = |path: &str, text: String| assert!(files.take(path, || Some(text)), "{path}");
        take(
            "data/automations.yaml",
            "- id: '1700000000001'\n  alias: 'Motion: hall'\n  description: ''\n  use_blueprint:\n    path: \
             homeassistant/motion_light.yaml\n    input:\n      motion_entity: binary_sensor.hall\n      light_target:\n        \
             entity_id: light.hall\n- id: '1700000000002'\n  alias: \"Door \\\"back\\\"\"\n  triggers:\n  - device_id: \
             d1d1\n    entity_id: e3e3\n    trigger: device\n  conditions:\n  - condition: state\n    entity_id: \
             input_boolean.guests\n    state: 'on'\n  actions:\n  - action: lock.unlock\n    data:\n      code: 4711\n\n"
                .into(),
        );
        take("data/scripts.yaml", "good_night:\n  alias: Good night\n  sequence:\n  - action: light.turn_off\n".into());
        take(
            "./data/blueprints/automation/homeassistant/motion_light.yaml",
            "blueprint:\n  name: Motion light\n".into(),
        );
        let entries = json!({ "data": { "entries": [
            { "entry_id": "t", "domain": "generic_thermostat", "title": "Bedroom", "disabled_by": null, "source": "user",
              "options": { "heater": "switch.heater", "target_sensor": "sensor.bedroom" } },
            { "entry_id": "z", "domain": "zha", "title": "ZBT-1", "disabled_by": null, "source": "usb" },
            { "entry_id": "m", "domain": "melcloud", "title": "bob@example.com", "disabled_by": null, "source": "user",
              "data": { "username": "bob@example.com", "token": "abc" } },
            { "entry_id": "n", "domain": "melcloud", "disabled_by": "user", "source": "user", "data": { "token": "old" } },
            { "entry_id": "s", "domain": "sun", "title": "Sun", "disabled_by": null, "source": "import" },
        ] } });
        take("data/.storage/core.config_entries", entries.to_string());
        let states = json!({ "data": [
            { "state": { "entity_id": "automation.door_back", "state": "off", "attributes": { "id": "1700000000002" } } },
            { "state": { "entity_id": "climate.bedroom", "state": "heat", "attributes": { "temperature": 18.5 } } },
        ] });
        take("data/.storage/core.restore_state", states.to_string());
        let values = json!({ "data": { "items": [{ "id": "guests", "name": "Guests" }] } });
        take("data/.storage/input_boolean", values.to_string());
        let device = |id: &str, name: &str, entry: &str| json!({ "id": id, "name": name, "name_by_user": null, "config_entries": [entry], "entry_type": null });
        files.devices = json!({ "data": { "devices": [
            device("d1d1", "Hall", "x"), device("d2", "Lamp", "z"), device("d3", "Switch", "z"), device("d4", "Pump", "m"),
        ] } });
        let entity = |id: &str, uuid: &str, name: &str, device: Json, from: &str| {
            let unique = match id {
                "switch.heater" => "AA-000000000000000F-MatterNodeDevice-1-Plug-6-0",
                "sensor.bedroom" => "AA-0000000000000010-MatterNodeDevice-2-TemperatureSensor-1026-0",
                _ => "guests",
            };
            json!({ "entity_id": id, "id": uuid, "name": null, "original_name": name, "device_id": device, "platform": from,
                "unique_id": unique, "config_entry_id": if from == "generic_thermostat" { "t" } else { "x" } })
        };
        files.entities = json!({ "data": { "entities": [
            entity("binary_sensor.hall", "e1", "Occupancy", json!("d1d1"), "matter"),
            entity("light.hall", "e2", "", json!("d2"), "zha"),
            entity("binary_sensor.back_door", "e3e3", "Door", json!("d1d1"), "matter"),
            entity("input_boolean.guests", "e4", "Guests", Json::Null, "input_boolean"),
            entity("switch.heater", "e5", "", json!("d3"), "matter"),
            entity("sensor.bedroom", "e6", "Temperature", Json::Null, "matter"),
            entity("climate.bedroom", "e7", "Bedroom", Json::Null, "generic_thermostat"),
        ] } });
        files
    }

    #[test]
    fn everything_that_did_something_is_found() {
        let all = files().automations(|node, endpoint| (node == 15).then(|| format!("here/{endpoint}")));
        let names: Vec<_> = all.iter().map(|one| (one.name.as_str(), one.kind, one.is_on)).collect();
        assert_eq!(
            names,
            [
                ("Motion: hall", OldKind::Automation, true),
                ("Door \"back\"", OldKind::Automation, false),
                ("Good night", OldKind::Script, true),
                ("Bedroom", OldKind::Thermostat, true),
            ]
        );
        assert_eq!(all[2].key, "script good_night");
        assert!(
            all[0].code.ends_with("# The blueprint homeassistant/motion_light.yaml:\nblueprint:\n  name: Motion light")
        );
        assert!(all[1].code.contains("code: (left out)") && !all[1].code.contains("4711"));
        let means = |at: usize| {
            let means = all[at].means.iter();
            means.map(|one| format!("{} is {}", one.name, one.what)).collect::<Vec<_>>()
        };
        assert_eq!(
            means(0),
            [
                "binary_sensor.hall is “Occupancy” of the device “Hall”, from Matter",
                "light.hall is the device “Lamp”, from Zigbee"
            ]
        );
        assert_eq!(
            means(1),
            [
                "d1d1 is the device “Hall”",
                "e3e3 is “Door” of the device “Hall”, from Matter",
                r#"input_boolean.guests is “Guests”, from Input boolean: {"id":"guests","name":"Guests"}"#
            ]
        );
        assert_eq!(
            means(3),
            ["sensor.bedroom is “Temperature”, from Matter", "switch.heater is the device “Switch”, from Matter"]
        );
        // One of the two is here.
        assert_eq!(all[3].means.iter().map(|one| one.part.as_deref()).collect::<Vec<_>>(), [None, Some("here/1")]);
        assert_eq!(serde_json::from_str::<Json>(&all[3].code).unwrap()["target"], 18.5);
    }

    #[test]
    fn what_else_was_connected_is_counted() {
        let others = |files: &Files| -> Vec<_> {
            files.others().into_iter().map(|one| (one.name, one.devices)).collect::<Vec<_>>()
        };
        let all = [("Zigbee".to_owned(), 2), ("MELCloud".to_owned(), 1)];
        assert_eq!(others(&files()), all);
        // Newer versions write it in another way.
        let mut newer = files();
        for device in newer.devices["data"]["devices"].as_array_mut().unwrap() {
            let entry = device.as_object_mut().unwrap().remove("config_entries").unwrap()[0].take();
            device["config_entry_id"] = entry;
        }
        assert_eq!(others(&newer), all);
        assert_eq!(files().saved_for("melcloud"), [json!({ "username": "bob@example.com", "token": "abc" })]);
        newer.devices["data"]["devices"][3]["area_id"] = "attic".into();
        newer.devices["data"]["devices"][3]["name_by_user"] = "Heat pump".into();
        let rooms = json!({ "data": { "areas": [{ "id": "attic", "name": "Attic" }] } });
        let pump = |called: Option<&str>, room: Option<&str>| {
            vec![OldDevice { name: "Pump".into(), called: called.map(Into::into), room: room.map(Into::into) }]
        };
        assert_eq!(newer.called("melcloud", &rooms), pump(Some("Heat pump"), Some("Attic")));
        assert_eq!(files().called("melcloud", &rooms), pump(None, None));
    }

    #[test]
    fn other_files_are_left_alone() {
        let mut files = Files::default();
        for path in
            ["data/secrets.yaml", "data/configuration.yaml", "data/.storage/auth", "automations.yaml", "data/x.db"]
        {
            assert!(!files.take(path, || panic!("{path} was read")), "{path}");
        }
    }
}
