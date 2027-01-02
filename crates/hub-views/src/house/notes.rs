//! What is worth knowing about the house without looking at every device: that something is wrong, that a door is open,
//! that lamps are on.

use std::collections::HashSet;

use hub_protocol::house::{Command, Danger, Device, DeviceKind, Nearby, OWN, is_low, is_offline_with_appliance};
use hub_words::{Region, many};
use jiff::{SignedDuration, Timestamp};
use uuid::Uuid;

use super::words;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Weight {
    /// Smoke, or water where there should be none.
    Danger,
    /// Something is open, or needs somebody.
    Mind,
    Fine,
}

/// One thing to know.
#[derive(Debug, Clone, PartialEq)]
pub struct Note {
    pub weight: Weight,
    /// The name of an icon in `hub-icons`.
    pub icon: &'static str,
    pub words: String,
    /// What it is about.
    pub devices: Vec<Uuid>,
    /// What somebody may want to do about it: what to press, and what every one of the devices does then.
    pub act: Option<(&'static str, Command)>,
    pub opens: Opens,
}

/// Where somebody finds more about it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Opens {
    /// The controls of the devices that it is about.
    Devices,
    /// The new software for them.
    Updates,
    /// The page with everything that the hub is connected with.
    Connections,
    /// Where somebody adds a device.
    Adding,
}

/// Such as `Kitchen window`. Many homes have more than one thing called “Window”.
fn in_its_room(device: &Device) -> String {
    /// What is not a name, and so not written like one after another word.
    const PLAIN: &str =
        "back balcony battery blinds door front garage gate left lock motion right sensor smoke water window";
    let name = &device.name;
    let Some(room) = device.room.as_ref().filter(|room| !name.to_lowercase().contains(&room.to_lowercase())) else {
        return name.clone();
    };
    let small = name.to_lowercase();
    let is_plain = small.split(' ').next().is_some_and(|first| PLAIN.split(' ').any(|word| word == first));
    if is_plain { format!("{room} {small}") } else { format!("{room} · {name}") }
}

/// A device that has been offline for longer than this isn't news. It may be in the cellar until summer.
const OLD_NEWS: SignedDuration = SignedDuration::from_hours(7 * 24);

/// One for each real device, because some have several parts.
fn once_each(mut devices: Vec<&Device>) -> Vec<&Device> {
    let mut known = HashSet::new();
    devices.retain(|device| known.insert(device.whole()));
    devices
}

