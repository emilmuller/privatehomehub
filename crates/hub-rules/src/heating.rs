//! The temperature of a room, as people set it up in the app. It becomes an automation like any other, with the code that
//! the assistant would write as well. So it has versions, everybody can read what it does, and the assistant can take it
//! further. From then on the app only shows it, because [`Written::read`] doesn't understand more than [`Written::write`].

use std::collections::{BTreeMap, BTreeSet, HashMap};

use hub_house_line::{Ask, InCode};
use hub_protocol::{
    Audience,
    house::{Device, MOST_SAVED, RoomHeating, SaveAutomation, SetRoomHeating},
};
use uuid::Uuid;

use crate::{Automations, Kept, Result, RulesError, Saved, Who};

/// Nothing else makes sense in a room, in °C.
pub(crate) const TARGETS: std::ops::RangeInclusive<f64> = 5. ..=30.;

const MADE: &str = "new RoomThermostat(";
/// What the code calls things itself. A device with such a name gets another one there.
const OWN_NAMES: [&str; 4] = ["celsius", "degrees", "RoomThermostat", "roomTemperature"];

/// The names in code.
#[derive(Debug, Clone, Default, PartialEq)]
struct Written {
    room: String,
    sensors: Vec<String>,
    heaters: Vec<String>,
    coolers: Vec<String>,
    target: Option<f64>,
    save_when_expensive: Option<f64>,
}

impl Written {
    fn write(&self) -> String {
        let root = |name: &str| name.split('.').next().unwrap_or_default().to_owned();
        // Every name can only mean one thing in the file.
        let local = |name: &str| match OWN_NAMES.contains(&name) || name == self.room {
            true => format!("{name}Device"),
            false => name.to_owned(),
        };
        let devices: BTreeSet<String> =
            self.sensors.iter().chain(&self.heaters).chain(&self.coolers).map(|name| root(name)).collect();
        let import = |name: &String| match local(name) {
            other if other != *name => format!("{name} as {other}"),
            _ => name.clone(),
        };
        let devices = devices.iter().map(import).collect::<Vec<_>>().join(", ");
        let all = |names: &[String]| {
            let names = names.iter().map(|name| name.replacen(&root(name), &local(&root(name)), 1));
            names.collect::<Vec<_>>().join(", ")
        };
        let units = [("celsius", self.target), ("degrees", self.save_when_expensive)];
        let units = units.into_iter().filter(|(_, value)| value.is_some()).map(|(unit, _)| format!("{unit}, "));
        let mut code = format!("import {{ {}RoomThermostat }} from \"home\";\n", units.collect::<String>());
        let room = &self.room;
        code += &format!("import {{ {devices} }} from \"devices\";\nimport {{ {room} }} from \"rooms\";\n\n");
        code += &format!("export const roomTemperature = {MADE}{room}, {{\n");
        let lists = [("sensors", &self.sensors), ("heatWith", &self.heaters), ("coolWith", &self.coolers)];
        for (name, devices) in lists.into_iter().filter(|(_, devices)| !devices.is_empty()) {
            code += &format!("  {name}: [{}],\n", all(devices));
        }
        if let Some(target) = self.target {
            code += &format!("  target: celsius({target}),\n");
        }
        if let Some(degrees) = self.save_when_expensive {
            code += &format!("  saveWhenExpensive: degrees({degrees}),\n");
        }
        code + "});\n"
    }

    /// Only what was written like above.
    fn read(code: &str) -> Option<Self> {
        let between = |before: &str, after: &str| Some(code.split_once(before)?.1.split_once(after)?.0);
        let imported = code.split_once(" } from \"devices\"")?.0.rsplit_once("import { ")?.1;
        let aliases: HashMap<&str, &str> = imported
            .split(", ")
            .filter_map(|name| name.split_once(" as "))
            .map(|(name, local)| (local, name))
            .collect();
        let list = |before: &str| {
            let names = between(before, "]").unwrap_or_default().split(", ").filter(|name| !name.is_empty());
            let global = |name: &str| {
                let (root, part) = name.split_once('.').map_or((name, None), |(root, part)| (root, Some(part)));
                let root = aliases.get(root).copied().unwrap_or(root);
                part.map_or_else(|| root.to_owned(), |part| format!("{root}.{part}"))
            };
            names.map(global).collect()
        };
        let read = Self {
            room: room_in(code)?.to_owned(),
            sensors: list("  sensors: ["),
            heaters: list("  heatWith: ["),
            coolers: list("  coolWith: ["),
            target: between("  target: celsius(", ")").and_then(|target| target.parse().ok()),
            save_when_expensive: between("  saveWhenExpensive: degrees(", ")").and_then(|saved| saved.parse().ok()),
        };
        (read.write() == code).then_some(read)
    }
}

