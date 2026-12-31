//! The devices at home: what they do, which room they are in, and what is worth knowing about all of them.

mod adding;
pub mod automations;
mod firmware;
mod graph;
mod notes;
mod plugins;
pub mod preview;
mod wishes;
mod words;

use hub_protocol::house::{AUTOMATIC, Command, Device, DeviceKind};
use uuid::Uuid;

pub use adding::{AddStep, CodeKind, StepState, add_steps, grouped, kind_of_code, new_device};
pub use firmware::{about_update, how_far, share_done};
pub use graph::{Mark, Range, Span, exactly, in_their_unit, levels, marks, yes_or_no};
pub use notes::{AtHome, Note, Weight, at_home, notes, warmth, warmth_inside};
pub use plugins::how_it_is;
pub use wishes::{SETTLES, ToSend, Wishes};
pub use words::{by_click, how, how_beside, icon, is_busy, level, measure, plain, question, says_nothing};

/// What stands under each other for one room, or for everything that is in none.
#[derive(Debug, Clone, PartialEq)]
pub struct Room<'a> {
    pub name: Option<&'a str>,
    pub scenes: Vec<&'a Device>,
    /// What can be used.
    pub tiles: Vec<&'a Device>,
    /// What can only be looked at.
    pub readings: Vec<&'a Device>,
    /// Both, of what nobody looks for.
    pub more: Vec<&'a Device>,
    pub warmth: Option<(f64, String)>,
}

/// Those that were asked for by name, in that order. Otherwise all that fit and are worth seeing.
pub fn find(all: &[Device], ids: &[Uuid], room: Option<&str>, kind: Option<DeviceKind>) -> Vec<Device> {
    if !ids.is_empty() {
        return ids.iter().filter_map(|id| all.iter().find(|device| device.id == *id).cloned()).collect();
    }
    let fits = |device: &&Device| {
        let here = device.room.as_deref().unwrap_or_default();
        room.is_none_or(|wanted| wanted.eq_ignore_ascii_case(here))
            && kind.is_none_or(|kind| kind == device.kind)
            && !device.hidden
            && !device.minor
    };
    let mut found: Vec<Device> = all.iter().filter(fits).cloned().collect();
    found.sort_by_key(|device| (device.kind, device.name.to_lowercase()));
    found
}

/// Its name, with the room if others are called the same.
pub fn full_name(device: &Device, all: &[Device]) -> String {
    let is_shared = all.iter().any(|other| other.id != device.id && !other.hidden && other.name == device.name);
    match &device.room {
        Some(room) if is_shared => format!("{}, {room}", device.name),
        _ => device.name.clone(),
    }
}

/// The names of all rooms, in the order of the alphabet.
pub fn names_of_rooms(all: &[Device]) -> Vec<String> {
    let mut rooms: Vec<_> = all.iter().filter_map(|device| device.room.clone()).collect();
    rooms.sort_by_key(|room| room.to_lowercase());
    rooms.dedup();
    rooms
}

/// The room with the most in it first, and what is in none of them at the end.
pub fn rooms(all: &[Device], with_hidden: bool) -> Vec<Room<'_>> {
    let shown: Vec<&Device> = all.iter().filter(|device| with_hidden || !device.hidden).collect();
    let mut names: Vec<Option<&str>> = shown.iter().map(|device| device.room.as_deref()).collect();
    names.sort_by_key(|name| (name.is_none(), name.map(str::to_lowercase)));
    names.dedup();
    let room = |name: Option<&'_ str>| {
        let here: Vec<&Device> = shown.iter().copied().filter(|device| device.room.as_deref() == name).collect();
        let of = |wanted: &dyn Fn(&Device) -> bool| -> Vec<&Device> {
            let mut some: Vec<&Device> = here.iter().copied().filter(|device| wanted(device)).collect();
            some.sort_by_key(|device| (device.kind, device.name.to_lowercase()));
            some
        };
        let is_scene = |device: &Device| device.kind == DeviceKind::Scene;
        Room {
            scenes: of(&|device| !device.minor && is_scene(device)),
            tiles: of(&|device| !device.minor && !is_scene(device) && !device.can.is_empty()),
            readings: of(&|device| !device.minor && !is_scene(device) && device.can.is_empty()),
            more: of(&|device| device.minor),
            warmth: name.and_then(|_| warmth(&here)),
            name: None,
        }
    };
    let mut rooms: Vec<_> = names.into_iter().map(|name| Room { name, ..room(name) }).collect();
    rooms.sort_by_key(|room| (room.name.is_none(), std::cmp::Reverse(room.tiles.len())));
    rooms
}

