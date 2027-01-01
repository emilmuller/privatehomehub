//! Lamps, heaters and everything else that isn't smart itself, but that something smart works: a plug, a relay in the wall
//! or the bulbs in it.
//!
//! An appliance is a [`Device`] like all others, with its own name, room and history. What works it are its parts, which
//! are devices as well. They belong to the appliance and are in its room, so nobody has to look for a lamp under the name
//! of its plug, and another plug or bulb changes nothing about the lamp.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{Device, DeviceKind};

/// The tables with them and with their parts in the home database, and with that the topics that say that something is
/// different. Their names are in `entities`.
pub const APPLIANCES: &str = "house_appliances";
pub const PARTS: &str = "house_parts";

/// What one is called in `entities`.
pub const APPLIANCE: &str = "appliance";

/// The `what` of one that heats a room.
pub const HEATER: &str = "heater";
/// And of one that cools it.
pub const AIR_CONDITIONER: &str = "air_conditioner";

impl Device {
    pub fn is_appliance(&self) -> bool {
        self.parts.is_some()
    }

    /// Whether it can work an appliance.
    pub fn can_be_part(&self) -> bool {
        matches!(self.kind, DeviceKind::Light | DeviceKind::Switch | DeviceKind::Fan)
            && self.can("on")
            && self.can("off")
            && !self.is_appliance()
            // An automation that follows the appliance would turn in circles.
            && self.details.made_by.is_none()
    }
}

/// What a part does for its appliance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// It does what the appliance does: the bulbs of a lamp, or the plug of a heater.
    Main,
    /// It only gives the others power, such as the plug of a lamp with smart bulbs in it. Without it, they are offline.
    Power,
}

/// The roles of these parts, which are of these kinds, in an appliance of this kind.
pub fn roles(appliance: DeviceKind, parts: &[DeviceKind]) -> Vec<Role> {
    let has_own = appliance != DeviceKind::Switch && parts.contains(&appliance);
    parts.iter().map(|part| if has_own && *part != appliance { Role::Power } else { Role::Main }).collect()
}

/// Whether nobody has to hear that this device is offline, because its appliance is as well, or has turned off its power.
/// `all` are all devices.
pub fn is_offline_with_appliance(device: &Device, all: &[Device]) -> bool {
    let of = |id: Uuid| all.iter().find(|other| other.id == id);
    let Some(appliance) = device.part_of.and_then(of) else { return false };
    if !appliance.reachable {
        return true;
    }
    let parts: Vec<&Device> = appliance.parts.iter().flatten().filter_map(|id| of(*id)).collect();
    let roles = roles(appliance.kind, &parts.iter().map(|part| part.kind).collect::<Vec<_>>());
    let is_off = |(part, role): (&&Device, &Role)| *role == Role::Power && part.reachable && part.is_on == Some(false);
    parts.iter().zip(&roles).any(is_off)
}

/// What an appliance can be. Everything that isn't a lamp or a fan is a switch for the hub.
pub const KINDS_OF_APPLIANCES: [DeviceKind; 3] = [DeviceKind::Light, DeviceKind::Fan, DeviceKind::Switch];

/// What people call each of them, in the languages that the hub knows. What a lamp is more exactly stands before the words
/// for all of them. A short one has to be a whole word.
const WORDS: [(DeviceKind, Option<&str>, &[&str]); 16] = {
    use DeviceKind::{Fan, Light, Switch};
    [
        (Light, Some("ceiling_lamp"), &["ceiling", "taklampe"]),
        (Light, Some("pendant_lamp"), &["pendant", "chandelier", "pendel"]),
        (Light, Some("floor_lamp"), &["floor lamp", "standing lamp", "gulvlampe"]),
        (Light, Some("table_lamp"), &["table", "desk", "bedside", "bordlampe", "nattlampe"]),
        (Light, Some("wall_lamp"), &["wall", "sconce", "vegglampe"]),
        (Light, Some("string_lights"), &["string", "fairy", "lyslenke", "lysslynge"]),
        (Light, Some("christmas_tree"), &["christmas tree", "xmas tree", "juletre"]),
        (Light, None, &["lamp", "light", "lys"]),
        (Fan, None, &["fan", "ventilator", "vifte"]),
        (Switch, Some(HEATER), &["heater", "radiator", "panelovn", "ovn"]),
        (Switch, Some(AIR_CONDITIONER), &["air condition", "aircondition", "aircon", "ac", "klimaanlegg"]),
        (Switch, Some("coffee_maker"), &["coffee", "espresso", "kaffe"]),
        (Switch, Some("humidifier"), &["humidifier", "luftfukter"]),
        (Switch, Some("tv"), &["tv", "television"]),
        (Switch, Some("computer"), &["computer", "pc", "printer"]),
        (Switch, Some("washing_machine"), &["washing", "washer", "vaskemaskin"]),
    ]
};

