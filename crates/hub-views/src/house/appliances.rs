//! Lamps, heaters and everything else that a plug or bulbs control, in the words and pictures that people have for them.

use hub_protocol::house::{ChangeAppliance, Device, DeviceKind, HEATER, Role, roles};
use hub_words::listed;
use uuid::Uuid;

/// What a lamp or an appliance can be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Type {
    pub name: &'static str,
    pub kind: DeviceKind,
    /// None for all others of its kind.
    pub what: Option<&'static str>,
    /// The name of its icon in `hub-icons`.
    pub icon: &'static str,
    /// What people call one, in the languages that the hub knows. A short one has to be a whole word.
    words: &'static [&'static str],
}

const fn new(
    name: &'static str,
    kind: DeviceKind,
    what: Option<&'static str>,
    icon: &'static str,
    words: &'static [&'static str],
) -> Type {
    Type { name, kind, what, icon, words }
}

/// All there are to choose from: first the lamps, and then everything else. The last one of each is for all others.
pub const TYPES: [Type; 16] = {
    use DeviceKind::{Fan, Light, Switch};
    [
        new("Ceiling lamp", Light, Some("ceiling_lamp"), "ceiling-lamp", &["ceiling", "taklampe"]),
        new("Pendant lamp", Light, Some("pendant_lamp"), "pendant-lamp", &["pendant", "chandelier", "pendel"]),
        new("Floor lamp", Light, Some("floor_lamp"), "floor-lamp", &["floor lamp", "standing lamp", "gulvlampe"]),
        new(
            "Table lamp",
            Light,
            Some("table_lamp"),
            "table-lamp",
            &["table", "desk", "bedside", "bordlampe", "nattlampe"],
        ),
        new("Wall lamp", Light, Some("wall_lamp"), "wall-lamp", &["wall", "sconce", "vegglampe"]),
        new(
            "String lights",
            Light,
            Some("string_lights"),
            "string-lights",
            &["string", "fairy", "lyslenke", "lysslynge"],
        ),
        new(
            "Christmas tree",
            Light,
            Some("christmas_tree"),
            "christmas-tree",
            &["christmas tree", "xmas tree", "juletre"],
        ),
        new("Other lamp", Light, None, "idea", &["lamp", "light", "lys"]),
        new("Fan", Fan, None, "fan", &["fan", "ventilator", "vifte"]),
        new("Heater", Switch, Some(HEATER), "heater", &["heater", "radiator", "panelovn", "ovn"]),
        new("Coffee maker", Switch, Some("coffee_maker"), "coffee", &["coffee", "espresso", "kaffe"]),
        new("Humidifier", Switch, Some("humidifier"), "water", &["humidifier", "luftfukter"]),
        new("TV", Switch, Some("tv"), "tv", &["tv", "television"]),
        new("Computer", Switch, Some("computer"), "computer", &["computer", "pc", "printer"]),
        new("Washing machine", Switch, Some("washing_machine"), "laundry", &["washing", "washer", "vaskemaskin"]),
        new("Other", Switch, None, "plug", &[]),
    ]
};

impl Type {
    /// What this is. None for a word that somebody else has come up with, such as the assistant.
    pub fn of(kind: DeviceKind, what: Option<&str>) -> Option<&'static Self> {
        TYPES.iter().find(|one| one.kind == kind && one.what == what)
    }

    /// What something with this name is most likely. None if the name doesn't say.
    pub fn guess(name: &str) -> Option<&'static Self> {
        /// A word this short is a part of many others.
        const SHORT: usize = 3;
        let name = name.to_lowercase();
        let has = |word: &&str| match word.len() <= SHORT {
            true => name.split(|letter: char| !letter.is_alphanumeric()).any(|part| part == *word),
            false => name.contains(*word),
        };
        // What a lamp is more exactly stands before the word for all of them.
        TYPES.iter().find(|one| one.words.iter().any(|word| has(&word)))
    }
}

/// What people call it in a sentence, such as “Edit lamp”.
pub fn noun(kind: DeviceKind) -> &'static str {
    match kind {
        DeviceKind::Light => "lamp",
        DeviceKind::Fan => "fan",
        _ => "appliance",
    }
}

/// What controls this appliance, each with what it does for it.
pub fn made_of<'a>(appliance: &Device, all: &'a [Device]) -> Vec<(&'a Device, Role)> {
    let ids = appliance.parts.as_deref().unwrap_or_default();
    with_roles(appliance.kind, ids, all)
}

fn with_roles<'a>(kind: DeviceKind, ids: &[Uuid], all: &'a [Device]) -> Vec<(&'a Device, Role)> {
    let parts: Vec<&Device> = ids.iter().filter_map(|id| all.iter().find(|device| device.id == *id)).collect();
    let kinds: Vec<DeviceKind> = parts.iter().map(|part| part.kind).collect();
    parts.into_iter().zip(roles(kind, &kinds)).collect()
}

