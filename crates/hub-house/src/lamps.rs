//! Lamps and everything else that isn't smart itself, the way Home Assistant knows them: a helper that shows the switch of a
//! plug as a light, or a group that shows several bulbs as one. Here, each of them becomes an appliance.
//!
//! A group can also be all the lamps of a room. Nothing in a backup says which of the two it is, so people do, unless the
//! group hides what is in it or its bulbs only have numbers after the same name.

use std::{
    cmp::Reverse,
    collections::{BTreeSet, HashMap, HashSet},
};

use hub_protocol::house::{DeviceKind, Meaning, OldAppliance, guess_appliance};
use serde_json::Value as Json;

use crate::{
    Entity,
    foreign::{Files, list, text},
    matter::cluster,
};

/// Shows a switch as something else.
const SHOWN_AS: &str = "switch_as_x";
const GROUP: &str = "group";
/// A number or a letter at the end of a name.
const LONGEST_NUMBER: usize = 2;

/// Everything in Home Assistant that has a name there, and what its helpers are made of.
pub(crate) struct Registry<'a> {
    /// By both names that each has.
    entities: HashMap<&'a str, &'a Json>,
    entries: HashMap<&'a str, &'a Json>,
    devices: HashMap<&'a str, &'a Json>,
}

/// A part of a Matter device that stands behind something.
struct Part<'a> {
    entity: &'a Json,
    is: Entity,
}

