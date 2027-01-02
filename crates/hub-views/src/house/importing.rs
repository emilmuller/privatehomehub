//! What there is in a backup of Home Assistant, and what becomes of it here.

use hub_protocol::house::{DeviceKind, InBackup, Link, OldAppliance, OldKind, OtherSystem, WaitingAutomation};
use hub_words::listed_in_short;

use super::{Type, heating::names};

/// More names than this don't help anybody to recognize their home.
const NAMES: usize = 4;

/// What a line about it stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FoundKind {
    Devices,
    Network,
    History,
    Automations,
    /// Lamps and everything else that isn't smart itself. People choose them, so they only are here after the import.
    Appliances,
    /// Another system that a plugin can connect with once somebody signs in.
    Plugin,
    /// One that is connected, or will be with the import.
    Connected,
    /// One that should be, but isn't.
    Failed,
    /// One that the hub can't connect with yet.
    Unknown,
}

/// One thing in the backup, with what happens to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub kind: FoundKind,
    pub title: String,
    pub about: String,
}

fn some_of<'a>(names: impl ExactSizeIterator<Item = &'a str>) -> String {
    let count = names.len();
    let mut names: Vec<String> = names.take(if count > NAMES + 1 { NAMES } else { count }).map(str::to_owned).collect();
    if count > names.len() {
        names.push(format!("{} more", count - names.len()));
    }
    names.join(", ")
}

fn counted(count: usize, one: &str, more: &str) -> String {
    match count {
        1 => format!("1 {one}"),
        count => format!("{count} {more}"),
    }
}

fn how_many(kind: OldKind, count: usize) -> String {
    match kind {
        OldKind::Automation => counted(count, "automation", "automations"),
        OldKind::Script => counted(count, "script", "scripts"),
        OldKind::Scene => counted(count, "scene", "scenes"),
        OldKind::Thermostat => counted(count, "virtual thermostat", "virtual thermostats"),
        OldKind::Other => counted(count, "other automation", "other automations"),
    }
}

/// `2 automations, 1 scene`.
fn all_automations(backup: &InBackup) -> String {
    const KINDS: [OldKind; 5] =
        [OldKind::Automation, OldKind::Thermostat, OldKind::Script, OldKind::Scene, OldKind::Other];
    let of = |kind| (kind, backup.automations.iter().filter(|one| one.kind == kind).count());
    let kinds = KINDS.map(of).into_iter().filter(|(_, count)| *count > 0);
    kinds.map(|(kind, count)| how_many(kind, count)).collect::<Vec<_>>().join(", ")
}

fn other(system: &OtherSystem) -> Found {
    let (kind, about) = match &system.link {
        Link::Unknown => (FoundKind::Unknown, "The hub can't connect with this yet, so its devices aren't imported"),
        Link::Plugin => (FoundKind::Plugin, "Add it as a plugin after the import and sign in there"),
        Link::SignIn => (FoundKind::Connected, "Added as a plugin with the sign-in from the backup"),
        Link::Connected => (FoundKind::Connected, "Connected"),
        Link::Failed { why } => (FoundKind::Failed, why.as_str()),
    };
    Found { kind, title: system.name.clone(), about: about.into() }
}

/// Everything in it, with what happens to it. Nothing about the devices if they can't be imported.
pub fn in_backup(backup: &InBackup) -> Vec<Found> {
    let has_devices = has_devices(backup);
    let devices = has_devices.then(|| Found {
        kind: FoundKind::Devices,
        title: match backup.rooms.len() {
            0 => counted(backup.devices.len(), "Matter device", "Matter devices"),
            rooms => format!(
                "{} in {}",
                counted(backup.devices.len(), "Matter device", "Matter devices"),
                counted(rooms, "room", "rooms")
            ),
        },
        about: some_of(backup.devices.iter().map(String::as_str)),
    });
    let network = (has_devices && backup.has_network).then(|| Found {
        kind: FoundKind::Network,
        title: "Thread network".into(),
        about: "Your devices stay in it, so you don't have to add them again".into(),
    });
    let history = (has_devices && backup.has_history).then(|| Found {
        kind: FoundKind::History,
        title: "History of your devices".into(),
        about: "It's added after the import, which can take a few minutes".into(),
    });
    let automations = (!backup.automations.is_empty()).then(|| Found {
        kind: FoundKind::Automations,
        title: all_automations(backup),
        about: match backup.automations.len() {
            1 => "The assistant can set it up for you after the import".into(),
            _ => "The assistant can set them up for you after the import".into(),
        },
    });
    let here = (backup.here > 0).then(|| Found {
        kind: FoundKind::Connected,
        title: counted(backup.here, "Matter device", "Matter devices"),
        about: "Already on your hub, so nothing changes for them".into(),
    });
    let first = [devices, network, history, here, automations].into_iter().flatten();
    // What works comes first.
    let (known, unknown): (Vec<_>, Vec<_>) =
        backup.others.iter().map(other).partition(|one| one.kind != FoundKind::Unknown);
    first.chain(known).chain(unknown).collect()
}

