//! What things are called in the code that the hub writes itself.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use hub_house_line::{Ask, InCode};
use hub_protocol::{Audience, house::Device};
use uuid::Uuid;

use crate::{Automations, Kept, Result};

/// The module with the devices that really exist.
pub(crate) const DEVICES: &str = "devices";
pub(crate) const ROOMS: &str = "rooms";

/// How everything is called in code at this moment.
pub(crate) struct Names {
    pub rooms: BTreeMap<Uuid, String>,
    /// For each part of a device, by its id in the hub.
    pub devices: HashMap<Uuid, String>,
    /// The devices and values that automations for everybody make and that others can import.
    pub made: HashMap<Uuid, Import>,
    /// All devices, as they are now.
    pub all: Vec<Device>,
}

impl Names {
    pub fn room(&self, name: &str) -> Option<Uuid> {
        self.rooms.iter().find(|(_, known)| *known == name).map(|(id, _)| *id)
    }

    /// The one with each of these names that `fits`. Without those that aren't there any more.
    pub fn devices(&self, names: &[String], fits: fn(&Device) -> bool) -> Vec<Uuid> {
        names.iter().filter_map(|name| self.device(&Import::new(DEVICES, name), fits)).collect()
    }

    /// Where a device is, wherever it comes from.
    pub fn import(&self, device: Uuid) -> Option<Import> {
        let real = || Some(Import::new(DEVICES, self.devices.get(&device)?));
        self.made.get(&device).cloned().or_else(real)
    }

    /// What code means with this. A sensor for the temperature and the humidity is one device in code and two in the hub, so
    /// it's the one that `fits`, if there is one.
    pub fn device(&self, import: &Import, fits: impl Fn(&Device) -> bool) -> Option<Uuid> {
        let is_it = |device: &&Device| match import.from == DEVICES {
            true => self.devices.get(&device.id) == Some(&import.name),
            false => self.made.get(&device.id) == Some(import),
        };
        let mut all = self.all.iter().filter(is_it);
        let first = all.clone().next();
        all.find(|device| fits(device)).or(first).map(|device| device.id)
    }
}

impl Automations {
    pub(crate) async fn names_in_code(&self, all: &[Kept]) -> Result<Names> {
        let InCode { parts, rooms, .. } = self.0.plugins.ask_smart_home(&Ask::InCode).await?;
        let known = self.0.plugins.devices_by_key().await?;
        let devices = parts.iter().filter_map(|(key, name)| Some((known.get(key)?.0, name.clone())));
        // A row of an automation has the name of the file in front of what it is called in there.
        let export = |key: &String| {
            let (file, name) = key.split_once('/')?;
            let is_it =
                |kept: &&Kept| kept.audience == Audience::Home && kept.row.file == file && !parts.contains_key(key);
            let code = &all.iter().find(is_it)?.row.code;
            code.contains(&format!("export const {name} ")).then(|| Import::new(&format!("./{file}"), name))
        };
        let made = known.iter().filter_map(|(key, (id, _))| Some((*id, export(key)?)));
        let all = self.0.plugins.devices().await?;
        Ok(Names { rooms, devices: devices.collect(), made: made.collect(), all })
    }
}

/// Something that a file gets from elsewhere, such as `powerStrip.plug1` of the module `devices`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct Import {
    pub from: String,
    pub name: String,
}

impl Import {
    pub fn new(from: &str, name: &str) -> Self {
        Self { from: from.into(), name: name.into() }
    }

    /// What stands in the line with the import, and the part of it that is meant.
    fn root(&self) -> (&str, Option<&str>) {
        self.name.split_once('.').map_or((&*self.name, None), |(root, part)| (root, Some(part)))
    }
}

/// The lines at the top of a file with what it gets from elsewhere. Every name means only one thing in a file, so a second
/// one with the same name gets another one there.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Imports(BTreeMap<(String, String), String>);