/// The name in code of the room that a file keeps warm, also when people or the assistant have changed the file.
fn room_in(code: &str) -> Option<&str> {
    let room = code.split_once(MADE)?.1.split([',', ')']).next()?.trim();
    (!room.is_empty() && !room.starts_with(['"', '\'', '`'])).then_some(room)
}

/// How everything is called in code at this moment.
struct Names {
    rooms: BTreeMap<Uuid, String>,
    /// For each part of a device, by its id in the hub.
    devices: HashMap<Uuid, String>,
}

impl Names {
    fn room(&self, name: &str) -> Option<Uuid> {
        self.rooms.iter().find(|(_, known)| *known == name).map(|(id, _)| *id)
    }

    /// Without those that aren't there any more.
    fn devices(&self, names: &[String]) -> Vec<Uuid> {
        let id = |name: &String| self.devices.iter().find(|(_, known)| *known == name).map(|(id, _)| *id);
        names.iter().filter_map(id).collect()
    }
}

impl Automations {
    async fn names_in_code(&self) -> Result<Names> {
        let InCode { parts, rooms, .. } = self.0.plugins.ask_smart_home(&Ask::InCode).await?;
        let known = self.0.plugins.devices_by_key().await?;
        let devices = parts.into_iter().filter_map(|(key, name)| Some((known.get(&key)?.0, name)));
        Ok(Names { rooms, devices: devices.collect() })
    }

    /// Each room that an automation keeps warm.
    pub async fn heating(&self, who: &Who) -> Result<Vec<RoomHeating>> {
        let all = self.all(who).await?;
        let is_one = |kept: &&Kept| kept.audience == Audience::Home && room_in(&kept.row.code).is_some();
        if !all.iter().any(|kept| is_one(&kept)) {
            return Ok(Vec::new());
        }
        let names = self.names_in_code().await?;
        let heating = |kept: &Kept| {
            let setup = Written::read(&kept.row.code).map(|written| SetRoomHeating {
                sensors: names.devices(&written.sensors),
                heaters: names.devices(&written.heaters),
                coolers: names.devices(&written.coolers),
                target: written.target,
                save_when_expensive: written.save_when_expensive,
            });
            Some(RoomHeating { room: names.room(room_in(&kept.row.code)?)?, automation: kept.row.automation, setup })
        };
        Ok(all.iter().filter(is_one).filter_map(heating).collect())
    }

