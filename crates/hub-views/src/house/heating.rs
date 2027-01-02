//! The temperature of a room in words: what will happen with what somebody chooses for it, and what is going on right now.

use hub_protocol::house::{Device, DeviceKind, Layout, RoomHeating, SetRoomHeating, USUAL_TARGET};
use hub_words::{Region, capital};
use jiff::Timestamp;
use uuid::Uuid;

use super::words::measure;

/// What a room does with its heaters, like `RoomThermostat` in `packages/home/src/room.ts`.
const BAND: f64 = 0.3;
const TOO_FAR: f64 = 1.;
const MINUTES_TO_HELP: usize = 30;

/// The devices that fit, first those in this room and in none, and then the ones in other rooms.
pub fn choices(all: &[Device], room: Uuid, fits: impl Fn(&Device) -> bool) -> (Vec<&Device>, Vec<&Device>) {
    // What an automation makes only uses others.
    let fitting = all.iter().filter(|device| device.details.made_by.is_none() && !device.hidden && fits(device));
    let (mut here, mut elsewhere): (Vec<&Device>, Vec<&Device>) =
        fitting.partition(|device| device.room_id.is_none_or(|id| id == room));
    let order = |device: &Device| match device.kind {
        DeviceKind::Sensor => 0,
        DeviceKind::Climate => 1,
        _ => 2,
    };
    here.sort_by_key(|device| (device.room_id.is_none(), order(device), device.name.to_lowercase()));
    elsewhere.sort_by_key(|device| (device.room.clone(), device.name.to_lowercase()));
    (here, elsewhere)
}

/// What a room most likely needs: what measures the temperature there, and what is surely a heater.
pub fn suggested(all: &[Device], room: Uuid) -> SetRoomHeating {
    let of = |fits: &dyn Fn(&Device) -> bool| -> Vec<Uuid> {
        let (here, _) = choices(all, room, |device| device.room_id == Some(room) && !device.minor && fits(device));
        here.iter().map(|device| device.id).collect()
    };
    SetRoomHeating {
        sensors: of(&|device| device.kind == DeviceKind::Sensor && device.measures_warmth()),
        heaters: of(&|device| device.is_heater() && device.can_heat()),
        ..SetRoomHeating::default()
    }
}

/// The best first: a heat pump costs less than a heater on a plug, and a thermostat knows more.
pub fn best_first(heaters: &mut [Uuid], all: &[Device]) {
    heaters.sort_by_key(|id| all.iter().any(|device| device.id == *id && is_switch(device)));
}

fn quoted(devices: &[&Device]) -> String {
    names(devices.iter().map(|device| device.name.as_str()))
}

pub(super) fn names<'a>(names: impl Iterator<Item = &'a str>) -> String {
    let mut all: Vec<String> = names.map(|name| format!("“{name}”")).collect();
    match all.pop() {
        Some(last) if !all.is_empty() => format!("{} and {last}", all.join(", ")),
        last => last.unwrap_or_default(),
    }
}

fn found<'a>(ids: &[Uuid], all: &'a [Device]) -> Vec<&'a Device> {
    ids.iter().filter_map(|id| all.iter().find(|device| device.id == *id)).collect()
}

/// Whether it only goes on and off, and isn't set to a temperature.
fn is_switch(device: &Device) -> bool {
    device.kind != DeviceKind::Climate
}

/// How much less a room can be heated while electricity is expensive: a number in °C, and its words.
pub fn savings(region: &Region) -> [(f64, String); 3] {
    let all = if region.counts_in_fahrenheit() { [1., 2., 4.] } else { [0.5, 1., 2.] };
    let celsius = |degrees: f64| match region.counts_in_fahrenheit() {
        true => (degrees / 1.8 * 100.).round() / 100.,
        false => degrees,
    };
    all.map(|degrees| (celsius(degrees), format!("{} less", measure(degrees, Some("°"), region))))
}

/// What a room does about the price of electricity, in °C.
pub fn saved_by_price(saves: Option<f64>, region: &Region) -> String {
    match saves.filter(|degrees| *degrees > 0.) {
        Some(degrees) => {
            let degrees = difference(degrees, region);
            format!("{degrees} less, and {degrees} more in the two hours before")
        }
        None => "As usual".into(),
    }
}

