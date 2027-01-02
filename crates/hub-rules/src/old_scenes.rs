//! Scenes from Home Assistant become scenes that people can change in the app.

use hub_protocol::house::{Command, Device, DeviceKind, InScene, Meaning, SetScene};
use hub_rewrite::Unknown;
use hub_words::listed_in_short;
use serde_json::{Map, Value};

use crate::old::{Parts, device, missing};

/// How that scene is here, with the same devices. Otherwise why the hub can't say it.
pub(crate) fn scene(
    name: &str,
    code: &str,
    means: &[Meaning],
    parts: &Parts,
    all: &[Device],
) -> Result<SetScene, Unknown> {
    let mut devices: Vec<InScene> = Vec::new();
    for (theirs, state) in hub_rewrite::scene(code).ok_or(Unknown::Code)? {
        let one = means.iter().find(|one| one.name == theirs);
        let here = one.and_then(|one| device(one, parts)).and_then(|part| all.iter().find(|it| it.id == part.id));
        let here = here.ok_or_else(|| Unknown::Device(one.map_or(theirs.as_str(), missing).to_owned()))?;
        let to = commands(here, &state).ok_or_else(|| Unknown::Action(here.name.clone()))?;
        // There, a lamp and the group that it's in can both be in one.
        if !devices.iter().any(|known| known.device == here.id) {
            devices.push(InScene { device: here.id, to });
        }
    }
    // As people see them here.
    devices.sort_by_key(|one| all.iter().position(|device| device.id == one.device));
    match devices.is_empty() {
        true => Err(Unknown::Code),
        false => Ok(SetScene { name: name.to_owned(), room: None, devices }),
    }
}

/// What it does, in words for people.
pub(crate) fn sets(scene: &SetScene, all: &[Device]) -> String {
    let name = |one: &InScene| Some(format!("“{}”", all.iter().find(|device| device.id == one.device)?.name));
    let names: Vec<String> = scene.devices.iter().filter_map(name).collect();
    format!("Sets {} when you start it.", listed_in_short(&names))
}

/// What brings the device into this state. None if it can't, or if a person has to confirm it.
fn commands(device: &Device, state: &Map<String, Value>) -> Option<Vec<Command>> {
    let number = |name: &str| state.get(name).and_then(Value::as_f64);
    let may = |command: Command| command.check(device).ok().filter(|command| !device.needs_care(command));
    let is = match state.get("state")? {
        // Some write `on` without quotation marks.
        Value::Bool(is_on) => if *is_on { "on" } else { "off" }.to_owned(),
        state => state.as_str()?.to_lowercase(),
    };
    let only = |name: &str| may(Command::new(name)).map(|command| vec![command]);
    let level = |level: Option<f64>| level.and_then(|level| may(Command::to("level", level)));
    match (device.kind, &*is) {
        (DeviceKind::Light | DeviceKind::Switch | DeviceKind::Fan, "off") => only("off"),
        (DeviceKind::Switch, "on") => only("on"),
        (DeviceKind::Light, "on") => {
            // What a lamp can't do, such as a color, doesn't keep it from being on.
            let brightness = number("brightness").map(|of_255| (of_255 / 2.55).round().clamp(1., 100.));
            let on = level(brightness).or_else(|| may(Command::new("on")))?;
            Some(color(device, state).and_then(may).into_iter().chain([on]).collect())
        }
        (DeviceKind::Fan, "on") => level(number("percentage")).map(|speed| vec![speed]).or_else(|| only("on")),
        (DeviceKind::Cover, "open" | "opening" | "closed" | "closing") => match number("current_position") {
            Some(part) if part > 0. && part < 100. => level(Some(part)).map(|part| vec![part]).or_else(|| only("open")),
            _ => only(if is.starts_with("open") { "open" } else { "close" }),
        },
        (DeviceKind::Climate, mode) => {
            let target = number("temperature").filter(|_| mode != "off").map(|target| Command::to("target", target));
            let all: Vec<_> = [Some(Command::to("mode", mode)), target].into_iter().flatten().filter_map(may).collect();
            (!all.is_empty()).then_some(all)
        }
        (DeviceKind::Lock, "locked") => only("lock"),
        (DeviceKind::Media, "playing") => {
            let volume = level(number("volume_level").map(|of_one| (of_one * 100.).round()));
            Some(volume.into_iter().chain(only("play")?).collect())
        }
        (DeviceKind::Media, "paused" | "idle" | "off" | "standby") => only("pause"),
        (DeviceKind::Vacuum, "cleaning") => only("start"),
        (DeviceKind::Vacuum, "docked" | "returning") => only("dock"),
        (DeviceKind::Setting, "on" | "off") => only(&is),
        _ => None,
    }
}