/// What something with this name is most likely, as its kind and its `what`. None if the name doesn't say.
pub fn guess_appliance(name: &str) -> Option<(DeviceKind, Option<&'static str>)> {
    /// A word this short is a part of many others.
    const SHORT: usize = 3;
    let name = name.to_lowercase();
    let has = |word: &&str| match word.len() <= SHORT {
        true => name.split(|letter: char| !letter.is_alphanumeric()).any(|part| part == *word),
        false => name.contains(*word),
    };
    WORDS.iter().find(|(.., words)| words.iter().any(|word| has(&word))).map(|(kind, what, _)| (*kind, *what))
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NewAppliance {
    pub name: String,
    /// One of [`KINDS_OF_APPLIANCES`].
    pub kind: DeviceKind,
    /// More exactly what it is, such as `floor_lamp`, `christmas_tree` or `heater`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub what: Option<String>,
    /// The devices that work it. One that is a part of another appliance belongs to this one then.
    pub parts: Vec<Uuid>,
    /// Without one, it is where the first part is that is in a room.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub room: Option<Uuid>,
}

/// What is left out stays. Its name, its room and whether it is hidden are as with all devices, see
/// [`ChangeDevice`](super::ChangeDevice).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ChangeAppliance {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<DeviceKind>,
    #[serde(deserialize_with = "crate::given", skip_serializing_if = "Option::is_none")]
    pub what: Option<Option<String>>,
    /// All of them. Without any, it stays as it is for another plug or bulb.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parts: Option<Vec<Uuid>>,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn device(id: u128, kind: &str, more: serde_json::Value) -> Device {
        let mut device = json!({
            "id": Uuid::from_u128(id), "plugin": Uuid::nil(), "name": "A device", "kind": kind, "reachable": true,
            "changed_at": "2026-12-24T12:00:00Z", "can": ["on", "off"],
        });
        device.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        serde_json::from_value(device).unwrap()
    }

    #[test]
    fn a_plug_works_a_lamp_or_only_gives_it_power() {
        use DeviceKind::{Fan, Light, Switch};
        use Role::{Main, Power};
        assert_eq!(roles(Light, &[Switch]), [Main]);
        assert_eq!(roles(Light, &[Switch, Light, Light]), [Power, Main, Main]);
        assert_eq!(roles(Light, &[Switch, Fan]), [Main, Main]);
        assert_eq!(roles(Switch, &[Switch, Light]), [Main, Main]);
        assert_eq!(roles(Light, &[]), []);
    }

    #[test]
    fn a_bulb_without_power_is_not_missed() {
        let ids = [2, 3, 4].map(Uuid::from_u128);
        let lamp = |reachable| device(1, "light", json!({ "parts": ids, "reachable": reachable }));
        let part = |id, kind, is_on, reachable| {
            device(id, kind, json!({ "part_of": Uuid::from_u128(1), "is_on": is_on, "reachable": reachable }))
        };
        let bulbs = [part(3, "light", true, false), part(4, "light", true, true)];
        let all = |lamp: Device, is_on| [vec![lamp, part(2, "switch", is_on, true)], bulbs.to_vec()].concat();
        assert!(!is_offline_with_appliance(&bulbs[0], &all(lamp(true), true)), "only this one is offline");
        assert!(is_offline_with_appliance(&bulbs[0], &all(lamp(true), false)), "the plug is off");
        assert!(is_offline_with_appliance(&bulbs[0], &all(lamp(false), true)), "the whole lamp is offline");
        assert!(!is_offline_with_appliance(&lamp(false), &all(lamp(false), true)));
    }

    #[test]
    fn a_name_says_what_it_is() {
        use DeviceKind::{Light, Switch};
        assert_eq!(guess_appliance("Christmas tree"), Some((Light, Some("christmas_tree"))));
        assert_eq!(guess_appliance("Floor lamp by the sofa"), Some((Light, Some("floor_lamp"))));
        assert_eq!(guess_appliance("Window light"), Some((Light, None)));
        assert_eq!(guess_appliance("Stasjonær PC"), Some((Switch, Some("computer"))));
        assert_eq!(guess_appliance("Smart plug 3"), None);
        assert_eq!(guess_appliance("Infant monitor"), None, "a short word has to be a whole one");
    }

    #[test]
    fn what_can_be_turned_on_can_be_a_part() {
        assert!(device(1, "switch", json!({})).can_be_part());
        assert!(!device(1, "lock", json!({})).can_be_part());
        assert!(!device(1, "switch", json!({ "can": [] })).can_be_part());
        assert!(!device(1, "light", json!({ "parts": [] })).can_be_part());
        assert!(!device(1, "switch", json!({ "details": { "made_by": "evening" } })).can_be_part());
    }
}