/// A difference in °C, such as `1.5°`.
fn difference(degrees: f64, region: &Region) -> String {
    let degrees = if region.counts_in_fahrenheit() { degrees * 1.8 } else { degrees };
    measure(degrees.abs(), Some("°"), region)
}

/// What will happen with these, in a sentence for each thing. `target` is in °C.
pub fn explained(setup: &SetRoomHeating, target: f64, all: &[Device], region: &Region) -> Vec<String> {
    let at = |value: f64| measure(value, Some("°C"), region);
    let sensors = found(&setup.sensors, all);
    let at_work = found(&setup.at_work().collect::<Vec<_>>(), all);
    let mut says = Vec::new();
    if sensors.len() > 1 {
        says.push(format!("The temperature of the room is the average of {}.", quoted(&sensors)));
    }
    if sensors.is_empty()
        && let Some(first) = at_work.iter().find(|device| device.measures_warmth())
    {
        says.push(format!("{} measures the temperature itself.", quoted(&[first])));
    }
    for (ids, cools) in [(&setup.heaters, false), (&setup.coolers, true)] {
        let devices = found(ids, all);
        for (index, device) in devices.iter().enumerate() {
            let name = quoted(&[device]);
            // The same is said about it already if it also heats.
            if cools && index == 0 && !is_switch(device) && setup.heaters.first() == Some(&device.id) {
                continue;
            }
            let does = match index {
                0 if is_switch(device) => {
                    let (on, off) = if cools { ("above", "below") } else { ("below", "above") };
                    let (first, last) = if cools { (BAND, -BAND) } else { (-BAND, BAND) };
                    format!("{name} turns on {on} {} and off {off} {}.", at(target + first), at(target + last))
                }
                0 => format!("{name} is set to the target temperature of the room."),
                _ => {
                    let (degrees, minutes) = (difference(TOO_FAR, region), index * MINUTES_TO_HELP);
                    let before = quoted(&devices[..index]);
                    let (too, does) = if cools { ("warm", "cool") } else { ("cold", "heat") };
                    format!(
                        "{name} helps when the room is more than {degrees} too {too} for {minutes} minutes, or when {before} can't {does}."
                    )
                }
            };
            says.push(if cools { format!("When cooling, {does}") } else { does });
        }
    }
    if !setup.heaters.is_empty() && !setup.coolers.is_empty() {
        says.push("You choose in the room whether it is heated or cooled. It never does both.".into());
    }
    let switches: Vec<&Device> = at_work.iter().filter(|device| is_switch(device)).copied().collect();
    if !switches.is_empty() && !sensors.is_empty() {
        let silent = match &sensors[..] {
            [one] => format!("{} doesn't answer", quoted(&[one])),
            _ => "none of the sensors answers".into(),
        };
        let turn = if switches.len() > 1 { "turn" } else { "turns" };
        says.push(format!("If {silent} for 15 minutes, {} {turn} off.", quoted(&switches)));
    }
    let (work, warm) = if setup.heaters.is_empty() { ("cooling", "cool") } else { ("heating", "warm") };
    if !at_work.is_empty() {
        says.push(format!("Before a scheduled change, {work} starts early, so that the room is {warm} in time."));
    }
    if let Some(degrees) = setup.save_when_expensive.filter(|_| !at_work.is_empty()) {
        let degrees = difference(degrees, region);
        says.push(match (setup.heaters.is_empty(), setup.coolers.is_empty()) {
            (false, true) => format!(
                "While electricity is expensive, the room is kept {degrees} cooler. In the two hours before that, it gets {degrees} warmer, so that it stays comfortable."
            ),
            (true, _) => format!(
                "While electricity is expensive, the room is kept {degrees} warmer. In the two hours before that, it gets {degrees} cooler, so that it stays comfortable."
            ),
            (false, false) => format!(
                "While electricity is expensive, the room is heated or cooled {degrees} less, and {degrees} more in the two hours before that, so that it stays comfortable."
            ),
        });
        says.push("If you change the target temperature meanwhile, you get exactly what you set.".into());
    }
    says
}