fn has_devices(backup: &InBackup) -> bool {
    backup.problem.is_none() && !backup.devices.is_empty()
}

/// The button that imports it. None if there is nothing to import.
pub fn import_button(backup: &InBackup) -> Option<&'static str> {
    let connects = backup.others.iter().any(|one| one.link == Link::SignIn);
    match has_devices(backup) || connects {
        true => Some("Import"),
        false => (!backup.automations.is_empty()).then_some("Import automations"),
    }
}

/// What to do before the devices move, because two systems that say they are the same confuse every device.
pub fn before_import(backup: &InBackup) -> Option<String> {
    let antenna = " Then connect the Thread antenna to the computer that your hub runs on.";
    let antenna = if backup.has_network { antenna } else { "" };
    has_devices(backup).then(|| format!("Only one of them can control your devices.{antenna}"))
}

/// The lamps and appliances that are selected at first.
pub fn sure_ones(backup: &InBackup) -> Vec<String> {
    backup.appliances.iter().filter(|one| one.is_sure).map(|one| one.key.clone()).collect()
}

/// Selects one of them, or takes it back. Two that the same bulb controls can't both be selected.
pub fn select(backup: &InBackup, chosen: &mut Vec<String>, key: &str) {
    if let Some(at) = chosen.iter().position(|one| one == key) {
        chosen.remove(at);
        return;
    }
    let one = |key: &str| backup.appliances.iter().find(|one| one.key == key);
    let Some(new) = one(key) else { return };
    chosen.retain(|other| !one(other).is_some_and(|other| other.shares_with(new)));
    chosen.push(key.to_owned());
}

/// The name of the icon of one of them.
pub fn icon_of(one: &OldAppliance) -> &'static str {
    let exact = Type::of(one.kind, one.what.as_deref()).or_else(|| Type::of(one.kind, None));
    exact.or_else(|| Type::of(DeviceKind::Light, None)).map_or("idea", |one| one.icon)
}

/// What controls one of them.
pub fn controlled_by(one: &OldAppliance) -> String {
    match &one.parts[..] {
        [only] if only.what.trim() == one.name.trim() => "Controlled by a device with the same name".into(),
        parts => {
            let names: Vec<&str> = parts.iter().map(|part| part.what.as_str()).collect();
            format!("Controlled by {}", listed_in_short(&names))
        }
    }
}

/// What people read below all of them.
pub fn about_appliances(backup: &InBackup) -> String {
    let about = "Home Assistant shows these instead of the plugs and bulbs that control them.";
    match backup.appliances.iter().all(|one| one.is_sure) {
        true => about.into(),
        false => {
            format!("{about} Select a group only if it's one lamp, because it can also be all the lamps in a room.")
        }
    }
}

/// The ones that were imported, once it's done.
pub fn imported_appliances(backup: &InBackup) -> Option<Found> {
    let count = backup.appliances.len();
    (count > 0).then(|| Found {
        kind: FoundKind::Appliances,
        title: match &backup.appliances[..] {
            [only] => only.name.clone(),
            all if all.iter().all(|one| one.kind == DeviceKind::Light) => format!("{count} lamps"),
            _ => format!("{count} lamps and appliances"),
        },
        about: match count {
            1 => "Shown in Smart home as soon as a device that controls it is online".into(),
            _ => "Each one is shown in Smart home as soon as a device that controls it is online".into(),
        },
    })
}

/// What is said about it once it's done.
pub fn after_import(backup: &InBackup) -> String {
    let connects = backup.others.iter().any(|one| one.link == Link::Connected);
    match (has_devices(backup), connects || backup.automations.is_empty()) {
        (true, _) => {
            "Your devices connect over the next few minutes. Battery devices can take longer, because they only listen \
             now and then."
        }
        (false, false) => "The assistant can set up your automations now.",
        (false, true) => "Your devices are in Smart home.",
    }
    .into()
}

/// What one that waits is, below its name.
fn waiting_kind(one: &WaitingAutomation) -> &'static str {
    match (one.kind, one.is_on) {
        (OldKind::Automation, true) => "Automation",
        (OldKind::Automation, false) => "Automation, turned off in Home Assistant",
        (OldKind::Script, _) => "Script",
        (OldKind::Scene, _) => "Scene",
        (OldKind::Thermostat, _) => "Virtual thermostat",
        (OldKind::Other, _) => "Other",
    }
}