    /// Has these devices keep a room warm from now on, in the order in which they are best at it.
    pub async fn heat(&self, who: &Who, room: Uuid, new: SetRoomHeating) -> Result<RoomHeating> {
        let refused = |words: String| Err(RulesError::Refused(words));
        let layout = self.0.plugins.layout().await?;
        let here = layout.room(room).ok_or(RulesError::NotFound)?;
        // It may have been added just now.
        self.say_rooms(false).await?;
        let (names, devices) = (self.names_in_code().await?, self.0.plugins.devices().await?);
        let SetRoomHeating { sensors, heaters, coolers, target, save_when_expensive } = &new;
        if heaters.is_empty() && coolers.is_empty() {
            return refused("Choose what heats the room".into());
        }
        let find = |id: &Uuid| devices.iter().find(|device| device.id == *id).ok_or(RulesError::NotFound);
        let find = |ids: &[Uuid]| ids.iter().map(find).collect::<Result<Vec<&Device>>>();
        let (measuring, heating, cooling) = (find(sensors)?, find(heaters)?, find(coolers)?);
        if let Some(other) = measuring.iter().find(|device| !device.measures_warmth()) {
            return refused(format!("“{}” doesn't measure the temperature", other.name));
        }
        if let Some(other) = heating.iter().find(|device| !device.can_heat()) {
            return refused(format!("“{}” can't heat a room", other.name));
        }
        if let Some(other) = cooling.iter().find(|device| !device.can_cool()) {
            return refused(format!("“{}” can't cool a room", other.name));
        }
        if measuring.is_empty() && !heating.iter().chain(&cooling).any(|device| device.measures_warmth()) {
            return refused("Choose what measures the temperature".into());
        }
        if target.is_some_and(|target| !TARGETS.contains(&target)) {
            return refused(format!("Choose a temperature between {}° and {}°", TARGETS.start(), TARGETS.end()));
        }
        if save_when_expensive.is_some_and(|degrees| !(degrees > 0. && degrees <= MOST_SAVED)) {
            return refused(format!("Choose at most {MOST_SAVED}° for when electricity is expensive"));
        }
        let called = |devices: &[&Device]| -> Result<Vec<String>> {
            let mut all: Vec<String> = Vec::new();
            for device in devices {
                let Some(name) = names.devices.get(&device.id) else {
                    return Err(RulesError::Refused(match device.details.made_by {
                        Some(_) => {
                            format!("“{}” is made by an automation. Choose the device that it uses", device.name)
                        }
                        None => format!("“{}” is still being set up. Try again in a moment", device.name),
                    }));
                };
                if !all.contains(name) {
                    all.push(name.clone());
                }
            }
            Ok(all)
        };
        let known = self.heating(who).await?;
        // A heater that two rooms turn on and off would follow neither of them.
        for device in heating.iter().chain(&cooling) {
            let uses = |setup: &SetRoomHeating| setup.at_work().any(|id| id == device.id);
            let mut others = known.iter().filter(|other| other.room != room);
            let other = others.find(|other| other.setup.as_ref().is_some_and(uses));
            if let Some(other) = other.and_then(|other| layout.room(other.room)) {
                let other = layout.full_name(other);
                return refused(format!("“{}” is already used in “{other}”. Remove it there first", device.name));
            }
        }
        let in_code = names.rooms.get(&room).cloned().ok_or(RulesError::NotFound)?;
        let written = Written {
            room: in_code,
            sensors: called(&measuring)?,
            heaters: called(&heating)?,
            coolers: called(&cooling)?,
            target: *target,
            save_when_expensive: *save_when_expensive,
        };
        let known = known.into_iter().find(|known| known.room == room);
        let save = SaveAutomation {
            id: known.as_ref().map(|known| known.automation),
            name: known.is_none().then(|| format!("Temperature in {}", layout.full_name(here))),
            about: known.is_none().then(|| "Keeps the temperature that is set for the room.".into()),
            code: Some(written.write()),
            audience: Some(Audience::Home),
            ..SaveAutomation::default()
        };
        // The devices were looked at here, so the types are right.
        let Saved { automation, checked, .. } = self.save_as(who, save, false).await?;
        match automation {
            Some(automation) => {
                self.heats_now(who, &new, automation.id).await?;
                Ok(RoomHeating { room, automation: automation.id, setup: Some(new) })
            }
            None => refused(checked.mistakes.into_iter().next().map(|mistake| mistake.words).unwrap_or_default()),
        }
    }
}

#[cfg(test)]
mod tests {
    use hub_typescript::compile;

    use super::*;

    fn all(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn what_was_written_is_read_again() {
        let simple = Written {
            room: "bedroom".into(),
            sensors: all(&["bedroomSensor"]),
            heaters: all(&["heatPump", "powerStrip.plug2"]),
            coolers: vec![],
            target: Some(20.5),
            save_when_expensive: None,
        };
        let code = simple.write();
        assert!(code.contains("new RoomThermostat(bedroom, {\n  sensors: [bedroomSensor],\n"), "{code}");
        // Some homes have devices that are called like other things in here.
        let same = Written {
            room: "heater".into(),
            sensors: all(&["celsius"]),
            heaters: all(&["heater.plug1", "heater.plug2"]),
            coolers: all(&["heater.plug2", "fan"]),
            target: None,
            save_when_expensive: Some(1.5),
        };
        let alone = Written { sensors: vec![], ..simple.clone() };
        let only_cools = Written { heaters: vec![], coolers: all(&["heatPump"]), ..simple.clone() };
        let saves = Written { save_when_expensive: Some(0.5), ..simple.clone() };
        for written in [simple, same, alone, only_cools, saves] {
            let code = written.write();
            let compiled = compile(&code, |_| false).unwrap_or_else(|mistakes| panic!("{mistakes:?} in\n{code}"));
            assert_eq!(compiled.rooms, [written.room.clone()]);
            assert_eq!(Written::read(&code), Some(written));
        }
    }

    #[test]
    fn code_that_does_more_is_left_alone() {
        let code = Written { room: "attic".into(), heaters: all(&["pump"]), ..Written::default() }.write();
        let more = format!("{code}\nkeep(roomTemperature.mode, () => \"off\");\n");
        assert_eq!((Written::read(&more), room_in(&more)), (None, Some("attic")));
        assert_eq!(room_in("new RoomThermostat(\"Attic\", { heatWith: [pump] })"), None);
        assert_eq!(room_in("keep(lamp.isOn, () => true);"), None);
    }
}