/// What happens when an appliance of this kind is controlled by these devices.
pub fn effect(kind: DeviceKind, ids: &[Uuid], all: &[Device]) -> String {
    let parts = with_roles(kind, ids, all);
    let of = |wanted: Role| -> Vec<String> {
        parts.iter().filter(|(_, role)| *role == wanted).map(|(device, _)| format!("“{}”", device.name)).collect()
    };
    let (main, power) = (of(Role::Main), of(Role::Power));
    let it = noun(kind);
    let does = match (main.as_slice(), power.as_slice()) {
        ([], _) => return format!("Select the plug, switch or bulbs that control this {it}."),
        ([one], []) => format!("The {it} turns on and off with {one}."),
        (several, []) => format!("The {it} controls {} together.", listed(several)),
        (_, power) => {
            let (is, turns) = if power.len() == 1 { ("supplies", "turns") } else { ("supply", "turn") };
            format!(
                "The {it} controls {}. {} {is} the power and {turns} on automatically.",
                listed(&main),
                listed(power)
            )
        }
    };
    let they_move = if parts.len() == 1 { "It moves" } else { "They move" };
    format!("{does} {they_move} to the page of the {it}.")
}

/// What makes the appliances as they are now again after this one, or a new one, gets these parts. Another one that a part
/// belongs to now loses it, and gets it back with this.
pub fn appliances_before(all: &[Device], id: Option<Uuid>, parts: &[Uuid]) -> Vec<(Uuid, ChangeAppliance)> {
    let is_other = |one: &&Device| Some(one.id) == id || one.parts.iter().flatten().any(|part| parts.contains(part));
    let now = |one: &Device| {
        let change = ChangeAppliance { kind: Some(one.kind), what: Some(one.what.clone()), parts: one.parts.clone() };
        (one.id, change)
    };
    all.iter().filter(|one| one.is_appliance()).filter(is_other).map(now).collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{super::tests::device, *};

    #[test]
    fn a_name_says_what_it_is() {
        let of = |name| Type::guess(name).map(|one| one.name);
        assert_eq!(of("Christmas tree"), Some("Christmas tree"));
        assert_eq!(of("Floor lamp by the sofa"), Some("Floor lamp"));
        assert_eq!(of("Window light"), Some("Other lamp"));
        assert_eq!(of("Stasjonær PC"), Some("Computer"));
        assert_eq!(of("Smart plug 3"), None);
        assert_eq!(of("Infant monitor"), None, "a short word has to be a whole one");
    }

    #[test]
    fn every_type_is_known_again() {
        for one in &TYPES {
            assert_eq!(Type::of(one.kind, one.what), Some(one));
        }
        assert_eq!(Type::of(DeviceKind::Light, Some("lava_lamp")), None);
    }

    #[test]
    fn people_know_what_will_happen() {
        let ids = [1, 2, 3].map(Uuid::from_u128);
        let one = |at: usize, name: &str, kind: &str| device(json!({ "id": ids[at], "name": name, "kind": kind }));
        let all = [one(0, "Plug", "switch"), one(1, "Left", "light"), one(2, "Right", "light")];
        let of = |ids: &[Uuid]| effect(DeviceKind::Light, ids, &all);
        assert_eq!(of(&[]), "Select the plug, switch or bulbs that control this lamp.");
        assert_eq!(of(&ids[..1]), "The lamp turns on and off with “Plug”. It moves to the page of the lamp.");
        assert!(of(&ids[1..]).starts_with("The lamp controls “Left” and “Right” together. They move"));
        let power = "The lamp controls “Left” and “Right”. “Plug” supplies the power and turns on automatically. They";
        assert!(of(&ids).starts_with(power));
    }

    #[test]
    fn whoever_loses_a_part_gets_it_back() {
        let id = Uuid::from_u128;
        let lamp = |number: u128, parts: &[u128]| {
            let parts: Vec<Uuid> = parts.iter().copied().map(id).collect();
            device(json!({ "id": id(number), "kind": "light", "what": "floor_lamp", "parts": parts }))
        };
        let all = [lamp(1, &[11, 12]), lamp(2, &[21]), lamp(3, &[]), device(json!({ "id": id(11), "kind": "light" }))];
        let of = |one: Option<Uuid>, parts: &[Uuid]| -> Vec<(Uuid, Option<Vec<Uuid>>)> {
            appliances_before(&all, one, parts).into_iter().map(|(id, change)| (id, change.parts)).collect()
        };
        assert_eq!(of(None, &[id(99)]), [], "a new one that takes nothing from others");
        assert_eq!(of(None, &[id(11)]), [(id(1), Some(vec![id(11), id(12)]))]);
        assert_eq!(of(Some(id(3)), &[id(21)]), [(id(2), Some(vec![id(21)])), (id(3), Some(vec![]))]);
    }
}