/// Most important first. Hidden devices count only when there is danger.
pub fn notes(all: &[Device], region: &Region) -> Vec<Note> {
    let is = |device: &Device, whats: &[&str]| device.what.as_deref().is_some_and(|what| whats.contains(&what));
    let find = |wanted: &dyn Fn(&Device) -> bool| -> Vec<&Device> {
        all.iter().filter(|device| device.reachable && !device.hidden && wanted(device)).collect()
    };
    let is_on = |device: &Device| device.is_on == Some(true);
    let ids = |devices: &[&Device]| devices.iter().map(|device| device.id).collect();
    let note = |weight, icon, words, devices: &[&Device]| Note {
        weight,
        icon,
        words,
        devices: ids(devices),
        act: None,
        opens: Opens::Devices,
    };
    let mut notes = Vec::new();

    for device in all {
        let Some(danger) = device.danger() else { continue };
        let icon = match danger {
            Danger::Smoke | Danger::Gas | Danger::CarbonMonoxide => "fire",
            Danger::Water => "water",
            Danger::Alarm => "alarm",
        };
        let place = device.room.as_ref().unwrap_or(&device.name);
        notes.push(note(Weight::Danger, icon, format!("{}: {place}", danger.words()), &[device]));
    }

    let unlocked = find(&|device| device.kind == DeviceKind::Lock && is_on(device));
    if !unlocked.is_empty() {
        let words = match unlocked.as_slice() {
            [one] => format!("{} is unlocked", one.name),
            all => format!("{} are unlocked", many(all.len(), "door", "doors")),
        };
        let can = unlocked.iter().all(|device| device.can("lock") && !device.is_careful("lock"));
        let act = can.then(|| ("Lock", Command::new("lock")));
        notes.push(Note { act, ..note(Weight::Mind, "unlock", words, &unlocked) });
    }
    // Blinds are open all day, and nobody has to know.
    let open = find(&|device| match device.kind {
        DeviceKind::Cover => is_on(device) && is(device, &["garage", "gate", "door"]),
        DeviceKind::Sensor => is_on(device) && is(device, &["door", "window", "opening", "garage_door"]),
        _ => false,
    });
    if !open.is_empty() {
        let words = match open.as_slice() {
            [one] => format!("{} is open", in_its_room(one)),
            all => format!("{} doors and windows are open", all.len()),
        };
        let icon = if open.iter().all(|device| is(device, &["window"])) { "window-pane" } else { "door" };
        notes.push(note(Weight::Mind, icon, words, &open));
    }
    // Some have a battery that is a device of its own, and others say it with everything else.
    let is_empty = |left: Option<f64>| left.is_some_and(is_low);
    let is_own = |device: &Device| !is(device, &["battery"]) && is_empty(device.details.battery);
    let low = find(&|device| is(device, &["battery"]) && (is_empty(device.value) || is_on(device)) || is_own(device));
    let low = once_each(low);
    if !low.is_empty() {
        let words = match low.as_slice() {
            [one] if is_own(one) => format!("{}: battery low", in_its_room(one)),
            [one] => format!("{} is low", in_its_room(one)),
            all => format!("{} are low", many(all.len(), "battery", "batteries")),
        };
        notes.push(note(Weight::Mind, "battery", words, &low));
    }
    // Only those that the hub talks with itself. For the others, see `of_plugins`.
    let is_news = |device: &Device| Timestamp::now().duration_since(device.changed_at) < OLD_NEWS;
    let is_gone = |device: &&Device| {
        !device.reachable && !device.hidden && !device.details.is_updating && !is_offline_with_appliance(device, all)
    };
    let (coming, gone): (Vec<&Device>, Vec<&Device>) =
        all.iter().filter(is_gone).filter(|device| device.plugin == OWN).partition(|device| device.is_connecting());
    let gone = once_each(gone.into_iter().filter(|device| is_news(device)).collect());
    if !gone.is_empty() {
        let words = match gone.as_slice() {
            [one] => format!("{} is offline", in_its_room(one)),
            all => format!("{} are offline", many(all.len(), "device", "devices")),
        };
        notes.push(note(Weight::Mind, "unlink", words, &gone));
    }
    let coming = once_each(coming);
    if !coming.is_empty() {
        let words = match coming.as_slice() {
            [one] => format!("Connecting to {}", one.name),
            all => format!("Connecting to {}", many(all.len(), "device", "devices")),
        };
        notes.push(note(Weight::Fine, "router", words, &coming));
    }

    let lamps = find(&|device| device.kind == DeviceKind::Light && is_on(device) && device.part_of.is_none());
    if !lamps.is_empty() {
        let act = lamps.iter().all(|device| device.can("off")).then(|| ("Turn off", Command::new("off")));
        let words = many(lamps.len(), "light on", "lights on");
        notes.push(Note { act, ..note(Weight::Fine, "idea", words, &lamps) });
    }
    let playing = find(&|device| device.kind == DeviceKind::Media && device.state.as_deref() == Some("playing"));
    if !playing.is_empty() {
        let words = match playing.as_slice() {
            [one] => words::how(one, region),
            all => format!("Playing in {} rooms", all.len()),
        };
        let act = playing.iter().all(|device| device.can("pause")).then(|| ("Pause", Command::new("pause")));
        notes.push(Note { act, ..note(Weight::Fine, "music", words, &playing) });
    }
    let guards = find(&|device| {
        device.kind == DeviceKind::Alarm && device.state.as_deref().is_some_and(|state| state.starts_with("armed"))
    });
    if let [guard, ..] = guards.as_slice() {
        notes.push(note(Weight::Fine, "shield", words::how(guard, region), &[guard]));
    }
    let new = all.iter().filter(|device| device.details.update.is_some() && !device.hidden);
    let new = once_each(new.collect());
    if !new.is_empty() {
        let words = match new.as_slice() {
            [one] => format!("Update available for {}", one.name),
            all => format!("{} available", many(all.len(), "device update", "device updates")),
        };
        notes.push(Note { opens: Opens::Updates, ..note(Weight::Fine, "download", words, &new) });
    }
    notes
}

