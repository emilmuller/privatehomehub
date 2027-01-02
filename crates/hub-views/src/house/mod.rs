//! The devices at home: what they do, which room they are in, and what is worth knowing about all of them.

mod adding;
mod air;
mod appliances;
pub mod automations;
pub mod electricity;
mod firmware;
mod graph;
pub mod heating;
pub mod importing;
pub mod later;
pub mod network;
mod notes;
mod plugins;
pub mod preview;
pub mod remote;
mod rooms;
pub mod scenes;
pub mod schedules;
mod whole;
mod wishes;
mod words;

use std::collections::HashSet;

use hub_protocol::house::{AUTOMATIC, Command, Device, DeviceKind, LATER, Later, Layout, is_same};
use uuid::Uuid;

pub use adding::{AddStep, CodeKind, StepState, add_steps, added, grouped, kind_of_code, maker_and_model, new_device,
    room_in_name,
};
pub use air::{Air, Steps, mode_icon, step_now};
pub use appliances::{TYPES, Type, appliances_before, effect, made_of, noun};
pub use firmware::{about_update, how_far, share_done};
pub use graph::{Mark, Range, Span, as_it_is, exactly, in_their_unit, marks, of_key, scale, yes_or_no};
pub use hub_protocol::house::is_low;
pub use notes::{AtHome, Note, Opens, Weight, at_home, note_of_nearby, notes, warmth, warmth_inside};
pub use plugins::{how_it_is, notes_of_plugins};
pub use rooms::{
    Over, Room, arranged, back, dragged, groups, ideas, name_beside, name_of_thing, place_in, rooms, things, with_ids,
};
pub use whole::{Parts, explained, main_of, name_within, parts, period};
pub use wishes::{SETTLES, ToSend, Wishes};
pub use words::{
    by_click, has_nothing_to_play, how, how_beside, icon, is_busy, level, measure, plain, question, says_nothing,
};

/// Which devices somebody wants to see. All of it has to be true for each of them.
#[derive(Debug, Clone, Default)]
pub struct Asked {
    /// The name of a room, also with its floor as in “Hall, Upstairs”.
    pub room: Option<String>,
    pub floor: Option<String>,
    pub kind: Option<DeviceKind>,
}

/// The device with this id, or the lamp that it has become a part of since somebody has noted the id.
pub fn whole(all: &[Device], id: Uuid) -> Option<&Device> {
    let of = |id: Uuid| all.iter().find(|device| device.id == id);
    let device = of(id)?;
    Some(device.part_of.and_then(of).unwrap_or(device))
}

/// Those that were asked for by their ids, in that order. Otherwise all that fit and are worth seeing.
pub fn find(all: &[Device], layout: &Layout, ids: &[Uuid], asked: &Asked) -> Vec<Device> {
    if !ids.is_empty() {
        let mut known = HashSet::new();
        let found = ids.iter().filter_map(|id| whole(all, *id)).filter(|device| known.insert(device.id));
        return found.cloned().collect();
    }
    let fits = |device: &&Device| {
        let room = device.room_id.and_then(|id| layout.room(id));
        let floor = room.and_then(|room| layout.floor(room.floor?));
        let names = device.room.clone().into_iter().chain(room.map(|room| layout.full_name(room)));
        asked.room.as_ref().is_none_or(|wanted| names.into_iter().any(|name| is_same(&name, wanted)))
            && asked.floor.as_ref().is_none_or(|wanted| floor.is_some_and(|floor| is_same(&floor.name, wanted)))
            && asked.kind.is_none_or(|kind| kind == device.kind)
            && !device.hidden
            && !device.minor
            && device.part_of.is_none()
    };
    let mut found: Vec<Device> = all.iter().filter(fits).cloned().collect();
    found.sort_by_key(|device| (device.kind, device.name.to_lowercase()));
    found
}

/// Its name, with the room if others are called the same.
pub fn full_name(device: &Device, all: &[Device]) -> String {
    let is_shown = |other: &&Device| !other.hidden && other.part_of.is_none();
    let is_shared = all.iter().filter(is_shown).any(|other| other.id != device.id && other.name == device.name);
    match &device.room {
        Some(room) if is_shared => format!("{}, {room}", device.name),
        _ => device.name.clone(),
    }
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
        "mute" => device.details.is_muted = command.to.as_bool(),
        "app" => {
            (device.details.app, device.details.title, device.details.by) = (words, None, None);
            device.details.cover = None;
            device.is_on = Some(true);
            state(device, "on");
        }
        "play" => state(device, "playing"),
        "pause" => state(device, "paused"),
        LATER => Later::change(&mut device.details.later, command),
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
    fn a_plug_is_found_as_the_lamp_on_it() {
        let [lamp, plug] = [1, 2].map(Uuid::from_u128);
        let all = [
            device(json!({ "id": lamp, "name": "Tree", "room": "Hall", "parts": [plug] })),
            device(json!({ "id": plug, "name": "Tree", "room": "Hall", "part_of": lamp })),
        ];
        let find = |ids: &[Uuid]| -> Vec<Uuid> {
            let asked = Asked { kind: Some(DeviceKind::Light), ..Asked::default() };
            find(&all, &Layout::default(), ids, &asked).iter().map(|device| device.id).collect()
        };
        assert_eq!((find(&[]), find(&[plug]), find(&[lamp, plug])), (vec![lamp], vec![lamp], vec![lamp]));
        assert_eq!(full_name(&all[0], &all), "Tree");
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

        let mut tv = device(json!({ "kind": "media", "is_on": false, "state": "off", "details": { "title": "News" } }));
        expect(&mut tv, &Command::to("app", "Netflix"));
        assert_eq!((tv.is_on, tv.details.app.as_deref(), tv.details.title), (Some(true), Some("Netflix"), None));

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
}
