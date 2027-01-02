//! What belongs to one real device, such as a heat pump with its fan speed, its airflow and its presets. All of it is on the
//! page of the device, and not one tile each in the room.

use hub_protocol::house::{Device, DeviceKind, Period};
use hub_words::{Region, capital};
use jiff::Timestamp;

use super::measure;

/// Whether it only makes sense on the page of something else.
fn is_control(device: &Device) -> bool {
    match device.kind {
        DeviceKind::Setting | DeviceKind::Scene => true,
        // Such as a frost protection. Nobody looks for that in a room.
        DeviceKind::Switch => device.minor,
        _ => false,
    }
}

/// The name without that of the device it belongs to, if it begins with that.
fn rest<'a>(name: &'a str, main: &str) -> Option<&'a str> {
    let begins = name.get(..main.len()).is_some_and(|begin| begin.to_lowercase() == main.to_lowercase());
    name.get(main.len()..).filter(|_| begins).and_then(|rest| rest.strip_prefix(' ')).filter(|rest| !rest.is_empty())
}

/// The device on whose page this one is. None for everything that stands for itself.
pub fn main_of<'a>(device: &Device, all: &'a [Device]) -> Option<&'a Device> {
    let may_be_main = |other: &&Device| {
        let is_free = other.part_of.is_none() && !other.hidden && !is_control(other) && !other.can.is_empty();
        is_free && other.id != device.id && other.is_one_with(device)
    };
    let may_be = || all.iter().filter(may_be_main);
    // The fan of an air conditioner says how strongly it blows, and that is one of its settings.
    let is_fan = device.kind == DeviceKind::Fan && may_be().any(|other| other.kind == DeviceKind::Climate);
    if device.part_of.is_some() || !is_control(device) && !is_fan {
        return None;
    }
    let may_be = || may_be().filter(|other| !is_fan || other.kind == DeviceKind::Climate);
    // Of two zones, the one that the name says. What belongs to both is on the page of the first.
    let named = may_be().filter(|other| rest(&device.name, &other.name).is_some()).max_by_key(|other| other.name.len());
    named.or_else(|| may_be().min_by_key(|other| (other.minor, other.kind, &other.name)))
}

/// Everything that is on the page of a device besides itself.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Parts<'a> {
    /// What can be set, those first that people use most.
    pub settings: Vec<&'a Device>,
    /// Such as a frost protection, each with the settings that belong to it.
    pub switches: Vec<(&'a Device, Vec<&'a Device>)>,
    pub presets: Vec<&'a Device>,
    /// What it measures and how it is.
    pub facts: Vec<&'a Device>,
}

impl Parts<'_> {
    pub fn is_empty(&self) -> bool {
        self.settings.len() + self.switches.len() + self.presets.len() + self.facts.len() == 0
    }

    /// What is wrong with the device, if it says so.
    pub fn fault(&self) -> Option<&Device> {
        let is_fault = |device: &&&Device| device.what.as_deref() == Some("problem") && device.is_on == Some(true);
        self.facts.iter().find(is_fault).copied()
    }
}

/// The parts of a device that are on its page.
pub fn parts<'a>(main: &Device, all: &'a [Device]) -> Parts<'a> {
    let is_here = |device: &&Device| main_of(device, all).is_some_and(|other| other.id == main.id);
    let mut here: Vec<&Device> = all.iter().filter(is_here).collect();
    here.sort_by_key(|device| (place(device), device.minor, device.name.to_lowercase()));
    let (presets, rest): (Vec<_>, Vec<_>) = here.into_iter().partition(|device| device.kind == DeviceKind::Scene);
    let (switches, mut settings): (Vec<_>, Vec<_>) =
        rest.into_iter().partition(|device| device.kind == DeviceKind::Switch);
    let with_its_own = switches.into_iter().map(|switch| {
        let (own, others) = settings.iter().partition(|setting| self::rest(&setting.name, &switch.name).is_some());
        settings = others;
        (switch, own)
    });
    let switches = with_its_own.collect();
    // Each of several that belong together has them, because nobody knows which one they are about.
    let is_fact = |device: &&Device| {
        let is_sensor = device.kind == DeviceKind::Sensor && device.part_of.is_none() && !device.hidden;
        is_sensor && device.id != main.id && device.is_one_with(main)
    };
    let mut facts: Vec<&Device> = all.iter().filter(is_fact).collect();
    facts.sort_by_key(|device| (device.minor, device.name.to_lowercase()));
    Parts { settings, switches, presets, facts }
}

