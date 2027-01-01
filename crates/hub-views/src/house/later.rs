//! What is going to happen with a device, and what somebody can plan for it.

use hub_protocol::house::{Command, Device, DeviceKind, LATER, Later, Pace};
use hub_words::Region;
use jiff::Timestamp;

use super::{level, measure, plain};

/// The difference that nobody feels.
const CLOSE: f64 = 0.3;

/// What a device becomes or does, such as `21°`, `Turn on` or `Open`.
pub fn becomes(device: &Device, command: &Command, region: &Region) -> String {
    let number = command.to.as_f64();
    match (&*command.name, number, command.to.as_str()) {
        ("target", Some(target), _) => measure(target, device.unit.as_deref(), region),
        ("level", Some(share), _) => format!("{} {}%", level(device.kind), share.round()),
        ("warmth", Some(kelvin), _) => format!("Color temperature {} K", hub_words::count(kelvin.round() as u64)),
        ("color", ..) => "Color".into(),
        ("mode", _, Some(mode)) => plain(mode),
        (name, ..) => deed(name),
    }
}

/// What people call a command that takes nothing.
fn deed(name: &str) -> String {
    match name {
        "on" => "Turn on".into(),
        "off" => "Turn off".into(),
        "dock" => "Return to dock".into(),
        name => plain(name),
    }
}

/// What to know about something that is going to happen, such as `Heating starts at 05:10`. `name` is that of the automation,
/// if this person may know it, and `time` writes a moment.
pub fn about(
    device: &Device,
    later: &Later,
    name: Option<&str>,
    now: Timestamp,
    time: impl Fn(Timestamp) -> String,
) -> Option<String> {
    let is_cooled = device.details.pace.as_ref().is_some_and(|pace| pace.work == "cool");
    let work = if is_cooled { "Cooling" } else { "Heating" };
    let starts = later.starts.map(|starts| match starts > now {
        true => format!("{work} starts {}", time(starts)),
        false => format!("{work} has started"),
    });
    let by = (!later.is_planned).then(|| match name {
        Some(name) => format!("Set by the automation “{name}”"),
        None => "Set by an automation".into(),
    });
    let words: Vec<String> = [by, starts].into_iter().flatten().collect();
    (!words.is_empty()).then(|| words.join(" · "))
}

/// A difference of so many °C, such as `1.4°`.
fn difference(celsius: f64, region: &Region) -> String {
    let number = if region.counts_in_fahrenheit() { celsius * 1.8 } else { celsius };
    measure(number, Some("°"), region)
}

/// How fast a room gets warm, and how the hub knows.
pub fn warming(pace: &Pace, region: &Region) -> String {
    let way = if pace.work == "cool" { "colder" } else { "warmer" };
    let how = match pace.is_learned {
        true => "The hub has learned this from the history of the room.",
        false => "This is an estimate. The hub learns the real value over the first days.",
    };
    format!("About {} {way} per hour in this weather. {how}", difference(pace.per_hour, region))
}

/// If a room won't get as warm as somebody wants, now or later.
pub fn out_of_reach(device: &Device, region: &Region) -> Option<String> {
    let pace = device.details.pace.as_ref()?;
    let most = pace.most?;
    let later = device.details.later.iter().filter(|later| later.command.name == "target");
    let wanted = later.filter_map(|later| later.command.to.as_f64()).chain(device.target);
    let end = measure(most, Some("°C"), region);
    if pace.work == "cool" {
        let coldest = wanted.fold(f64::MAX, f64::min);
        return (coldest + CLOSE < most)
            .then(|| format!("In this weather, the room won't get colder than about {end}."));
    }
    let warmest = wanted.fold(f64::MIN, f64::max);
    (warmest > most + CLOSE).then(|| format!("In this weather, the room won't get warmer than about {end}."))
}

/// Something that can be planned for a device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Plannable {
    /// One of its modes.
    Mode,
    /// A number, such as a temperature.
    Target,
    /// From 0 to 100%.
    Level,
    /// A command that takes nothing, such as `on`.
    Plain(&'static str),
}

impl Plannable {
    /// What people call it in a list.
    pub fn name(self, device: &Device) -> String {
        match (self, device.kind) {
            (Self::Mode, DeviceKind::Setting) => "Set option".into(),
            (Self::Mode, DeviceKind::Media) => "Set source".into(),
            (Self::Mode, _) => "Set mode".into(),
            (Self::Target, DeviceKind::Climate) => "Set temperature".into(),
            (Self::Target, _) => "Set value".into(),
            (Self::Level, kind) => format!("Set {}", level(kind).to_lowercase()),
            (Self::Plain(name), _) => deed(name),
        }
    }
}