/// How a device will be once it has done something. What nobody can know stays as it is.
pub fn expect(device: &mut Device, command: &Command) {
    let number = command.to.as_f64();
    let words = command.to.as_str().map(str::to_owned);
    let state = |device: &mut Device, state: &str| device.state = Some(state.into());
    match command.name.as_str() {
        "on" | "off" => {
            let is_on = command.name == "on";
            // A lamp that comes on is as bright as it was before, which only the lamp knows.
            if device.is_on != Some(is_on) {
                device.level = device.level.filter(|_| device.kind != DeviceKind::Light);
            }
            device.is_on = Some(is_on);
            state(device, &command.name);
        }
        "level" => {
            device.level = number;
            let is_some = number.is_some_and(|level| level > 0.);
            match device.kind {
                DeviceKind::Media => {}
                DeviceKind::Cover | DeviceKind::Valve => {
                    device.is_on = Some(is_some);
                    state(device, if is_some { "open" } else { "closed" });
                }
                _ => {
                    device.is_on = Some(is_some);
                    state(device, if is_some { "on" } else { "off" });
                }
            }
        }
        "target" => device.target = number,
        "mode" => {
            if let (DeviceKind::Climate, Some(mode)) = (device.kind, &words) {
                device.is_on = Some(mode != "off");
                state(device, mode);
            }
            device.mode = words;
        }
        "warmth" => (device.details.warmth, device.details.color, device.is_on) = (number, None, Some(true)),
        "color" => (device.details.color, device.details.warmth, device.is_on) = (words, None, Some(true)),
        "open" if device.kind == DeviceKind::Cover => state(device, "opening"),
        "close" if device.kind == DeviceKind::Cover => state(device, "closing"),
        // Whether a door is locked is nothing to guess about.
        "lock" => state(device, "locking"),
        "unlock" => state(device, "unlocking"),
        "play" => state(device, "playing"),
        "pause" => state(device, "paused"),
        AUTOMATIC => {
            if let Some(by_hand) = device.details.by_hand.take() {
                expect(device, &by_hand.wants);
            }
        }
        _ => {}
    }
}

/// One step more or less, within the limits of the device.
pub fn step(device: &Device, turns: f64) -> Command {
    let details = &device.details;
    let step = details.step.filter(|step| *step > 0.).unwrap_or(0.5);
    let (least, most) = (details.least.unwrap_or(f64::MIN), details.most.unwrap_or(f64::MAX));
    let now = device.target.unwrap_or_default();
    // Steps of 0.1 would add up to something like 20.700000000000003.
    let next = ((now + step * turns) / step).round() * step;
    Command::to("target", ((next * 1000.).round() / 1000.).clamp(least, most))
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};
    use uuid::Uuid;

    use super::*;

    pub fn device(more: Value) -> Device {
        let mut whole = json!({
            "id": Uuid::nil(), "plugin": Uuid::nil(), "name": "Ceiling", "kind": "light", "reachable": true,
            "changed_at": "2026-12-24T12:00:00Z",
        });
        whole.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        serde_json::from_value(whole).unwrap()
    }

    #[test]
    fn devices_with_the_same_name_are_told_apart() {
        let one = |name: &str, room: Option<&str>| device(json!({ "id": Uuid::new_v4(), "name": name, "room": room }));
        let all = [
            one("Ceiling", Some("Hall")),
            one("Ceiling", Some("Kitchen")),
            one("Sofa lamp", Some("Hall")),
            one("Ceiling", None),
        ];
        let names = all.iter().map(|device| full_name(device, &all)).collect::<Vec<_>>();
        assert_eq!(names, ["Ceiling, Hall", "Ceiling, Kitchen", "Sofa lamp", "Ceiling"]);
    }

    #[test]
    fn devices_look_the_way_they_are_about_to_be() {
        let mut lamp = device(json!({ "is_on": false, "state": "off" }));
        expect(&mut lamp, &Command::to("level", 40.));
        assert_eq!((lamp.is_on, lamp.level, lamp.state.as_deref()), (Some(true), Some(40.), Some("on")));
        expect(&mut lamp, &Command::new("off"));
        assert_eq!((lamp.is_on, lamp.level), (Some(false), None));

        let mut heater = device(json!({ "kind": "climate", "is_on": true, "mode": "heat", "target": 20 }));
        expect(&mut heater, &Command::to("mode", "off"));
        assert_eq!((heater.is_on, heater.mode.as_deref()), (Some(false), Some("off")));

        // A door is only unlocked when the lock says so.
        let mut door = device(json!({ "kind": "lock", "is_on": false, "state": "locked" }));
        expect(&mut door, &Command::new("unlock"));
        assert_eq!((door.is_on, door.state.as_deref()), (Some(false), Some("unlocking")));
    }

    #[test]
    fn steps_are_exact_and_stay_within_limits() {
        let of = |target: f64, turns: f64| {
            let details = json!({ "step": 0.1, "least": 5, "most": 21 });
            step(&device(json!({ "kind": "climate", "target": target, "details": details })), turns).to
        };
        assert_eq!((of(20.6, 1.), of(20.7, -2.), of(21., 1.)), (json!(20.7), json!(20.5), json!(21.)));
    }

    #[test]
    fn everything_has_its_place() {
        let all = [
            device(json!({ "name": "Roof", "can": ["on"] })),
            device(json!({ "name": "Spots", "room": "kitchen", "can": ["on", "off"] })),
            device(json!({ "name": "Battery", "room": "kitchen", "kind": "sensor", "minor": true })),
            device(json!({ "name": "Air", "room": "Bath", "kind": "sensor", "what": "temperature", "value": 23 })),
            device(json!({ "name": "Old", "room": "Attic", "hidden": true })),
        ];
        let names = |with_hidden| rooms(&all, with_hidden).iter().map(|room| room.name).collect::<Vec<_>>();
        assert_eq!(names(false), [Some("kitchen"), Some("Bath"), None]);
        assert_eq!(names(true)[1], Some("Attic"));
        let rooms = rooms(&all, false);
        assert_eq!((rooms[1].readings.len(), rooms[1].warmth.clone()), (1, Some((23., "°C".into()))));
        assert_eq!((rooms[0].tiles.len(), rooms[0].more.len()), (1, 1));
    }
}