/// The ones that the app has a picture for come first, in the order in which they are on a remote control.
fn place(device: &Device) -> usize {
    const FIRST: [&str; 3] = ["fan_speed", "vertical_airflow", "horizontal_airflow"];
    let what = device.what.as_deref().unwrap_or_default();
    FIRST.iter().position(|first| *first == what).unwrap_or(FIRST.len())
}

/// What a part is called on the page of its device: “Fan speed” for “Hall heat pump fan speed”.
pub fn name_within(part: &Device, main: &Device) -> String {
    rest(&part.name, &main.name).map_or_else(|| part.name.clone(), capital)
}

/// What a protection or a holiday mode does, for whoever wonders what happens if they turn it on. None for other switches.
pub fn explained(part: &Device, limits: &[&Device], region: &Region) -> Option<String> {
    let limit = |index: usize| {
        let device = limits.get(index)?;
        Some(measure(device.target?, device.unit.as_deref(), region))
    };
    Some(match part.what.as_deref()? {
        "frost_protection" => match limit(0).zip(limit(1)) {
            Some((from, to)) => {
                format!("Heats when the room is below {from}, also while it's turned off. Stops at {to}.")
            }
            None => "Heats when the room gets too cold, also while it's turned off.".into(),
        },
        "overheat_protection" => match limit(0).zip(limit(1)) {
            Some((from, to)) => {
                format!("Cools when the room is above {from}, also while it's turned off. Stops at {to}.")
            }
            None => "Cools when the room gets too warm, also while it's turned off.".into(),
        },
        "holiday_mode" => "Turns it off when your holiday starts, and on again when it ends.".into(),
        _ => return None,
    })
}

/// When something is on that is only on for a while. `at` writes down a moment.
pub fn period(period: &Period, now: Timestamp, at: impl Fn(Timestamp) -> String) -> String {
    match (period.from.filter(|from| *from > now), period.until) {
        (Some(from), Some(until)) => format!("From {} until {}", at(from), at(until)),
        (Some(from), None) => format!("From {}", at(from)),
        (None, Some(until)) => format!("Until {}", at(until)),
        (None, None) => "On".into(),
    }
}

#[cfg(test)]
mod tests {
    use hub_protocol::house::Layout;
    use serde_json::json;
    use uuid::Uuid;

    use super::{
        super::{rooms, tests::device},
        *,
    };

    /// A part of something: its name, its kind, what it is, and what it can do.
    fn of(thing: &str, name: &str, kind: &str, what: &str, can: &[&str]) -> Device {
        let more = json!({ "id": Uuid::now_v7(), "name": name, "kind": kind, "what": what, "can": can,
            "details": { "thing": thing }, "minor": kind == "switch" });
        device(more)
    }

    fn pump() -> Vec<Device> {
        vec![
            of("pump", "Hall pump frost protection stops at", "setting", "", &["target"]),
            of("pump", "Hall pump frost protection starts below", "setting", "", &["target"]),
            of("pump", "Hall pump vertical airflow", "setting", "vertical_airflow", &["mode"]),
            of("pump", "Hall pump", "climate", "", &["on", "off", "target", "mode"]),
            of("pump", "Hall pump beep", "setting", "", &["mode"]),
            of("pump", "Hall pump fan speed", "setting", "fan_speed", &["mode"]),
            of("pump", "Hall pump Evening", "scene", "preset", &["run"]),
            of("pump", "Hall pump frost protection", "switch", "frost_protection", &["on", "off"]),
            of("pump", "Hall pump outdoor temperature", "sensor", "temperature", &[]),
            of("other", "Attic pump fan speed", "setting", "fan_speed", &["mode"]),
        ]
    }