impl<'a> Registry<'a> {
    pub fn new(files: &'a Files) -> Self {
        let by = |all: &'a Json, list_of: &'static str, name: &'static str| {
            list(all, list_of).map(move |one| (text(one, name), one))
        };
        let entities = by(&files.entities, "entities", "id").chain(by(&files.entities, "entities", "entity_id"));
        let mut all = Self {
            entities: entities.collect(),
            entries: by(&files.entries, "entries", "entry_id").collect(),
            devices: by(&files.devices, "devices", "id").collect(),
        };
        // An older version didn't write all of them.
        for all in [&mut all.entities, &mut all.entries, &mut all.devices] {
            all.remove("");
        }
        all
    }

    /// The helper that an entity belongs to, as long as nobody has turned it off.
    fn helper(&self, entity: &Json) -> Option<&'a Json> {
        let entry = *self.entries.get(text(entity, "config_entry_id"))?;
        let is_one = [SHOWN_AS, GROUP].contains(&text(entity, "platform")) && entity["platform"] == entry["domain"];
        (is_one && entry["disabled_by"].is_null()).then_some(entry)
    }

    /// The entities that a helper is made of, as far as they are known.
    fn made_of(&self, helper: &'a Json) -> Vec<Option<&'a Json>> {
        let options = &helper["options"];
        let names: Vec<&Json> = match text(helper, "domain") {
            // What is on when the switch is off is no simple thing.
            SHOWN_AS if options["invert"] == true => Vec::new(),
            SHOWN_AS => vec![&options["entity_id"]],
            _ => options["entities"].as_array().into_iter().flatten().collect(),
        };
        names.into_iter().map(|name| self.entities.get(name.as_str()?).copied()).collect()
    }

    /// The parts of Matter devices that an entity stands for, and whether that is all of it.
    fn behind(&self, entity: &'a Json) -> (Vec<Part<'a>>, bool) {
        let (mut parts, mut is_all) = (Vec::new(), true);
        let (mut seen, mut next) = (HashSet::new(), vec![Some(entity)]);
        while let Some(entity) = next.pop() {
            let Some(entity) = entity else {
                is_all = false;
                continue;
            };
            if !seen.insert(text(entity, "entity_id")) {
                continue;
            }
            if let Some(helper) = self.helper(entity) {
                next.extend(self.made_of(helper).into_iter().rev());
                continue;
            }
            let is = Entity::read(text(entity, "entity_id"), text(entity, "unique_id"));
            match is.filter(|_| entity["platform"] == "matter") {
                Some(is) => parts.push(Part { entity, is }),
                None => is_all = false,
            }
        }
        (parts, is_all)
    }

    /// The parts here that something stands for that isn't a device itself. `part_of` knows them by their number.
    pub fn parts(&self, entity: &'a Json, part_of: impl Fn(u64, u16) -> Option<String>) -> Vec<String> {
        if self.helper(entity).is_none() {
            return Vec::new();
        }
        let (parts, _) = self.behind(entity);
        parts.iter().filter_map(|part| part_of(part.is.node, part.is.attribute.endpoint)).collect()
    }

    /// What people see as the name of an entity.
    fn called(&self, entity: &'a Json) -> Option<String> {
        let some = |name: &'a Json| name.as_str().map(str::trim).filter(|name| !name.is_empty());
        let device = self.devices.get(text(entity, "device_id"));
        let device = device.and_then(|device| some(&device["name_by_user"]).or(some(&device["name"])));
        let own = some(&entity["original_name"]);
        let name = some(&entity["name"]).map(str::to_owned);
        name.or_else(|| match (device, own) {
            (Some(device), Some(own)) if entity["has_entity_name"] == true => Some(format!("{device} {own}")),
            (device, own) => own.or(device).map(str::to_owned),
        })
    }

    /// The id of the room that an entity is in.
    fn room(&self, entity: &'a Json) -> Option<&'a str> {
        let device = self.devices.get(text(entity, "device_id"));
        entity["area_id"].as_str().or_else(|| device?["area_id"].as_str())
    }

    /// What an entity is here if it is a lamp or something else that isn't smart itself. `rooms` has their names.
    fn appliance(
        &self,
        entity: &'a Json,
        rooms: &Json,
        part_of: impl Fn(u64, u16) -> Option<String>,
    ) -> Option<OldAppliance> {
        let helper = self.helper(entity)?;
        // A group hides what it is made of, and that isn't seen here either.
        if !entity["hidden_by"].is_null() || !entity["disabled_by"].is_null() {
            return None;
        }
        let (options, is_group) = (&helper["options"], helper["domain"] == GROUP);
        let kind = match text(options, if is_group { "group_type" } else { "target_domain" }) {
            "light" => DeviceKind::Light,
            "fan" => DeviceKind::Fan,
            "switch" => DeviceKind::Switch,
            _ => return None,
        };
        let (parts, is_all) = self.behind(entity);
        // Many more things of a device are switches there, such as the one for its light at night.
        let turns_on = |part: &Part| [cluster::ON_OFF, cluster::FAN].contains(&part.is.attribute.cluster);
        if parts.is_empty() || !parts.iter().all(turns_on) {
            return None;
        }
        let title = || Some(text(helper, "title").trim().to_owned()).filter(|title| !title.is_empty());
        let name = self.called(entity).or_else(title)?;
        let as_meaning = |part: &Part<'a>| Meaning {
            name: part.is.id.clone(),
            what: self.called(part.entity).unwrap_or_else(|| part.is.id.clone()),
            part: part_of(part.is.node, part.is.attribute.endpoint),
            parts: Vec::new(),
        };
        let rooms_of: BTreeSet<&str> = parts.iter().filter_map(|part| self.room(part.entity)).collect();
        let parts: Vec<Meaning> = parts.iter().map(as_meaning).collect();
        let is_sure = is_all && (!is_group || options["hide_members"] == true || are_numbered(&name, &parts));
        if !is_sure && rooms_of.len() > 1 {
            // Nobody has a lamp that hangs in two rooms.
            return None;
        }
        // A switch called “Desk” is no table lamp, and would turn off with all the lamps of its room.
        let what = guess_appliance(&name).filter(|(guessed, _)| *guessed == kind).and_then(|(_, what)| what);
        let room = entity["area_id"].as_str();
        let room = room.and_then(|id| rooms["data"]["areas"].as_array()?.iter().find(|room| room["id"] == id));
        Some(OldAppliance {
            key: format!("{} {}", text(helper, "domain"), text(helper, "entry_id")),
            name,
            kind,
            what: what.map(str::to_owned),
            room: room.and_then(|room| Some(room["name"].as_str()?.to_owned())),
            parts,
            is_sure,
        })
    }
}

/// Whether these are only counted, such as “Ceiling lamp 1” and “Ceiling lamp 2” of a ceiling lamp.
fn are_numbered(name: &str, parts: &[Meaning]) -> bool {
    let name = name.to_lowercase();
    let is_numbered = |part: &Meaning| {
        let part = part.what.to_lowercase();
        let Some(rest) = part.strip_prefix(&name) else { return false };
        let number = rest.trim_matches(|letter: char| !letter.is_alphanumeric());
        number != rest && (1..=LONGEST_NUMBER).contains(&number.chars().count())
    };
    parts.len() > 1 && parts.iter().all(is_numbered)
}

