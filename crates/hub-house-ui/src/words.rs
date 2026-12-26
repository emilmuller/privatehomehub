//! How a device is, for people.

use gpui_kit::{Hsla, rgb};
use hub_app::words::capital;
use hub_client::protocol::house::{Command, Device, DeviceKind};
use hub_colors::Hue;
use hub_ui::{Icon, Style, region};

/// What it looks like. Plugins say what it is, and anything nobody has drawn looks like its kind.
pub fn icon(device: &Device) -> Icon {
    let what = device.what.as_deref().unwrap_or_default();
    let name = match (device.kind, what) {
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
        (_, "connectivity") => "router",
        // Many of them have the name of an icon.
        (_, what) => return Icon::named(what).unwrap_or(Icon::Info),
    };
    Icon::Named(name)
}

/// A number with its unit, such as `21.4°`, `45%` or `1,230 W`.
pub fn measure(value: f64, unit: Option<&str>) -> String {
    let unit = unit.unwrap_or_default();
    if unit == "°C" && region().counts_in_fahrenheit() {
        return measure(value * 1.8 + 32., Some("°F"));
    }
    let digits = if value.abs() >= 100. { 0 } else { 1 };
    let number = format!("{:.digits$}", value.abs());
    let (whole, rest) = number.split_once('.').unwrap_or((&number, "0"));
    let mut text =
        if value < 0. && !number.trim_matches(['0', '.']).is_empty() { "−".to_owned() } else { String::new() };
    text += &hub_app::words::count(whole.parse().unwrap_or_default());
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
pub fn how(device: &Device) -> String {
    if !device.reachable {
        return "Offline".into();
    }
    let unit = device.unit.as_deref();
    let state = || device.state.as_deref().map(plain).unwrap_or_default();
    let value = device.value.map(|value| measure(value, unit));
    let target = device.target.map(|target| measure(target, unit));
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
        DeviceKind::Media => match (&device.details.title, &device.details.by, device.state.as_deref()) {
            (_, _, Some("off" | "standby" | "idle") | None) => state(),
            (Some(title), Some(by), _) => format!("{title}, {by}"),
            (Some(title), None, _) => title.clone(),
            (None, Some(by), _) => by.clone(),
            _ => state(),
        },
        DeviceKind::Setting => device.mode.as_deref().map(plain).or(target).unwrap_or_else(state),
        DeviceKind::Scene => String::new(),
        _ => value.unwrap_or_else(state),
    }
}

/// What to ask before a command that has to be on purpose, and what to press then.
pub fn question(device: &Device, command: &Command) -> (String, &'static str) {
    let name = &device.name;
    match command.name.as_str() {
        "unlock" => (format!("Unlock {name}?"), "Unlock"),
        "open" => (format!("Open {name}?"), "Open"),
        "level" => (format!("Move {name}?"), "Move"),
        "disarm" => (format!("Disarm {name}?"), "Disarm"),
        "on" => (format!("Turn on {name}?"), "Turn on"),
        "off" => (format!("Turn off {name}?"), "Turn off"),
        _ => (format!("Use {name}?"), "Continue"),
    }
}