/// A TV or speaker that somebody could add, unless they have said no to it.
pub fn note_of_nearby(nearby: &[Nearby]) -> Option<Note> {
    let new: Vec<&Nearby> = nearby.iter().filter(|found| !found.dismissed).collect();
    let words = match new.as_slice() {
        [] => return None,
        [one] => format!("New in your network: {}", one.name),
        all => format!("{} in your network", many(all.len(), "new device", "new devices")),
    };
    let icon = if new.iter().any(|found| found.is_tv) { "tv" } else { "speaker" };
    Some(Note { weight: Weight::Fine, icon, words, devices: Vec::new(), act: None, opens: Opens::Adding })
}

/// How warm it is in a room, or in all of them together. A freezer has a thermometer too, so whatever nobody would live
/// in does not count.
pub fn warmth(devices: &[&Device]) -> Option<(f64, String)> {
    let of = |is_sensor: bool| -> Vec<(f64, &str)> {
        let fits = |device: &&&Device| match device.kind {
            DeviceKind::Sensor => is_sensor && device.measures_warmth() && !device.minor,
            DeviceKind::Climate => !is_sensor && device.what.is_none() && !device.minor,
            _ => false,
        };
        let shown = devices.iter().filter(|device| device.reachable && !device.hidden).filter(fits);
        shown
            .filter_map(|device| Some((device.value?, device.unit.as_deref().unwrap_or("°C"))))
            .filter(|(value, unit)| if *unit == "°F" { 40. ..105. } else { 5. ..40. }.contains(value))
            .collect()
    };
    // A thermometer knows better than a heater, which is warmer than the room.
    let known = Some(of(true)).filter(|known| !known.is_empty()).unwrap_or_else(|| of(false));
    let unit = known.first()?.1;
    let same: Vec<f64> = known.iter().filter(|(_, other)| *other == unit).map(|(value, _)| *value).collect();
    Some((same.iter().sum::<f64>() / same.len() as f64, unit.to_owned()))
}

/// How warm it is inside: every room counts once, however many thermometers it has. What is in no room may be outside.
pub fn warmth_inside(all: &[Device]) -> Option<(f64, String)> {
    // Two rooms can have the same name.
    let room_of = |device: &Device| device.room.clone().map(|name| (name, device.room_id));
    let mut rooms: Vec<_> = all.iter().filter_map(room_of).collect();
    rooms.sort_unstable();
    rooms.dedup();
    let of = |room| {
        let here: Vec<&Device> = all.iter().filter(|device| room_of(device).as_ref() == Some(&room)).collect();
        warmth(&here)
    };
    let known: Vec<(f64, String)> = rooms.into_iter().filter_map(of).collect();
    let unit = known.first()?.1.clone();
    let same: Vec<f64> = known.iter().filter(|(_, other)| *other == unit).map(|(value, _)| *value).collect();
    Some((same.iter().sum::<f64>() / same.len() as f64, unit))
}

/// The house in a few words, for Home.
pub struct AtHome {
    /// The name of an icon in `hub-icons`.
    pub icon: &'static str,
    /// How warm it is inside, such as `21.5°`.
    pub warmth: Option<String>,
    /// The one or two things to know, each on a line.
    pub words: String,
    pub is_danger: bool,
}