/// What a room does about its temperature right now, and why, such as `19.2°, heating to 21° with “Heater”`. `setup` is
/// there if people have set it up in the app.
pub fn heating_now(
    thermostat: &Device,
    setup: Option<&SetRoomHeating>,
    all: &[Device],
    now: Timestamp,
    region: &Region,
) -> String {
    let unit = thermostat.unit.as_deref().or(Some("°C"));
    let warmth = thermostat.value.map(|value| measure(value, unit, region));
    let say = |words: String| match &warmth {
        Some(warmth) => format!("{warmth}, {words}"),
        None => capital(&words),
    };
    if !thermostat.reachable {
        return "Nothing controls the heating, because its automation isn't running".into();
    }
    if thermostat.is_on == Some(false) || thermostat.mode.as_deref() == Some("off") {
        let can_cool = thermostat.details.modes.iter().any(|mode| mode == "cool");
        return say(if can_cool { "heating and cooling are off" } else { "heating is off" }.into());
    }
    let cools = thermostat.mode.as_deref() == Some("cool");
    let (sensors, heaters) = setup
        .map(|setup| (found(&setup.sensors, all), found(if cools { &setup.coolers } else { &setup.heaters }, all)))
        .unwrap_or_default();
    let Some(value) = thermostat.value else {
        let silent: Vec<&Device> = sensors.into_iter().filter(|device| !device.reachable).collect();
        let switches: Vec<&Device> = heaters.into_iter().filter(|heater| is_switch(heater)).collect();
        let is = |devices: &[&Device]| if devices.len() > 1 { "are" } else { "is" };
        return match (&silent[..], &switches[..]) {
            ([], _) => "The temperature is unknown".into(),
            (silent, []) => format!("{} {} offline", quoted(silent), is(silent)),
            (silent, off) => {
                format!("{} {} offline, so {} {} off", quoted(silent), is(silent), quoted(off), is(off))
            }
        };
    };
    let Some(target) = thermostat.target else { return say("no target temperature".into()) };
    let shift = thermostat.details.by_price.unwrap_or_default();
    let target = target + if unit == Some("°F") { shift * 1.8 } else { shift };
    let price = match shift {
        0. => "",
        shift if (shift < 0.) == cools => " before electricity gets expensive",
        _ => " while electricity is expensive",
    };
    let to = measure(target, unit, region);
    let with = &thermostat.details.through;
    if !with.is_empty() {
        let does = if cools { "cooling" } else { "heating" };
        // It may be on its way to what the room is set to later.
        let early = thermostat.details.later.iter().find(|later| later.starts.is_some_and(|starts| starts <= now));
        if let Some(target) = early.and_then(|later| later.command.to.as_f64()) {
            let to = measure(target, unit, region);
            return say(format!("{does} early to {to} with {}", names(with.iter().map(String::as_str))));
        }
        return say(format!("{does} to {to} with {}{price}", names(with.iter().map(String::as_str))));
    }
    if if cools { value <= target + BAND } else { value >= target - BAND } {
        return say(format!("set to {to}{price}"));
    }
    let offline: Vec<&Device> = heaters.iter().filter(|heater| !heater.reachable).copied().collect();
    let by_hand = heaters.iter().find(|heater| heater.reachable && heater.details.by_hand.is_some());
    say(match (by_hand, &offline[..]) {
        (Some(one), _) => {
            let by = one.details.by_hand.as_ref().and_then(|by_hand| by_hand.by.as_ref());
            let how = if by.is_some() { "by another automation" } else { "manually" };
            format!("should be {to}, but {} was set {how}", quoted(&[one]))
        }
        (None, []) => format!("should be {to}"),
        (None, [one]) => format!("should be {to}, but {} is offline", quoted(&[one])),
        (None, some) => format!("should be {to}, but {} are offline", quoted(some)),
    })
}

/// The target of a room in °C: what is set there, and for a new one what its heater was set to.
pub fn target_of(setup: &SetRoomHeating, thermostat: Option<&Device>, all: &[Device]) -> f64 {
    let of = |device: &Device| match device.unit.as_deref() {
        Some("°F") => device.target.map(|target| ((target - 32.) / 1.8 * 2.).round() / 2.),
        _ => device.target,
    };
    let heater = || found(&setup.at_work().collect::<Vec<_>>(), all).into_iter().find_map(of);
    thermostat.and_then(of).or(setup.target).or_else(heater).unwrap_or(USUAL_TARGET)
}