/// What a click on it does. None for what has to be looked at first, or cannot do anything.
pub fn by_click(device: &Device) -> Option<Command> {
    let is_on = device.is_on == Some(true);
    let state = device.state.as_deref().unwrap_or_default();
    let first = |names: &[&str]| names.iter().find(|name| device.can(name)).map(|name| Command::new(name));
    match device.kind {
        DeviceKind::Climate | DeviceKind::Alarm | DeviceKind::Setting => None,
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

/// The color of the light that a lamp gives. Warm white if it does not say.
pub fn glow(device: &Device) -> Hsla {
    let details = &device.details;
    let named = details.color.as_deref().and_then(|color| u32::from_str_radix(color.trim_start_matches('#'), 16).ok());
    if let Some(color) = named {
        let mut color: Hsla = rgb(color).into();
        // A lamp shines, however dark its color is.
        color.l = color.l.max(0.6);
        return color;
    }
    white_of(details.warmth.unwrap_or(2700.))
}

/// About what white looks like at this many kelvin, a little stronger than it really is.
pub fn white_of(kelvin: f64) -> Hsla {
    const KNOWN: [(f64, [f32; 3]); 5] = [
        (2000., [255., 157., 63.]),
        (2700., [255., 183., 98.]),
        (4000., [255., 219., 166.]),
        (5200., [250., 240., 228.]),
        (6500., [214., 230., 255.]),
    ];
    let kelvin = kelvin.clamp(KNOWN[0].0, KNOWN[KNOWN.len() - 1].0);
    let next = KNOWN.iter().position(|(at, _)| *at >= kelvin).unwrap_or(0).max(1);
    let ((from, a), (to, b)) = (KNOWN[next - 1], KNOWN[next]);
    let t = ((kelvin - from) / (to - from)) as f32;
    let [r, g, b] = [0, 1, 2].map(|part| (a[part] + (b[part] - a[part]) * t) / 255.);
    gpui_kit::Rgba { r, g, b, a: 1. }.into()
}

pub fn warm() -> Hsla {
    rgb(Hue::Orange.fill(false)).into()
}

pub fn cool() -> Hsla {
    rgb(Hue::Blue.fill(true)).into()
}

/// What something that is on shines in. Lamps and heaters have a color of their own, and all others that of the app.
pub fn tint(device: &Device, style: &Style) -> Hsla {
    let c = &style.colors;
    match (device.kind, device.state.as_deref()) {
        (DeviceKind::Light, _) => glow(device),
        (DeviceKind::Climate, Some("heating" | "preheating")) => warm(),
        (DeviceKind::Climate, Some("cooling")) => cool(),
        (DeviceKind::Climate, _) => match device.mode.as_deref() {
            Some("heat") => warm(),
            Some("cool") => cool(),
            _ => c.accent,
        },
        (DeviceKind::Alarm, Some("triggered")) => c.critical,
        // An open door is something to know about.
        (DeviceKind::Lock, _) => c.waiting,
        (DeviceKind::Cover, _) if device.needs_care("open") => c.waiting,
        _ => c.accent,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::state::tests::device;

    #[test]
    fn numbers_are_short() {
        let of = |value, unit| measure(value, Some(unit));
        assert_eq!(
            (of(45., "%"), of(1234.4, "W"), of(3.26, "kWh")),
            ("45%".into(), "1,234 W".into(), "3.3 kWh".into())
        );
        assert_eq!((of(-0.04, "V"), of(-7.5, "°F"), of(21., "°")), ("0 V".into(), "−7.5°".into(), "21°".into()));
        assert_eq!(measure(7., None), "7");
    }

    #[test]
    fn they_say_how_they_are() {
        let of = |more| how(&device(more));
        assert_eq!(of(json!({ "is_on": true, "level": 39.6 })), "40%");
        assert_eq!(of(json!({ "is_on": false, "state": "off" })), "Off");
        assert_eq!(of(json!({ "kind": "cover", "is_on": true, "state": "open", "level": 30 })), "30% open");
        assert_eq!(of(json!({ "kind": "alarm", "state": "armed_away" })), "Armed away");
        assert_eq!(of(json!({ "kind": "setting", "mode": "LAVA Lamp" })), "LAVA Lamp");
        assert_eq!(of(json!({ "kind": "sensor", "state": "clear" })), "Clear");
        assert_eq!(of(json!({ "reachable": false, "state": "on" })), "Offline");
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
    }

    #[test]
    fn white_goes_from_warm_to_cold() {
        let (candle, day) = (white_of(1800.).to_rgb(), white_of(6500.).to_rgb());
        assert!(candle.r > candle.b + 0.5 && day.b > day.r);
    }
}