    #[test]
    fn everything_about_a_device_is_on_its_page() {
        let all = pump();
        let main = &all[3];
        let parts = parts(main, &all);
        let named = |some: &[&Device]| some.iter().map(|part| name_within(part, main)).collect::<Vec<_>>();
        assert_eq!(named(&parts.settings), ["Fan speed", "Vertical airflow", "Beep"]);
        assert_eq!(
            (named(&parts.presets), named(&parts.facts)),
            (vec!["Evening".into()], vec!["Outdoor temperature".into()])
        );
        let [(frost, limits)] = &parts.switches[..] else { panic!("{:?}", parts.switches) };
        assert_eq!(name_within(frost, main), "Frost protection");
        let limits: Vec<_> = limits.iter().map(|limit| name_within(limit, frost)).collect();
        assert_eq!(limits, ["Starts below", "Stops at"]);
        // The room has one tile for it, and the other one stands for itself as long as there is nothing else.
        let layout = Layout::default();
        let room = &rooms(&all, &layout, false)[0];
        let tiles: Vec<_> = room.tiles.iter().map(|device| &*device.name).collect();
        assert_eq!((tiles, room.scenes.len(), room.more.len()), (vec!["Hall pump", "Attic pump fan speed"], 0, 0));
        assert_eq!(room.readings.len(), 1);
    }

    #[test]
    fn of_two_zones_the_name_says_which_one() {
        let zone = |number: u8| of("pump", &format!("Floor zone {number}"), "climate", "", &["target"]);
        let all = [
            zone(1),
            zone(2),
            of("pump", "Floor zone 2 curve", "setting", "", &["target"]),
            of("pump", "Floor holiday mode", "switch", "holiday_mode", &["off", "period"]),
        ];
        assert_eq!(main_of(&all[2], &all), Some(&all[1]));
        assert_eq!(main_of(&all[3], &all), Some(&all[0]));
        assert_eq!(name_within(&all[3], &all[0]), "Floor holiday mode");
        assert_eq!((main_of(&all[0], &all), main_of(&all[1], &all)), (None, None));
    }

    #[test]
    fn the_fan_of_an_air_conditioner_is_one_of_its_settings() {
        let all = [
            of("ac", "Office", "climate", "", &["target", "mode"]),
            of("ac", "Office fan", "fan", "", &["level", "mode"]),
            of("fan", "Ceiling fan", "fan", "", &["level"]),
            of("fan", "Ceiling fan light", "light", "", &["on", "off"]),
        ];
        assert_eq!(main_of(&all[1], &all), Some(&all[0]));
        assert_eq!((main_of(&all[2], &all), main_of(&all[3], &all)), (None, None));
    }

    #[test]
    fn what_it_does_by_itself_is_explained() {
        let region = Region::from_locale("nb-NO");
        let mut all = pump();
        (all[0].target, all[1].target) = (Some(10.), Some(5.));
        let [_, _, _, main, ..] = &all[..] else { unreachable!() };
        let parts = parts(main, &all);
        let (frost, limits) = &parts.switches[0];
        let words = "Heats when the room is below 5, also while it's turned off. Stops at 10.";
        assert_eq!(explained(frost, limits, &region).as_deref(), Some(words));
        assert_eq!((explained(main, &[], &region), parts.fault()), (None, None));
        let at = |hour: i64| Timestamp::from_second(hour * 3600).unwrap();
        let of = |from: Option<i64>, until: Option<i64>| {
            let all = Period { from: from.map(at), until: until.map(at) };
            period(&all, at(5), |moment| format!("{}", moment.as_second() / 3600))
        };
        assert_eq!((of(Some(6), Some(9)), of(Some(4), Some(9))), ("From 6 until 9".into(), "Until 9".into()));
    }

    #[test]
    fn a_fault_is_found() {
        let mut all = pump();
        all.push(of("pump", "Hall pump fault", "sensor", "problem", &[]));
        assert_eq!(parts(&all[3], &all).fault(), None);
        all[10].is_on = Some(true);
        assert_eq!(parts(&all[3], &all).fault().map(|fault| &*fault.name), Some("Hall pump fault"));
    }
}