/// What can be planned for a device, the most likely first: what it isn't doing already.
pub fn plannable(device: &Device) -> Vec<Plannable> {
    const PLAIN: [&str; 12] =
        ["on", "off", "open", "close", "lock", "unlock", "start", "dock", "run", "play", "pause", "disarm"];
    if !device.can(LATER) {
        return Vec::new();
    }
    let is_on = device.is_on == Some(true);
    let mut plain: Vec<&str> = PLAIN.into_iter().filter(|name| device.can(name)).collect();
    plain.sort_by_key(|name| match *name {
        "on" | "open" | "unlock" | "start" | "play" => is_on,
        "off" | "close" | "lock" | "dock" | "pause" => !is_on,
        _ => false,
    });
    let target = (device.can("target") && device.target.is_some()).then_some(Plannable::Target);
    let mode = (device.can("mode") && !device.details.modes.is_empty()).then_some(Plannable::Mode);
    let level = device.can("level").then_some(Plannable::Level);
    let plain = plain.into_iter().map(Plannable::Plain);
    match device.kind {
        DeviceKind::Climate | DeviceKind::Setting => target.into_iter().chain(mode).chain(level).chain(plain).collect(),
        _ => plain.chain(level).chain(target).chain(mode).collect(),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::tests::device;
    use super::*;

    fn region() -> Region {
        Region::from_locale("nb-NO")
    }

    fn at(hour: i64) -> Timestamp {
        Timestamp::from_second(hour * 3600).unwrap()
    }

    #[test]
    fn what_comes_says_why_it_starts_before() {
        let mut room = device(json!({ "kind": "climate", "unit": "°C", "target": 17, "can": ["target", "later"] }));
        let plan = |is_planned, starts| Later { is_planned, starts, ..Later::new(at(6), Command::to("target", 21)) };
        let time = |at: Timestamp| format!("at {at:.0}");
        let about = |room: &Device, later: &Later| about(room, later, None, at(4), time);
        assert_eq!(becomes(&room, &plan(true, None).command, &region()), "21°");
        assert_eq!(about(&room, &plan(true, None)), None);
        let words = "Set by an automation · Heating starts at 1970-01-01T05:00:00Z";
        assert_eq!(about(&room, &plan(false, Some(at(5)))).as_deref(), Some(words));
        let named = super::about(&room, &plan(false, None), Some("Warm mornings"), at(4), time);
        assert_eq!(named.as_deref(), Some("Set by the automation “Warm mornings”"));
        room.details.pace = Some(Pace { work: "cool".into(), per_hour: 1.44, ..Pace::default() });
        assert_eq!(about(&room, &plan(true, Some(at(3)))).as_deref(), Some("Cooling has started"));
        let words = "About 1.4° colder per hour in this weather. This is an estimate. The hub learns the real value over \
            the first days.";
        assert_eq!(warming(room.details.pace.as_ref().unwrap(), &region()), words);
    }

    #[test]
    fn a_room_that_stays_too_cold_says_so() {
        let mut room = device(json!({ "kind": "climate", "unit": "°C", "target": 17, "can": ["target", "later"] }));
        room.details.pace = Some(Pace { work: "heat".into(), per_hour: 1., most: Some(19.5), is_learned: true });
        assert_eq!(out_of_reach(&room, &region()), None);
        Later::change(&mut room.details.later, &Command::to("target", 21).later(at(6)));
        let words = "In this weather, the room won't get warmer than about 19.5°.";
        assert_eq!(out_of_reach(&room, &region()).as_deref(), Some(words));
    }

    #[test]
    fn what_is_not_so_yet_comes_first() {
        let names = |more| {
            let device = device(more);
            plannable(&device).into_iter().map(|one| one.name(&device)).collect::<Vec<_>>()
        };
        let blinds = json!({ "kind": "cover", "is_on": true, "can": ["open", "close", "stop", "level", "later"] });
        assert_eq!(names(blinds), ["Close", "Open", "Set position"]);
        let mode = json!({ "kind": "setting", "can": ["mode", "later"], "details": { "modes": ["Home", "Away"] } });
        assert_eq!(names(mode), ["Set option"]);
        assert!(names(json!({ "can": ["on", "off"] })).is_empty());
    }
}