/// What it does, if the hub has understood it, or what it is and what keeps somebody from setting it up.
pub fn about_waiting(one: &WaitingAutomation) -> String {
    if let Some(does) = &one.does {
        let off =
            if one.is_on { "" } else { " It was turned off in Home Assistant, so it stays off until you turn it on." };
        return format!("{does}{off}");
    }
    let kind = waiting_kind(one);
    match &one.waits_for[..] {
        [] => one.unknown.as_ref().map_or_else(|| kind.into(), |why| format!("{kind} · {why}")),
        [_] => format!("{kind} · {} hasn't been online since the import", waits_for(one)),
        _ => format!("{kind} · {} haven't been online since the import", waits_for(one)),
    }
}

/// What all of them have in common, and who sets them up.
pub fn about_all_waiting(all: &[WaitingAutomation]) -> String {
    let by_hub = all.iter().filter(|one| one.does.is_some()).count();
    let rooms = all.iter().filter(|one| one.does.is_none() && one.kind == OldKind::Thermostat).count();
    let by_assistant = all.len() - by_hub - rooms;
    let mut words = "These don't run on your hub yet.".to_owned();
    words += match (by_hub > 0, by_assistant > 0) {
        (true, true) => {
            " The hub has understood those that say what they do and can set them up right away. The assistant can write \
             the others."
        }
        (true, false) => " The hub has understood what they do and can set them up right away.",
        (false, true) => " The assistant can write them for it.",
        (false, false) => "",
    };
    if rooms > 0 {
        words += " A virtual thermostat becomes the heating of its room.";
    }
    words
}

/// What to do before. Nobody knows what a device can do that hasn't said anything yet.
pub fn turn_on_first(one: &WaitingAutomation) -> String {
    format!("Turn on {} first", waits_for(one))
}

fn waits_for(one: &WaitingAutomation) -> String {
    names(one.waits_for.iter().map(String::as_str))
}

/// What the assistant is asked to do with one of them.
pub fn ask_to_set_up(one: &WaitingAutomation) -> String {
    let kind = match one.kind {
        OldKind::Automation | OldKind::Other => "automation",
        OldKind::Script => "script",
        OldKind::Scene => "scene",
        OldKind::Thermostat => "virtual thermostat",
    };
    format!("Set up the {kind} “{}” from Home Assistant.", one.name)
}

#[cfg(test)]
mod tests {
    use hub_protocol::house::{Meaning, OldAutomation};

    use super::*;

    fn home() -> InBackup {
        let names = ["Lamp", "Plug", "Blind", "Button", "Door", "Window"];
        let old = |kind| OldAutomation { kind, ..OldAutomation::default() };
        let system = |name: &str, link| OtherSystem { name: name.into(), link, ..OtherSystem::default() };
        InBackup {
            devices: names.map(Into::into).to_vec(),
            rooms: vec!["Hall".into(), "Kitchen".into()],
            has_network: true,
            has_history: false,
            automations: vec![old(OldKind::Thermostat), old(OldKind::Automation), old(OldKind::Thermostat)],
            others: vec![system("Sonos", Link::Unknown), system("MELCloud", Link::SignIn)],
            ..InBackup::default()
        }
    }

    #[test]
    fn says_what_is_in_a_backup_and_what_becomes_of_it() {
        let found = in_backup(&home());
        let titles: Vec<&str> = found.iter().map(|one| &*one.title).collect();
        let automations = "1 automation, 2 virtual thermostats";
        assert_eq!(titles, ["6 Matter devices in 2 rooms", "Thread network", automations, "MELCloud", "Sonos"]);
        assert_eq!(found[0].about, "Lamp, Plug, Blind, Button, 2 more");
        assert_eq!(found[4].kind, FoundKind::Unknown);
        assert!(before_import(&home()).unwrap().contains("antenna"));
    }

    #[test]
    fn a_second_import_says_what_is_here_already() {
        let again =
            InBackup { devices: vec![], rooms: vec![], has_network: false, here: 6, automations: vec![], ..home() };
        let found: Vec<_> = in_backup(&again).into_iter().map(|one| (one.kind, one.title)).collect();
        let here = (FoundKind::Connected, "6 Matter devices".to_owned());
        assert_eq!(found[..2], [here, (FoundKind::Connected, "MELCloud".into())]);
        assert_eq!((import_button(&again), before_import(&again)), (Some("Import"), None));
        assert_eq!(after_import(&again), "Your devices are in Smart home.");
        assert_eq!(import_button(&InBackup { others: vec![], ..again }), None, "there is nothing new");
    }