/// The color of a lamp, or how warm its white is.
fn color(device: &Device, state: &Map<String, Value>) -> Option<Command> {
    let white = state.get("color_temp_kelvin").and_then(Value::as_f64);
    // Older ones count in mireds.
    let white = white.or_else(|| Some(1e6 / state.get("color_temp")?.as_f64().filter(|mired| *mired > 0.)?));
    if let Some(kelvin) = white {
        let (least, most) = (device.details.warmest.unwrap_or(kelvin), device.details.coolest.unwrap_or(kelvin));
        return Some(Command::to("warmth", kelvin.min(most).max(least).round()));
    }
    let parts = state.get("rgb_color")?.as_array()?;
    let [red, green, blue] = parts.iter().map(|part| part.as_u64()).collect::<Option<Vec<_>>>()?.try_into().ok()?;
    Some(Command::to("color", format!("#{red:02x}{green:02x}{blue:02x}")))
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use uuid::Uuid;

    use super::*;
    use crate::old::Part;

    #[test]
    fn a_scene_sets_the_same_here() {
        let device = |name: &str, kind: &str, can: &[&str], details: Value| -> Device {
            serde_json::from_value(json!({
                "id": Uuid::now_v7(), "plugin": Uuid::nil(), "name": name, "kind": kind, "reachable": true, "can": can,
                "changed_at": "2027-01-02T08:00:00Z", "details": details, "careful": ["unlock"],
            }))
            .unwrap()
        };
        let lamp = ["on", "off", "level", "warmth", "color"];
        let heats = json!({ "modes": ["off", "heat"], "least": 10, "most": 30 });
        let all = [
            device("Ceiling", "light", &lamp, json!({ "warmest": 2200, "coolest": 4000 })),
            device("Shelf", "light", &["on", "off", "level"], json!({})),
            device("Plug", "switch", &["on", "off"], json!({})),
            device("Blind", "cover", &["open", "close", "level"], json!({})),
            device("Pump", "climate", &["on", "off", "mode", "target"], heats),
            device("Door", "lock", &["lock", "unlock"], json!({})),
        ];
        let names = ["light.ceiling", "light.shelf", "switch.plug", "cover.blind", "climate.pump", "lock.door"];
        let parts: Parts = names
            .iter()
            .zip(&all)
            .map(|(name, device)| {
                ((*name).to_owned(), Part { name: device.name.clone(), id: device.id, is_appliance: false })
            })
            .collect();
        let means: Vec<Meaning> = names
            .iter()
            .map(|name| Meaning { name: (*name).into(), part: Some((*name).into()), ..Meaning::default() })
            .collect();
        let of = |code: &str| scene("Movie", code, &means, &parts, &all);
        let code = "- id: '17'\n  name: Movie\n  entities:\n    light.ceiling:\n      color_mode: color_temp\n      \
                    color_temp_kelvin: 6500\n      brightness: 51\n      state: 'on'\n    light.shelf:\n      rgb_color:\n      \
                    - 255\n      - 0\n      - 16\n      state: 'on'\n    switch.plug: 'off'\n    cover.blind:\n      \
                    current_position: 30\n      state: open\n    climate.pump:\n      temperature: 19.5\n      state: \
                    heat\n    lock.door: locked\n";
        let set = of(code).unwrap();
        assert_eq!(sets(&set, &all), "Sets “Ceiling”, “Shelf” and 4 others when you start it.");
        let to = |name: &str| {
            let device = all.iter().find(|device| device.name == name).unwrap();
            set.devices.iter().find(|one| one.device == device.id).unwrap().to.clone()
        };
        assert_eq!(to("Ceiling"), [Command::to("warmth", 4000.), Command::to("level", 20.)]);
        assert_eq!(to("Shelf"), [Command::new("on")], "it has no colors");
        assert_eq!(to("Plug"), [Command::new("off")]);
        assert_eq!(to("Blind"), [Command::to("level", 30.)]);
        assert_eq!(to("Pump"), [Command::to("mode", "heat"), Command::to("target", 19.5)]);
        assert_eq!(to("Door"), [Command::new("lock")]);
        let red = of("- name: Red\n  entities:\n    light.ceiling:\n      rgb_color: [255, 0, 16]\n      state: on\n")
            .unwrap();
        assert_eq!(red.devices[0].to, [Command::to("color", "#ff0010"), Command::new("on")]);
        let open = of("- name: Open\n  entities:\n    lock.door: unlocked\n");
        assert_eq!(open, Err(Unknown::Action("Door".into())), "nobody confirms it");
        let other = of("- name: Other\n  entities:\n    light.garden: 'on'\n");
        assert_eq!(other, Err(Unknown::Device("light.garden".into())));
        assert_eq!(of("- name: Nothing\n"), Err(Unknown::Code));
    }
}
