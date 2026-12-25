//! What is worth knowing about the house without looking at every device: that something is wrong, that a door is open,
//! that lamps are on.

use gpui_kit::{Context, SharedString};
use hub_app::words::many;
use hub_client::protocol::house::{Command, Danger, Device, DeviceKind};
use hub_ui::Icon;
use uuid::Uuid;

use crate::{state::House, words};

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
    pub icon: Icon,
    pub words: String,
    /// What it is about.
    pub devices: Vec<Uuid>,
    /// What somebody may want to do about it: what to press, and what every one of the devices does then.
    pub act: Option<(&'static str, Command)>,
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

/// Below this many percent, a battery is about to be empty.
const LOW: f64 = 15.;

/// Most important first. Hidden devices count only when there is danger.
pub fn notes(all: &[Device]) -> Vec<Note> {
    let is = |device: &Device, whats: &[&str]| device.what.as_deref().is_some_and(|what| whats.contains(&what));
    let find = |wanted: &dyn Fn(&Device) -> bool| -> Vec<&Device> {
        all.iter().filter(|device| device.reachable && !device.hidden && wanted(device)).collect()
    };
    let is_on = |device: &Device| device.is_on == Some(true);
    let ids = |devices: &[&Device]| devices.iter().map(|device| device.id).collect();
    let note = |weight, icon, words, devices: &[&Device]| Note {
        weight,
        icon: Icon::Named(icon),
        words,
        devices: ids(devices),
        act: None,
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
        let can = unlocked.iter().all(|device| device.can("lock") && !device.needs_care("lock"));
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
    let low =
        find(&|device| is(device, &["battery"]) && (device.value.is_some_and(|value| value < LOW) || is_on(device)));
    if !low.is_empty() {
        let words = match low.as_slice() {
            [one] => format!("{} is low", in_its_room(one)),
            all => format!("{} are low", many(all.len(), "battery", "batteries")),
        };
        notes.push(note(Weight::Mind, "battery", words, &low));
    }

    let lamps = find(&|device| device.kind == DeviceKind::Light && is_on(device));
    if !lamps.is_empty() {
        let act = lamps.iter().all(|device| device.can("off")).then(|| ("Turn off", Command::new("off")));
        let words = many(lamps.len(), "light on", "lights on");
        notes.push(Note { act, ..note(Weight::Fine, "idea", words, &lamps) });
    }
    let playing = find(&|device| device.kind == DeviceKind::Media && device.state.as_deref() == Some("playing"));
    if !playing.is_empty() {
        let words = match playing.as_slice() {
            [one] => words::how(one),
            all => format!("Playing in {} rooms", all.len()),
        };
        let act = playing.iter().all(|device| device.can("pause")).then(|| ("Pause", Command::new("pause")));
        notes.push(Note { act, ..note(Weight::Fine, "music", words, &playing) });
    }
    let guards = find(&|device| {
        device.kind == DeviceKind::Alarm && device.state.as_deref().is_some_and(|state| state.starts_with("armed"))
    });
    if let [guard, ..] = guards.as_slice() {
        notes.push(note(Weight::Fine, "shield", words::how(guard), &[guard]));
    }
    notes
}

/// How warm it is in a room, or in all of them together. A freezer has a thermometer too, so whatever nobody would live
/// in does not count.
pub fn warmth(devices: &[&Device]) -> Option<(f64, String)> {
    let of = |is_sensor: bool| -> Vec<(f64, &str)> {
        let fits = |device: &&&Device| match device.kind {
            DeviceKind::Sensor => is_sensor && device.what.as_deref() == Some("temperature") && !device.minor,
            DeviceKind::Climate => !is_sensor && device.what.is_none(),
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
fn warmth_inside(all: &[Device]) -> Option<(f64, String)> {
    let mut rooms: Vec<&str> = all.iter().filter_map(|device| device.room.as_deref()).collect();
    rooms.sort_unstable();
    rooms.dedup();
    let of = |room: &str| {
        let here: Vec<&Device> = all.iter().filter(|device| device.room.as_deref() == Some(room)).collect();
        warmth(&here)
    };
    let known: Vec<(f64, String)> = rooms.into_iter().filter_map(of).collect();
    let unit = known.first()?.1.clone();
    let same: Vec<f64> = known.iter().filter(|(_, other)| *other == unit).map(|(value, _)| *value).collect();
    Some((same.iter().sum::<f64>() / same.len() as f64, unit))
}

/// The house in two lines, for Home.
pub struct AtHome {
    pub icon: Icon,
    pub big: SharedString,
    pub small: SharedString,
}

/// Draws a view again whenever something in the house changes.
pub fn follow_house<V: 'static>(cx: &mut Context<V>) {
    let house = House::of(cx);
    cx.observe(&house, |_, _, cx| cx.notify()).detach();
}

/// How warm it is inside, such as `21.5° inside`.
pub fn warm_inside(all: &[Device]) -> Option<String> {
    warmth_inside(all).map(|(value, unit)| format!("{} inside", words::measure(value, Some(&unit))))
}

pub fn in_two_lines(all: &[Device]) -> AtHome {
    let mut notes = notes(all).into_iter();
    let first = notes.next();
    let icon = first.as_ref().map_or(Icon::Named("smart-home"), |note| note.icon);
    let mut said: Vec<String> = first.map(|note| note.words).into_iter().collect();
    // Warmth stands second at most, because it is what people look for.
    said.extend(warm_inside(all));
    said.extend(notes.next().map(|note| note.words));
    let mut said = said.into_iter();
    let big = said.next().unwrap_or_else(|| "All good".into());
    let rest: Vec<String> = said.collect();
    let small = if rest.is_empty() { "Everything is off and closed".into() } else { rest.join(" · ") };
    AtHome { icon, big: big.into(), small: small.into() }
}

#[cfg(test)]
mod tests {
    use hub_ui::region;
    use serde_json::json;

    use super::*;
    use crate::state::tests::device;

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
        ];
        let notes = notes(&all);
        let said: Vec<&str> = notes.iter().map(|note| note.words.as_str()).collect();
        assert_eq!(said, ["Water: Bathroom", "Front door is unlocked", "2 lights on"]);
        assert_eq!(notes[2].act.as_ref().map(|(words, _)| *words), Some("Turn off"));
        let AtHome { big, small, .. } = in_two_lines(&all);
        let inside = if region().counts_in_fahrenheit() { "70.7°" } else { "21.5°" };
        assert_eq!(big.as_ref(), "Water: Bathroom");
        assert_eq!(small.as_ref(), format!("{inside} inside · Front door is unlocked"));
    }

    #[test]
    fn a_quiet_house_says_so() {
        let AtHome { big, small, .. } = in_two_lines(&[device(json!({ "is_on": false }))]);
        assert_eq!((big.as_ref(), small.as_ref()), ("All good", "Everything is off and closed"));
    }
}