/// The devices as people see them in their rooms. What only works for the thermostat of a room isn't what they look for
/// there, and that thermostat doesn't need the name of the room in it.
pub fn in_rooms(mut all: Vec<Device>, heated: &[(RoomHeating, Option<Uuid>)], layout: &Layout) -> Vec<Device> {
    for (RoomHeating { room, setup, .. }, thermostat) in heated {
        let at_work: Vec<Uuid> = setup.iter().flat_map(SetRoomHeating::at_work).collect();
        let name = layout.room(*room).map(|room| room.name.as_str());
        for device in all.iter_mut().filter(|device| device.room_id == Some(*room)) {
            if thermostat.is_some() && at_work.contains(&device.id) {
                device.minor = true;
            }
            if *thermostat == Some(device.id) && Some(device.name.as_str()) == name {
                device.name = "Temperature".into();
            }
        }
    }
    all
}

#[cfg(test)]
mod tests {
    use hub_protocol::house::Room;
    use serde_json::{Value, json};

    use super::{super::tests::device, *};

    const ROOM: Uuid = Uuid::from_u128(1);

    fn one(id: u128, more: Value) -> Device {
        Device { id: Uuid::from_u128(id), ..device(more) }
    }

    fn home() -> Vec<Device> {
        vec![
            one(
                11,
                json!({ "name": "Heater", "kind": "switch", "room_id": ROOM, "can": ["on", "off"], "is_on": false }),
            ),
            one(12, json!({ "name": "Pump", "kind": "climate", "room_id": ROOM, "can": ["target"] })),
            one(13, json!({ "name": "Air", "kind": "sensor", "what": "temperature", "room_id": ROOM })),
            one(14, json!({ "name": "Floor", "kind": "sensor", "what": "temperature", "room_id": Uuid::from_u128(2) })),
            one(15, json!({ "name": "Boiler", "kind": "climate", "what": "water", "can": ["target"] })),
            one(16, json!({ "name": "Old heater", "kind": "switch", "can": ["on", "off"] })),
            one(17, json!({ "name": "Here", "kind": "climate", "can": ["target"], "details": { "made_by": "here" } })),
        ]
    }

    fn setup(sensors: &[u128], heaters: &[u128]) -> SetRoomHeating {
        let ids = |all: &[u128]| all.iter().map(|id| Uuid::from_u128(*id)).collect();
        SetRoomHeating { sensors: ids(sensors), heaters: ids(heaters), ..SetRoomHeating::default() }
    }

    #[test]
    fn what_can_heat_a_room() {
        let all = home();
        let names = |devices: Vec<&Device>| devices.iter().map(|device| device.name.clone()).collect::<Vec<_>>();
        let (here, elsewhere) = choices(&all, ROOM, Device::can_heat);
        assert_eq!(
            (names(here), names(elsewhere)),
            (vec!["Pump".into(), "Heater".into(), "Old heater".into()], vec![])
        );
        let (here, elsewhere) = choices(&all, ROOM, |device| device.kind == DeviceKind::Sensor);
        assert_eq!((names(here), names(elsewhere)), (vec!["Air".into()], vec!["Floor".into()]));
        assert_eq!(suggested(&all, ROOM), setup(&[13], &[12]));
        let mut heaters = setup(&[], &[16, 12, 11]).heaters;
        best_first(&mut heaters, &all);
        assert_eq!(heaters, setup(&[], &[12, 16, 11]).heaters);

        // Once people have said what is on a plug, that counts.
        let on_a_plug = |id, name: &str, what: &str| {
            let (can, parts) = (["on", "off"], [Uuid::from_u128(11)]);
            one(
                id,
                json!({ "name": name, "kind": "switch", "what": what, "room_id": ROOM, "can": can, "parts": parts }),
            )
        };
        let mut all = [all, vec![on_a_plug(18, "Oven", "heater"), on_a_plug(19, "Coffee", "coffee_maker")]].concat();
        all[0].part_of = Some(Uuid::from_u128(18));
        assert_eq!(names(choices(&all, ROOM, Device::can_heat).0), ["Pump", "Oven", "Old heater"]);
        assert_eq!(suggested(&all, ROOM), setup(&[13], &[12, 18]));
    }

