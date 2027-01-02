//! How a device is, for people.

use hub_protocol::house::{Command, Device, DeviceKind, PRESS};
use hub_words::{Region, capital, count};

use super::Type;

/// The name of its icon in `hub-icons`. Plugins say what it is, so there may be none with that name.
pub fn icon(device: &Device) -> &str {
    if let Some(one) = Type::of(device.kind, device.what.as_deref()) {
        return one.icon;
    }
    let what = device.what.as_deref().unwrap_or_default();
    match (device.kind, what) {
        (DeviceKind::Light, _) => "idea",
        (DeviceKind::Switch, "siren") => "alarm",
        (DeviceKind::Switch, _) => "plug",
        (DeviceKind::Climate, "water") => "bath",
        (DeviceKind::Climate, "humidifier" | "dehumidifier") => "water",
        (DeviceKind::Climate, _) => "thermostat",
        (DeviceKind::Cover, "garage" | "gate") => "garage",
        (DeviceKind::Cover, "door") => "door",
        (DeviceKind::Cover, _) => "blinds",
        (DeviceKind::Lock, _) if device.is_on == Some(true) => "unlock",
        (DeviceKind::Lock, _) => "lock",
        (DeviceKind::Alarm, _) => "shield",
        (DeviceKind::Media, "tv") => "tv",
        (DeviceKind::Media, _) => "speaker",
        (DeviceKind::Fan, _) => "fan",
        (DeviceKind::Vacuum, _) => "robot",
        (DeviceKind::Mower, _) => "plant",
        (DeviceKind::Valve, _) => "water",
        (DeviceKind::Scene, _) => "palette",
        (DeviceKind::Setting, "fan_speed") => "fan",
        (DeviceKind::Setting, "vertical_airflow" | "horizontal_airflow") => "wind",
        (DeviceKind::Setting, _) => "adjust",
        (_, "temperature" | "heat" | "cold") => "temperature",
        (_, "humidity" | "moisture" | "water" | "precipitation") => "water",
        (_, "power" | "energy" | "current" | "voltage") => "energy",
        (_, "battery") => "battery",
        (_, "door" | "opening" | "garage_door") => "door",
        (_, "window") => "window-pane",
        (_, "lock") => "lock",
        (_, "motion" | "occupancy" | "presence" | "vibration") => "motion",
        (_, "smoke" | "gas" | "carbon_monoxide") => "fire",
        (_, "carbon_dioxide" | "pm25" | "pm10" | "aqi" | "wind_speed") => "wind",
        (_, "illuminance" | "light") => "sun",
        (_, "sound") => "volume",
        (_, "monetary") => "coins",
        (_, "problem" | "safety" | "tamper") => "warning",
        (_, "connectivity" | "signal_strength") => "router",
        (_, "button") => "record",
        (_, "") => "chip",
        // Many of them have the name of an icon.
        (_, what) => what,
    }
}

/// A number with its unit, such as `21.4°`, `45%` or `1,230 W`.
pub fn measure(value: f64, unit: Option<&str>, region: &Region) -> String {
    let unit = unit.unwrap_or_default();
    if unit == "°C" && region.counts_in_fahrenheit() {
        return measure(value * 1.8 + 32., Some("°F"), region);
    }
    let digits = if value.abs() >= 100. { 0 } else { 1 };
    let number = format!("{:.digits$}", value.abs());
    let (whole, rest) = number.split_once('.').unwrap_or((&number, "0"));
    let mut text =
        if value < 0. && !number.trim_matches(['0', '.']).is_empty() { "−".to_owned() } else { String::new() };
    text += &count(whole.parse().unwrap_or_default());
    if rest != "0" {
        text = format!("{text}.{rest}");
    }
    match unit {
        "" => text,
        "°C" | "°F" | "°" => format!("{text}°"),
        "%" => format!("{text}%"),
        unit => format!("{text} {unit}"),
    }
}

/// `armed_away` as `Armed away`.
pub fn plain(word: &str) -> String {
    // Names that somebody gave stay the way they are.
    let is_code = word.chars().all(|it| it.is_ascii_lowercase() || it.is_ascii_digit() || it == '_');
    if is_code { capital(&word.replace('_', " ")) } else { capital(word) }
}

/// Whether a heater or something like it does something right now, and does not only wait for a reason to.
pub fn is_busy(device: &Device) -> bool {
    let state = device.state.as_deref().unwrap_or_default();
    device.is_on == Some(true) && !matches!(state, "idle" | "heat" | "cool" | "auto" | "heat_cool")
}