impl Files {
    /// Everything that isn't smart itself, those first that surely are one thing. No two of these share a part.
    pub fn appliances(&self, rooms: &Json, part_of: impl Fn(u64, u16) -> Option<String>) -> Vec<OldAppliance> {
        let registry = Registry::new(self);
        let all = list(&self.entities, "entities");
        let mut all: Vec<_> = all.filter_map(|entity| registry.appliance(entity, rooms, &part_of)).collect();
        // A lamp with several bulbs says more about them than what each of them is shown as.
        all.sort_by_key(|one| (!one.is_sure, Reverse(one.parts.len()), one.name.to_lowercase()));
        for index in 0..all.len() {
            let (before, rest) = all.split_at_mut(index);
            let one = &mut rest[0];
            one.is_sure &= !before.iter().any(|other| other.is_sure && other.shares_with(one));
        }
        all.sort_by_key(|one| (!one.is_sure, one.name.to_lowercase()));
        all
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// A home with plugs and bulbs, each with its number. `helpers` are `(domain, name, options)`.
    fn files(helpers: &[(&str, &str, Json)]) -> Files {
        let device =
            |node: u64, name: &str, room: &str| json!({ "id": format!("d{node}"), "name": name, "area_id": room });
        let matter = |node: u64, kind: &str, cluster: u32| {
            json!({ "entity_id": format!("{kind}.n{node}"), "id": format!("e{node}"), "platform": "matter",
                "device_id": format!("d{node}"), "has_entity_name": true,
                "unique_id": format!("AA-{node:016X}-MatterNodeDevice-1-X-{cluster}-0") })
        };
        let mut entities = vec![
            matter(1, "switch", 6),
            matter(2, "light", 6),
            matter(3, "light", 6),
            matter(4, "light", 6),
            matter(5, "switch", 64_000),
            json!({ "entity_id": "light.hue", "id": "e6", "platform": "hue", "unique_id": "AA-1-2-3-4-5-6" }),
        ];
        let mut entries = Vec::new();
        for (index, (domain, name, options)) in helpers.iter().enumerate() {
            let target = options["target_domain"].as_str().or(options["group_type"].as_str()).unwrap();
            entities.push(json!({ "entity_id": format!("{target}.h{index}"), "id": format!("h{index}"),
                "config_entry_id": format!("c{index}"), "platform": domain, "original_name": name,
                "hidden_by": options["hidden"], "area_id": options["area"], "device_id": options["device"] }));
            entries.push(json!({ "entry_id": format!("c{index}"), "domain": domain, "title": "", "options": options,
                "disabled_by": options["disabled"] }));
        }
        let mut files = Files::default();
        files.devices = json!({ "data": { "devices": [
            device(1, "Plug", "living"), device(2, "Ceiling lamp 1", "living"), device(3, "Ceiling lamp 2", "living"),
            device(4, "Bed", "bedroom"), device(5, "Plug at night", "living"),
        ] } });
        files.entities = json!({ "data": { "entities": entities } });
        files.entries = json!({ "data": { "entries": entries } });
        files
    }

    fn found(helpers: &[(&str, &str, Json)]) -> Vec<OldAppliance> {
        let rooms = json!({ "data": { "areas": [{ "id": "living", "name": "Living room" }] } });
        files(helpers).appliances(&rooms, |node, endpoint| (node != 3).then(|| format!("{node}/{endpoint}")))
    }

    #[test]
    fn a_switch_that_is_shown_as_a_light_is_a_lamp() {
        let light = json!({ "entity_id": "switch.n1", "target_domain": "light", "area": "living" });
        let all = found(&[
            (SHOWN_AS, "Gulvlampe", light),
            // What the registry has is enough, and the name comes from the device then.
            (SHOWN_AS, "", json!({ "entity_id": "e1", "target_domain": "fan", "device": "d1" })),
            (SHOWN_AS, "Lock", json!({ "entity_id": "switch.n1", "target_domain": "lock" })),
            (SHOWN_AS, "Night", json!({ "entity_id": "switch.n5", "target_domain": "light" })),
            (SHOWN_AS, "Turned off", json!({ "entity_id": "e1", "target_domain": "light", "disabled": "user" })),
            (SHOWN_AS, "The other way", json!({ "entity_id": "e1", "target_domain": "light", "invert": true })),
            (SHOWN_AS, "Gone", json!({ "entity_id": "switch.gone", "target_domain": "light" })),
        ]);
        let [lamp, fan] = &all[..] else { panic!("{all:?}") };
        let part = Meaning { name: "switch.n1".into(), what: "Plug".into(), part: Some("1/1".into()), parts: vec![] };
        let expected = OldAppliance {
            key: "switch_as_x c0".into(),
            name: "Gulvlampe".into(),
            kind: DeviceKind::Light,
            what: Some("floor_lamp".into()),
            room: Some("Living room".into()),
            parts: vec![part],
            is_sure: true,
        };
        assert_eq!(lamp, &expected);
        assert_eq!((&*fan.name, fan.kind, fan.room.as_deref()), ("Plug", DeviceKind::Fan, None));
        assert!(!fan.is_sure, "only one of them can have the plug");
    }

    #[test]
    fn people_say_which_group_is_a_lamp() {
        let group = |name, kind: &str, parts: &[&str], more: Json| {
            let mut options = json!({ "entities": parts, "group_type": kind, "hide_members": false });
            options.as_object_mut().unwrap().extend(more.as_object().cloned().unwrap_or_default());
            (GROUP, name, options)
        };
        let of = |all: &[(&str, &str, Json)]| -> Vec<(String, bool, usize)> {
            found(all).into_iter().map(|one| (one.name, one.is_sure, one.parts.len())).collect()
        };
        let bulbs = ["light.n2", "light.n3"];
        // Its bulbs are only numbered, or hidden.
        assert_eq!(of(&[group("Ceiling lamp", "light", &bulbs, json!({}))]), [("Ceiling lamp".into(), true, 2)]);
        let hides = json!({ "hide_members": true });
        assert_eq!(of(&[group("Chandelier", "light", &bulbs, hides.clone())]), [("Chandelier".into(), true, 2)]);
        // It can be all the lamps of the room, and nobody has one in two rooms.
        let some = of(&[
            group("Living room", "light", &["light.n2", "light.h1"], json!({})),
            (SHOWN_AS, "Floor lamp", json!({ "entity_id": "switch.n1", "target_domain": "light" })),
            group("All", "light", &["light.n2", "light.n4"], json!({})),
            group("With another", "light", &["light.n2", "light.hue"], hides),
            group("Windows", "binary_sensor", &["light.n2"], json!({})),
            group("Itself", "light", &["light.h5"], json!({})),
            group("In a lamp", "light", &["light.n2"], json!({ "hidden": "integration" })),
        ]);
        let expected = [("Floor lamp", true, 1), ("Living room", false, 2), ("With another", false, 1)];
        assert_eq!(some, expected.map(|(name, is_sure, parts)| (name.to_owned(), is_sure, parts)));
    }

    #[test]
    fn automations_mean_the_lamp() {
        let mut files = files(&[
            (GROUP, "Lamp", json!({ "entities": ["light.n2", "light.n4"], "group_type": "light" })),
            (SHOWN_AS, "Door", json!({ "entity_id": "switch.n1", "target_domain": "lock" })),
        ]);
        files.automations = "- id: '1'\n  alias: Button\n  target: light.h0\n  then: lock.h1\n".into();
        let all = files.automations(|node, endpoint| Some(format!("{node}/{endpoint}")));
        let means = |name: &str| all[0].means.iter().find(|one| one.name == name).unwrap();
        assert_eq!((&means("light.h0").part, &*means("light.h0").parts), (&None, &["2/1".into(), "4/1".into()][..]));
        assert_eq!((means("lock.h1").part.as_deref(), means("lock.h1").parts.len()), (Some("1/1"), 0));
        assert_eq!(means("light.n2").part.as_deref(), Some("2/1"), "what it is made of is there as well");
    }

    #[test]
    fn a_switch_stays_one() {
        let of = |name| {
            let options = json!({ "entities": ["switch.n1"], "group_type": "switch", "hide_members": true });
            let one = found(&[(GROUP, name, options)]).remove(0);
            (one.kind, one.what)
        };
        assert_eq!(of("Coffee"), (DeviceKind::Switch, Some("coffee_maker".into())));
        assert_eq!(of("Desk"), (DeviceKind::Switch, None));
    }
}