impl Imports {
    /// `taken` has the names that the file uses itself.
    pub fn new<'a>(all: impl Iterator<Item = &'a Import>, taken: &[&str]) -> Self {
        let mut taken: BTreeSet<String> = taken.iter().map(|name| (*name).to_owned()).collect();
        let roots: BTreeSet<(&str, &str)> = all.map(|one| (&*one.from, one.root().0)).collect();
        let names = roots.into_iter().map(|(from, name)| {
            // One from another file is known by that, such as the temperature of a room.
            let other = match from {
                DEVICES => format!("{name}Device"),
                ROOMS => format!("{name}Room"),
                file => in_code(file),
            };
            let numbered = (2..).map(|number| format!("{other}{number}"));
            let free = [name.to_owned(), other.clone()].into_iter().chain(numbered).find(|name| !taken.contains(name));
            let local = free.unwrap_or_default();
            taken.insert(local.clone());
            ((from.to_owned(), name.to_owned()), local)
        });
        Self(names.collect())
    }

    /// What one of them is called in the file.
    pub fn local(&self, import: &Import) -> String {
        let (root, part) = import.root();
        let local = self.0.get(&(import.from.clone(), root.to_owned())).map_or(root, |local| local);
        part.map_or_else(|| local.to_owned(), |part| format!("{local}.{part}"))
    }

    pub fn write(&self) -> String {
        let mut lines = BTreeMap::<&str, Vec<String>>::new();
        for ((from, name), local) in &self.0 {
            let one = if name == local { name.clone() } else { format!("{name} as {local}") };
            lines.entry(from).or_default().push(one);
        }
        // The devices come first, as people write it.
        let line = |(from, names): (&str, Vec<String>)| format!("import {{ {} }} from \"{from}\";\n", names.join(", "));
        let (modules, files): (Vec<_>, Vec<_>) = lines.into_iter().partition(|(from, _)| !from.starts_with('.'));
        modules.into_iter().chain(files).map(line).collect()
    }

    /// Those of a file that the hub has written.
    pub fn read(code: &str) -> Self {
        let lines = code
            .lines()
            .filter_map(|line| line.strip_prefix("import { ")?.strip_suffix("\";")?.split_once(" } from \""));
        let all = lines.flat_map(|(names, from)| {
            names.split(", ").map(move |one| {
                let (name, local) = one.split_once(" as ").unwrap_or((one, one));
                ((from.to_owned(), name.to_owned()), local.to_owned())
            })
        });
        Self(all.collect())
    }

    /// What is meant with a name in the file.
    pub fn global(&self, local: &str) -> Option<Import> {
        let (root, part) = local.split_once('.').map_or((local, None), |(root, part)| (root, Some(part)));
        let ((from, name), _) = self.0.iter().find(|(_, known)| *known == root)?;
        Some(Import::new(from, &part.map_or_else(|| name.clone(), |part| format!("{name}.{part}"))))
    }
}

/// `Movie night` is `movieNight`.
pub(crate) fn in_code(name: &str) -> String {
    let words = name.split(|letter: char| !letter.is_alphanumeric()).filter(|word| !word.is_empty());
    let mut all = String::new();
    for word in words {
        let mut letters = word.chars();
        let Some(first) = letters.next() else { continue };
        match all.is_empty() {
            true => all.extend(first.to_lowercase()),
            false => all.extend(first.to_uppercase()),
        }
        all.push_str(letters.as_str());
    }
    match all.chars().next() {
        Some(first) if first.is_alphabetic() => all,
        _ => format!("one{all}"),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn two_things_with_the_same_name_get_different_ones() {
        let all = [
            Import::new(DEVICES, "percent"),
            Import::new(DEVICES, "strip.plug1"),
            Import::new(DEVICES, "strip.plug2"),
            Import::new("./temperature-in-hall", "roomTemperature"),
            Import::new("./temperature-in-bedroom", "roomTemperature"),
            Import::new(ROOMS, "strip"),
        ];
        let imports = Imports::new(all.iter(), &["percent"]);
        assert_eq!(
            imports.write(),
            "import { percent as percentDevice, strip } from \"devices\";\n\
             import { strip as stripRoom } from \"rooms\";\n\
             import { roomTemperature } from \"./temperature-in-bedroom\";\n\
             import { roomTemperature as temperatureInHall } from \"./temperature-in-hall\";\n"
        );
        let read = Imports::read(&imports.write());
        assert_eq!(read, imports);
        for one in &all {
            assert_eq!(read.global(&imports.local(one)).as_ref(), Some(one));
        }
    }

    /// Code knows a device as a whole, and the hub each part of it that says something of its own.
    #[test]
    fn a_device_is_the_part_that_can_do_it() {
        let [humidity, temperature] = [(1, "humidity"), (2, "temperature")].map(|(id, what)| -> Device {
            let all = json!({
                "id": Uuid::from_u128(id), "plugin": Uuid::nil(), "name": what, "kind": "sensor", "what": what,
                "reachable": true, "changed_at": "2027-01-02T08:00:00Z",
            });
            serde_json::from_value(all).unwrap()
        });
        let called = [&humidity, &temperature].map(|one| (one.id, "outside".to_owned()));
        let names = Names {
            rooms: BTreeMap::new(),
            devices: called.into(),
            made: HashMap::new(),
            all: vec![humidity.clone(), temperature.clone()],
        };
        let outside = ["outside".to_owned(), "gone".to_owned()];
        assert_eq!(names.devices(&outside, Device::measures_warmth), [temperature.id]);
        assert_eq!(names.devices(&outside, Device::can_heat), [humidity.id], "one that can't do it is still meant");
    }

    #[test]
    fn names_of_people_become_names_in_code() {
        let names = ["Movie night", "God natt, Oscar!", "Øl på terrassen", "2 stearinlys", "“?”"].map(in_code);
        assert_eq!(names, ["movieNight", "godNattOscar", "ølPåTerrassen", "one2Stearinlys", "one"]);
    }
}