/// What it is doing or measures, in as few words as possible.
pub fn how(device: &Device, region: &Region) -> String {
    if device.details.is_updating {
        return "Updating".into();
    }
    if device.parts.as_ref().is_some_and(Vec::is_empty) {
        return "Not connected".into();
    }
    if !device.reachable {
        return if device.is_connecting() { "Connecting" } else { "Offline" }.into();
    }
    let unit = device.unit.as_deref();
    let state = || device.state.as_deref().map(plain).unwrap_or_default();
    let value = device.value.map(|value| measure(value, unit, region));
    let target = device.target.map(|target| measure(target, unit, region));
    let level = device.level.map(|level| format!("{}%", level.round()));
    let is_on = device.is_on == Some(true);
    match device.kind {
        DeviceKind::Light | DeviceKind::Fan if is_on => level.unwrap_or_else(|| "On".into()),
        DeviceKind::Climate => match (value, target) {
            (value, _) if !is_on => value.map_or_else(|| "Off".into(), |value| format!("Off, {value} now")),
            // The number to set stands beside it.
            (Some(value), Some(_)) => match device.state.as_deref() {
                Some("heating" | "cooling" | "drying") => format!("{}, {value} now", state()),
                _ => format!("{value} now"),
            },
            (value, target) => value.or(target).unwrap_or_else(state),
        },
        DeviceKind::Cover | DeviceKind::Valve => match (device.state.as_deref(), device.level) {
            (Some("open") | None, Some(share)) if share < 99.5 && share > 0. => format!("{}% open", share.round()),
            _ => state(),
        },
        // What can be done without permission is more important.
        DeviceKind::Media if device.details.needs_permission && device.details.plays.is_empty() => {
            "Waiting for permission".into()
        }
        DeviceKind::Media => match (&device.details.title, &device.details.by, device.state.as_deref()) {
            (_, _, Some("off" | "standby" | "idle") | None) => state(),
            (Some(title), Some(by), _) => format!("{title}, {by}"),
            (Some(title), None, _) => title.clone(),
            (None, Some(by), _) => by.clone(),
            (None, None, _) => device.details.app.clone().or(device.mode.clone()).unwrap_or_else(state),
        },
        DeviceKind::Setting => device.mode.as_deref().map(plain).or(target).unwrap_or_else(state),
        DeviceKind::Scene => String::new(),
        DeviceKind::Sensor if device.what.as_deref() == Some("signal_strength") && unit == Some("dBm") => {
            let exactly = value.unwrap_or_default();
            device.value.map_or_else(state, |signal| format!("{} ({exactly})", signal_in_words(signal)))
        }
        // A button has nothing to say until somebody presses it.
        _ => value
            .or(Some(state()).filter(|state| !state.is_empty()))
            .unwrap_or_else(|| device.what.as_deref().map(plain).unwrap_or_default()),
    }
}

/// How well a device hears the Wi-Fi, which hardly anybody can tell from the number in dBm.
fn signal_in_words(signal: f64) -> &'static str {
    match signal {
        -60.0.. => "Good",
        -72.0.. => "Fair",
        _ => "Weak",
    }
}

/// Whether there is only its name to show, as with a button that nobody has pressed yet.
pub fn says_nothing(device: &Device) -> bool {
    let has_state = device.state.as_deref().is_some_and(|state| !state.is_empty());
    let is_plain = matches!(device.kind, DeviceKind::Other | DeviceKind::Sensor);
    is_plain && device.reachable && !device.details.is_updating && device.value.is_none() && !has_state
}

/// The same beside the number that somebody can set. For a setting, that says all of it.
pub fn how_beside(device: &Device, region: &Region) -> String {
    match device.kind {
        DeviceKind::Setting if device.reachable && (device.target.is_some() || device.can("mode")) => String::new(),
        _ => how(device, region),
    }
}

/// What to ask before a command that has to be on purpose, and what to press then.
pub fn question(device: &Device, command: &Command) -> (String, &'static str) {
    let name = &device.name;
    match command.does() {
        "unlock" => (format!("Unlock {name}?"), "Unlock"),
        "open" => (format!("Open {name}?"), "Open"),
        "level" => (format!("Move {name}?"), "Move"),
        "disarm" => (format!("Disarm {name}?"), "Disarm"),
        "on" => (format!("Turn on {name}?"), "Turn on"),
        "off" => (format!("Turn off {name}?"), "Turn off"),
        _ => (format!("Use {name}?"), "Continue"),
    }
}

/// Whether it couldn't go on with anything. A Chromecast only plays what an app sends to it. Plugins use the same word for
/// players that may well go on.
pub fn has_nothing_to_play(device: &Device) -> bool {
    device.kind == DeviceKind::Media && device.details.inside.is_some() && device.state.as_deref() == Some("idle")
}