    #[test]
    fn a_room_has_one_thing_to_set() {
        let (all, setup) = (home(), setup(&[13], &[12, 11]));
        let room = Room { id: ROOM, name: "Bedroom".into(), floor: None };
        let layout = Layout { rooms: vec![room], floors: Vec::new() };
        let thermostat = one(18, json!({ "name": "Bedroom", "kind": "climate", "room_id": ROOM, "target": 18 }));
        let heating = RoomHeating { room: ROOM, automation: Uuid::nil(), setup: Some(setup.clone()) };
        assert_eq!(target_of(&setup, Some(&thermostat), &all), 18.);
        let shown =
            in_rooms([&all[..], &[thermostat]].concat(), &[(heating.clone(), Some(Uuid::from_u128(18)))], &layout);
        let seen: Vec<_> = shown.iter().filter(|device| !device.minor && device.room_id == Some(ROOM)).collect();
        assert_eq!(seen.iter().map(|device| &*device.name).collect::<Vec<_>>(), ["Air", "Temperature"]);
        // While it isn't there, people need the others.
        assert_eq!(in_rooms(all.clone(), &[(heating, None)], &layout), all);

        let mut all = all;
        (all[1].target, all[1].unit) = (Some(68.), Some("°F".into()));
        assert_eq!(target_of(&setup, None, &all), 20.);
        all[1].target = Some(70.);
        assert_eq!(target_of(&setup, None, &all), 21.);
        assert_eq!(target_of(&SetRoomHeating { target: Some(19.), ..setup }, None, &all), 19.);
    }

    #[test]
    fn people_read_what_will_happen() {
        let (all, region) = (home(), Region::from_locale("nb-NO"));
        let say = |setup| explained(&setup, 21., &all, &region);
        assert_eq!(
            say(setup(&[13], &[11])),
            [
                "“Heater” turns on below 20.7° and off above 21.3°.",
                "If “Air” doesn't answer for 15 minutes, “Heater” turns off.",
                "Before a scheduled change, heating starts early, so that the room is warm in time.",
            ]
        );
        assert_eq!(
            say(setup(&[], &[12, 11])),
            [
                "“Pump” measures the temperature itself.",
                "“Pump” is set to the target temperature of the room.",
                "“Heater” helps when the room is more than 1° too cold for 30 minutes, or when “Pump” can't heat.",
                "Before a scheduled change, heating starts early, so that the room is warm in time.",
            ]
        );
        assert_eq!(say(setup(&[13, 14], &[12]))[0], "The temperature of the room is the average of “Air” and “Floor”.");
        assert!(say(setup(&[13], &[])).is_empty());
        let coolers = [12, 20].map(Uuid::from_u128).to_vec();
        let both = SetRoomHeating { coolers, ..setup(&[13], &[12]) };
        let all = [home(), vec![one(20, json!({ "name": "Fan", "kind": "fan", "can": ["on", "off"] }))]].concat();
        assert_eq!(
            explained(&both, 21., &all, &region),
            [
                "“Pump” is set to the target temperature of the room.",
                "When cooling, “Fan” helps when the room is more than 1° too warm for 30 minutes, or when “Pump” can't cool.",
                "You choose in the room whether it is heated or cooled. It never does both.",
                "If “Air” doesn't answer for 15 minutes, “Fan” turns off.",
                "Before a scheduled change, heating starts early, so that the room is warm in time.",
            ]
        );
        let only_fan = SetRoomHeating { heaters: vec![], coolers: vec![Uuid::from_u128(20)], ..both };
        assert_eq!(
            explained(&only_fan, 24., &all, &region)[0],
            "When cooling, “Fan” turns on above 24.3° and off below 23.7°."
        );
        let saves = |save: f64, setup| SetRoomHeating { save_when_expensive: Some(save), ..setup };
        let says = explained(&saves(1., setup(&[13], &[12])), 21., &all, &region);
        assert_eq!(
            says[2..],
            [
                "While electricity is expensive, the room is kept 1° cooler. In the two hours before that, it gets 1° warmer, so that it stays comfortable.",
                "If you change the target temperature meanwhile, you get exactly what you set.",
            ]
        );
        let american = Region::from_locale("en-US");
        let [(least, words), ..] = savings(&american);
        assert_eq!((least, &*words), (0.56, "1° less"));
        let says = explained(&saves(least, setup(&[13], &[12])), 21., &all, &american);
        assert!(says[2].contains("kept 1° cooler"), "{}", says[2]);
        assert_eq!(
            explained(&setup(&[13], &[11]), 21., &all, &american)[0],
            "“Heater” turns on below 69.3° and off above 70.3°."
        );
    }