pub fn at_home(all: &[Device], region: &Region) -> AtHome {
    let notes = notes(all, region);
    let first = notes.first();
    let said: Vec<&str> = notes.iter().take(2).map(|note| note.words.as_str()).collect();
    AtHome {
        icon: first.map_or("smart-home", |note| note.icon),
        warmth: warmth_inside(all).map(|(value, unit)| words::measure(value, Some(&unit), region)),
        words: if said.is_empty() { "Everything is off and closed".into() } else { said.join("\n") },
        is_danger: first.is_some_and(|note| note.weight == Weight::Danger),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::tests::device;
    use super::*;

    #[test]
    fn what_is_new_in_the_network_is_suggested_until_somebody_says_no() {
        let found = |name: &str, is_tv: bool, dismissed: bool| -> Nearby {
            serde_json::from_value(json!({
                "id": name, "name": name, "maker": "", "model": "", "is_tv": is_tv, "dismissed": dismissed,
            }))
            .unwrap()
        };
        let said = |all: &[Nearby]| note_of_nearby(all).map(|note| (note.icon, note.words));
        let (tv, speaker) = (found("Living room TV", true, false), found("Kitchen", false, false));
        assert_eq!(said(&[]), None);
        assert_eq!(said(&[speaker.clone()]), Some(("speaker", "New in your network: Kitchen".into())));
        assert_eq!(said(&[tv, speaker.clone()]), Some(("tv", "2 new devices in your network".into())));
        assert_eq!(said(&[found("Bedroom", true, true), speaker.clone()]), said(&[speaker]));
        assert_eq!(said(&[found("Bedroom", true, true)]), None);
    }

    #[test]
    fn what_matters_comes_first() {
        let all = [
            device(json!({ "is_on": true, "can": ["on", "off"] })),
            device(json!({ "is_on": true, "can": ["on", "off"] })),
            device(json!({ "is_on": true, "hidden": true })),
            device(json!({ "kind": "lock", "name": "Front door", "is_on": true, "can": ["lock"] })),
            device(json!({ "kind": "cover", "name": "Blinds", "is_on": true })),
            device(json!({ "kind": "sensor", "what": "moisture", "room": "Bathroom", "is_on": true })),
            device(json!({ "kind": "sensor", "what": "temperature", "room": "Kitchen", "value": 21, "unit": "°C" })),
            device(json!({ "kind": "sensor", "what": "temperature", "room": "Hall", "value": 22, "unit": "°C" })),
            device(json!({ "kind": "sensor", "what": "temperature", "room": "Kitchen", "value": -18, "unit": "°C" })),
            device(json!({ "kind": "sensor", "what": "temperature", "room": "Hall", "value": 9, "unit": "°C",
                "details": { "is_outside": true } })),
        ];
        let region = Region::from_locale("nb-NO");
        let notes = notes(&all, &region);
        let said: Vec<&str> = notes.iter().map(|note| note.words.as_str()).collect();
        assert_eq!(said, ["Water: Bathroom", "Front door is unlocked", "2 lights on"]);
        assert_eq!(notes[2].act.as_ref().map(|(words, _)| *words), Some("Turn off"));
        let AtHome { warmth, words, is_danger, .. } = at_home(&all, &region);
        assert_eq!(warmth.as_deref(), Some("21.5°"));
        assert_eq!(at_home(&all, &Region::from_locale("en-US")).warmth.as_deref(), Some("70.7°"));
        assert_eq!((words.as_str(), is_danger), ("Water: Bathroom\nFront door is unlocked", true));
    }

    #[test]
    fn it_says_what_needs_somebody() {
        let inside = uuid::Uuid::from_u128(1);
        let part = |name: &str, more: serde_json::Value| {
            let mut about = json!({ "name": name, "changed_at": Timestamp::now(), "plugin": OWN });
            about.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            device(about)
        };
        let low = json!({ "details": { "battery": 9, "inside": inside } });
        let soon = Timestamp::now() + SignedDuration::from_mins(1);
        let all = [
            part("Weather station", low.clone()),
            part("Weather station humidity", low),
            part("Plug", json!({ "reachable": false, "details": { "inside": uuid::Uuid::from_u128(2) } })),
            part("Lamp of a plugin", json!({ "reachable": false, "plugin": uuid::Uuid::from_u128(4) })),
            part(
                "New lamp",
                json!({ "reachable": false, "details": { "inside": uuid::Uuid::from_u128(5), "connecting_until": soon } }),
            ),
            part(
                "Fan heater",
                json!({ "reachable": false, "changed_at": "2026-06-01T00:00:00Z", "details": { "inside": uuid::Uuid::from_u128(3) } }),
            ),
        ];
        let notes = notes(&all, &Region::from_locale("nb-NO"));
        let said: Vec<&str> = notes.iter().map(|note| note.words.as_str()).collect();
        assert_eq!(said, ["Weather station: battery low", "Plug is offline", "Connecting to New lamp"]);
    }

    #[test]
    fn a_quiet_house_says_so() {
        let AtHome { warmth, words, .. } = at_home(&[device(json!({ "is_on": false }))], &Region::from_locale("nb-NO"));
        assert_eq!((warmth, words.as_str()), (None, "Everything is off and closed"));
    }
}