/// What a click on it does. None for what has to be looked at first, or cannot do anything.
pub fn by_click(device: &Device) -> Option<Command> {
    let is_on = device.is_on == Some(true);
    let state = device.state.as_deref().unwrap_or_default();
    let first = |names: &[&str]| names.iter().find(|name| device.can(name)).map(|name| Command::new(name));
    match device.kind {
        DeviceKind::Climate | DeviceKind::Alarm | DeviceKind::Setting => None,
        // Whoever clicks on a TV is looking for its remote control.
        DeviceKind::Media if device.can(PRESS) || has_nothing_to_play(device) => None,
        DeviceKind::Lock => first(if is_on { &["lock"] } else { &["unlock"] }),
        DeviceKind::Cover | DeviceKind::Valve => match state {
            "opening" | "closing" if device.can("stop") => first(&["stop"]),
            _ => first(if is_on { &["close"] } else { &["open"] }),
        },
        DeviceKind::Media if state == "playing" => first(&["pause", "off"]),
        DeviceKind::Media if state == "off" => first(&["on", "play"]),
        DeviceKind::Media => first(&["play", "on"]),
        DeviceKind::Vacuum | DeviceKind::Mower => first(if is_on { &["dock", "pause"] } else { &["start"] }),
        DeviceKind::Scene => first(&["run", "on"]),
        _ => first(if is_on { &["off"] } else { &["on", "run"] }),
    }
}

/// What a level of it means.
pub fn level(kind: DeviceKind) -> &'static str {
    match kind {
        DeviceKind::Light => "Brightness",
        DeviceKind::Cover | DeviceKind::Valve => "Position",
        DeviceKind::Media => "Volume",
        DeviceKind::Fan => "Speed",
        _ => "Level",
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::tests::device;
    use super::*;

    #[test]
    fn a_signal_is_said_in_words() {
        let of = |value: i32| {
            let signal = json!({ "kind": "sensor", "what": "signal_strength", "value": value, "unit": "dBm" });
            how(&device(signal), &Region::from_locale("nb-NO"))
        };
        assert_eq!([of(-58), of(-70), of(-80)], ["Good (−58 dBm)", "Fair (−70 dBm)", "Weak (−80 dBm)"]);
    }

    #[test]
    fn numbers_are_short() {
        let of = |value, unit| measure(value, Some(unit), &Region::from_locale("nb-NO"));
        assert_eq!(
            (of(45., "%"), of(1234.4, "W"), of(3.26, "kWh")),
            ("45%".into(), "1,234 W".into(), "3.3 kWh".into())
        );
        assert_eq!((of(-0.04, "V"), of(-7.5, "°F"), of(21., "°")), ("0 V".into(), "−7.5°".into(), "21°".into()));
        assert_eq!(measure(7., None, &Region::from_locale("nb-NO")), "7");
    }

    #[test]
    fn they_say_how_they_are() {
        let of = |more| how(&device(more), &Region::from_locale("nb-NO"));
        assert_eq!(of(json!({ "is_on": true, "level": 39.6 })), "40%");
        assert_eq!(of(json!({ "is_on": false, "state": "off" })), "Off");
        assert_eq!(of(json!({ "kind": "cover", "is_on": true, "state": "open", "level": 30 })), "30% open");
        assert_eq!(of(json!({ "kind": "alarm", "state": "armed_away" })), "Armed away");
        assert_eq!(of(json!({ "kind": "setting", "mode": "LAVA Lamp" })), "LAVA Lamp");
        assert_eq!(of(json!({ "kind": "sensor", "state": "clear" })), "Clear");
        assert_eq!(of(json!({ "reachable": false, "state": "on" })), "Offline");
        let tv = |more: serde_json::Value| of(json!({ "kind": "media", "what": "tv", "state": "on", "details": more }));
        assert_eq!(tv(json!({ "app": "Netflix" })), "Netflix");
        assert_eq!(tv(json!({ "app": "Netflix", "title": "Example", "by": "Someone" })), "Example, Someone");
        assert_eq!((tv(json!({})), tv(json!({ "needs_permission": true }))), ("On".into(), "Waiting for permission".into()));
        assert_eq!(tv(json!({ "needs_permission": true, "plays": ["video"], "app": "Netflix" })), "Netflix");
    }

    #[test]
    fn a_click_does_what_people_expect() {
        let of = |more| by_click(&device(more)).map(|command| command.name);
        assert_eq!(of(json!({ "can": ["on", "off"], "is_on": true })).as_deref(), Some("off"));
        assert_eq!(of(json!({ "kind": "lock", "can": ["lock", "unlock"], "is_on": false })).as_deref(), Some("unlock"));
        let moving = json!({ "kind": "cover", "state": "opening", "can": ["open", "close", "stop"] });
        assert_eq!(of(moving).as_deref(), Some("stop"));
        assert_eq!(of(json!({ "kind": "climate", "can": ["target", "off"], "is_on": true })), None);
        assert_eq!(of(json!({ "kind": "sensor" })), None);
        let speaker = |state: &str| json!({ "kind": "media", "state": state, "can": ["play"], "details": { "inside": uuid::Uuid::nil() } });
        assert_eq!((of(speaker("paused")).as_deref(), of(speaker("idle"))), (Some("play"), None));
    }
}