    #[test]
    fn people_choose_which_group_is_a_lamp() {
        let one = |name: &str, parts: &[&str], is_sure| {
            let part =
                |name: &&str| Meaning { name: format!("light.{name}"), what: (*name).into(), ..Meaning::default() };
            let parts = parts.iter().map(part).collect();
            OldAppliance {
                key: name.into(),
                name: name.into(),
                kind: DeviceKind::Light,
                parts,
                is_sure,
                ..Default::default()
            }
        };
        let appliances = vec![
            one("Floor lamp", &["Floor lamp"], true),
            one("Chandelier", &["1", "2"], false),
            one("Hall", &["Floor lamp", "1", "2"], false),
        ];
        let backup = InBackup { appliances, ..home() };
        let mut chosen = sure_ones(&backup);
        assert_eq!(chosen, ["Floor lamp"]);
        select(&backup, &mut chosen, "Chandelier");
        assert_eq!(chosen, ["Floor lamp", "Chandelier"]);
        select(&backup, &mut chosen, "Hall");
        assert_eq!(chosen, ["Hall"], "each bulb is only in one lamp");
        select(&backup, &mut chosen, "Hall");
        assert!(chosen.is_empty());
        let told: Vec<String> = backup.appliances.iter().map(controlled_by).collect();
        let same = "Controlled by a device with the same name";
        assert_eq!(told, [same, "Controlled by 1 and 2", "Controlled by Floor lamp, 1 and 2"]);
        assert!(about_appliances(&backup).contains("only if it's one lamp"));
        assert_eq!(imported_appliances(&backup).unwrap().title, "3 lamps");
        assert_eq!(imported_appliances(&home()), None);
    }

    #[test]
    fn says_which_devices_to_turn_on_first() {
        let of = |names: &[&str]| WaitingAutomation {
            id: uuid::Uuid::nil(),
            name: "Bedroom".into(),
            kind: OldKind::Thermostat,
            is_on: true,
            heating: None,
            does: None,
            unknown: None,
            waits_for: names.iter().map(|&name| name.into()).collect(),
        };
        assert_eq!(about_waiting(&of(&[])), "Virtual thermostat");
        assert_eq!(about_waiting(&of(&["Plug"])), "Virtual thermostat · “Plug” hasn't been online since the import");
        assert_eq!(turn_on_first(&of(&["Plug", "Air"])), "Turn on “Plug” and “Air” first");
    }

    #[test]
    fn says_what_the_hub_can_set_up_itself() {
        let of = |kind, does: Option<&str>| WaitingAutomation {
            id: uuid::Uuid::nil(),
            name: "Hall".into(),
            kind,
            is_on: does.is_none(),
            heating: None,
            does: does.map(Into::into),
            unknown: None,
            waits_for: vec![],
        };
        let why = Some("The hub can't write its trigger “zone” yet".to_owned());
        let other = WaitingAutomation { unknown: why, ..of(OldKind::Automation, None) };
        assert_eq!(about_waiting(&other), "Automation · The hub can't write its trigger “zone” yet");
        let known = of(OldKind::Automation, Some("Turns off “Lamp” at 22:00."));
        assert!(about_waiting(&known).starts_with("Turns off “Lamp” at 22:00. It was turned off in Home Assistant"));
        let (script, room) = (of(OldKind::Script, None), of(OldKind::Thermostat, None));
        assert!(!about_all_waiting(&[known.clone(), room]).contains("assistant"));
        assert!(about_all_waiting(&[known, script]).contains("can write the others"));
    }

    #[test]
    fn devices_that_cannot_move_are_not_promised() {
        let backup = InBackup { problem: Some("There are no Matter devices in this backup".into()), ..home() };
        assert!(in_backup(&backup).iter().all(|one| one.kind != FoundKind::Devices && one.kind != FoundKind::Network));
        assert_eq!(import_button(&backup), Some("Import"), "the heat pump still can");
        assert_eq!(before_import(&backup), None);
        let signed_out = InBackup { others: vec![], ..backup };
        assert_eq!(import_button(&signed_out), Some("Import automations"));
        assert_eq!(import_button(&InBackup { automations: vec![], ..signed_out }), None);
    }

    #[test]
    fn five_names_are_all_named() {
        assert_eq!(some_of(["a", "b", "c", "d", "e"].into_iter()), "a, b, c, d, e");
        assert_eq!(some_of(["a"].into_iter()), "a");
    }
}