    #[test]
    fn it_says_what_a_room_does_about_the_price() {
        let (european, american) = (Region::from_locale("en-GB"), Region::from_locale("en-US"));
        assert_eq!(saved_by_price(None, &european), "As usual");
        assert_eq!(saved_by_price(Some(1.), &european), "1° less, and 1° more in the two hours before");
        let (degrees, _) = savings(&american)[1];
        assert_eq!(saved_by_price(Some(degrees), &american), "2° less, and 2° more in the two hours before");
    }

    #[test]
    fn a_room_says_what_it_is_doing() {
        let region = Region::from_locale("nb-NO");
        let says = |more: Value, heater: Value, is_measured: bool| {
            let mut all = home();
            all[0] = one(11, json!({ "name": "Heater", "kind": "switch", "can": ["on", "off"] }));
            all[0].reachable = heater["reachable"] != json!(false);
            all[0].details = serde_json::from_value(heater).unwrap();
            all[2].reachable = is_measured;
            let mut thermostat = json!({ "name": "Here", "kind": "climate", "target": 21, "is_on": true });
            thermostat.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            heating_now(&device(thermostat), Some(&setup(&[13], &[11])), &all, Timestamp::UNIX_EPOCH, &region)
        };
        let heats = json!({ "value": 19.2, "details": { "through": ["Heater"] } });
        assert_eq!(says(heats, json!({}), true), "19.2°, heating to 21° with “Heater”");
        let later =
            json!([{ "at": "1970-01-01T01:00:00Z", "do": "target", "to": 23, "starts": "1970-01-01T00:00:00Z" }]);
        let early = json!({ "value": 21.1, "details": { "through": ["Heater"], "later": later } });
        assert_eq!(says(early, json!({}), true), "21.1°, heating early to 23° with “Heater”");
        assert_eq!(says(json!({ "value": 21.1 }), json!({}), true), "21.1°, set to 21°");
        assert_eq!(says(json!({ "value": 19.2, "is_on": false }), json!({}), true), "19.2°, heating is off");
        assert_eq!(says(json!({}), json!({}), false), "“Air” is offline, so “Heater” is off");
        assert_eq!(
            says(json!({ "value": 19 }), json!({ "reachable": false }), true),
            "19°, should be 21°, but “Heater” is offline"
        );
        let cools = json!({ "value": 26, "mode": "cool", "details": { "through": ["Fan"] } });
        assert_eq!(says(cools, json!({}), true), "26°, cooling to 21° with “Fan”");
        assert_eq!(says(json!({ "value": 20, "mode": "cool" }), json!({}), true), "20°, set to 21°");
        let saves = json!({ "value": 20.1, "details": { "by_price": -1 } });
        assert_eq!(says(saves, json!({}), true), "20.1°, set to 20° while electricity is expensive");
        let stores = json!({ "value": 20.1, "details": { "through": ["Heater"], "by_price": 1 } });
        assert_eq!(
            says(stores, json!({}), true),
            "20.1°, heating to 22° with “Heater” before electricity gets expensive"
        );
        let off = json!({ "value": 20, "mode": "off", "details": { "modes": ["heat", "cool", "off"] } });
        assert_eq!(says(off, json!({}), true), "20°, heating and cooling are off");
        let by_hand = json!({ "by_hand": { "wants": { "do": "on" } } });
        assert_eq!(says(json!({ "value": 19 }), by_hand, true), "19°, should be 21°, but “Heater” was set manually");
        let by_hand = json!({ "by_hand": { "wants": { "do": "on" }, "by": { "file": "night" } } });
        let words = "19°, should be 21°, but “Heater” was set by another automation";
        assert_eq!(says(json!({ "value": 19 }), by_hand, true), words);
    }
}
