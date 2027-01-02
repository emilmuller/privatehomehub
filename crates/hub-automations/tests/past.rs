//! Rules that live through a time that was recorded.

use std::{collections::BTreeMap, sync::Arc, time::Duration};

use hub_automations::{Layout, Past, Played, Prices, RuleFile, Then, Told, play};
use hub_house_line::Row;
use hub_protocol::house::{Command, DeviceKind};

const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;
/// A Monday in December, at midnight in Oslo.
const MONDAY: i64 = 1_765_148_400_000;

fn device(id: &str, known_as: &str, kind: DeviceKind, what: Option<&str>, is_on: bool) -> Told {
    let row = Row {
        key: format!("{id}/1"),
        name: id.into(),
        kind,
        what: what.map(str::to_owned),
        is_on: Some(is_on),
        can: if kind == DeviceKind::Sensor { vec![] } else { vec!["on".into(), "off".into()] },
        reachable: true,
        ..Row::default()
    };
    Told { id: id.into(), name: id.into(), known_as: known_as.into(), rows: vec![row] }
}

fn lamp(is_on: bool) -> Told {
    device("lamp", "sofaLamp", DeviceKind::Light, None, is_on)
}

fn motion(is_on: bool) -> Told {
    device("motion", "hallMotion", DeviceKind::Sensor, Some("motion"), is_on)
}

fn temperature(degrees: f64) -> Told {
    let mut told = device("room", "roomTemperature", DeviceKind::Sensor, Some("temperature"), true);
    (told.rows[0].is_on, told.rows[0].value, told.rows[0].unit) = (None, Some(degrees), Some("°C".into()));
    told
}

fn past(days: i64, devices: Vec<Told>, then: Vec<(i64, Then)>) -> Past {
    let then = then.into_iter().map(|(at, then)| (MONDAY + at, then)).collect();
    let offset = Arc::new(|_| 60);
    Past {
        from: MONDAY,
        to: MONDAY + days * DAY,
        since: devices.iter().map(|told| (told.rows[0].key.clone(), MONDAY - DAY)).collect(),
        devices,
        then,
        place: Some((59.9, 10.7)),
        weather: Vec::new(),
        electricity: Prices::default(),
        layout: Layout::default(),
        offset,
        saved: BTreeMap::new(),
        earlier: Arc::new(|_, _, _| Vec::new()),
    }
}

fn run(past: &Past, devices: &[&str], code: &str) -> Played {
    let devices = devices.iter().map(|name| (*name).to_owned()).collect();
    let file = RuleFile { name: "it".into(), version: "1".into(), code: code.into(), devices, ..RuleFile::default() };
    let past = past.clone();
    let thread = std::thread::Builder::new().stack_size(4 * 1024 * 1024);
    let played = thread.spawn(move || play(&past, vec![file], Duration::from_secs(20))).unwrap().join().unwrap();
    assert_eq!((&played.problems, played.until), (&vec![], None));
    played
}

/// When a lamp turned on and off, such as `0 18:00 on` for the first day.
fn times(played: &Played, row: &str) -> Vec<String> {
    let shown = |at: i64| format!("{} {:02}:{:02}", at.div_euclid(DAY), at % DAY / HOUR, at % HOUR / MINUTE);
    let steps = played.rows[row].steps.iter();
    steps
        .map(|step| {
            format!("{} {}", shown(step.at.as_millisecond() - MONDAY), if step.is_on.unwrap() { "on" } else { "off" })
        })
        .collect()
}

#[test]
fn days_pass_in_a_moment() {
    let evening = r#"
import { keep, time, every, at, tell, whenever } from "home";
import { sofaLamp } from "devices";
keep(sofaLamp.isOn, () => time.isBetween("18:30", "23:00"));
whenever(at("07:00"), () => tell("everyone", `Good morning on day ${new Date().getUTCDate()}`));
"#;
    let played = run(&past(3, vec![lamp(true)], vec![]), &["sofaLamp"], evening);
    let evenings =
        ["0 00:00 off", "0 18:30 on", "0 23:00 off", "1 18:30 on", "1 23:00 off", "2 18:30 on", "2 23:00 off"];
    assert_eq!(times(&played, "lamp/1"), evenings);
    assert_eq!(played.rows["lamp/1"].files.iter().collect::<Vec<_>>(), ["it"]);
    let mornings: Vec<_> = played.messages.iter().map(|one| (one.at - MONDAY, one.words.as_str())).collect();
    let seven = 7 * HOUR;
    let expected = [
        (seven, "Good morning on day 8"),
        (DAY + seven, "Good morning on day 9"),
        (2 * DAY + seven, "Good morning on day 10"),
    ];
    assert_eq!(mornings, expected);
}

#[test]
fn a_lamp_goes_on_as_it_did_a_week_before() {
    let mut past = past(2, vec![lamp(false)], vec![]);
    past.earlier = Arc::new(|row, from, until| {
        assert!(row == "lamp/1" && from >= MONDAY - 7 * DAY && until <= MONDAY, "{row} {from} {until}");
        let hours = (-8 * 24..0).map(|hour| MONDAY + hour * HOUR).filter(|at| (from..until).contains(at));
        let is_on = |at: i64| (19..21).contains(&((at - MONDAY).rem_euclid(DAY) / HOUR));
        let row = |at: i64| lamp(is_on(at)).rows.remove(0);
        std::iter::once(from).chain(hours).map(|at| (at, row(at))).collect()
    });
    let usual = "import { ago, keep } from \"home\"; import { sofaLamp } from \"devices\";\n\
                 keep(sofaLamp.isOn, ago(sofaLamp.isOn, \"7 days\"));";
    let evenings = ["0 00:00 off", "0 19:00 on", "0 21:00 off", "1 19:00 on", "1 21:00 off"];
    assert_eq!(times(&run(&past, &["sofaLamp"], usual), "lamp/1"), evenings);
}

#[test]
fn what_people_did_counts_where_no_rule_decides() {
    let said = |at: i64, told: Told| (at, Then::Said(told));
    let ordered = |at: i64, name: &str| (at, Then::Ordered { row: "lamp/1".into(), command: Command::new(name) });
    // An old rule turned it on at 17:00. Somebody did at 20:00, and off again at 21:00.
    let then = vec![
        ordered(17 * HOUR, "on"),
        said(17 * HOUR + 900, lamp(true)),
        ordered(18 * HOUR, "off"),
        said(18 * HOUR + 900, lamp(false)),
        said(20 * HOUR, lamp(true)),
        said(21 * HOUR, lamp(false)),
    ];
    let past = past(1, vec![lamp(false), motion(false)], then);
    let nothing = "import { sofaLamp } from \"devices\"; sofaLamp;";
    assert_eq!(times(&run(&past, &["sofaLamp"], nothing), "lamp/1"), ["0 00:00 off", "0 20:00 on", "0 21:00 off"]);
    let keeps = "import { keep, time } from \"home\"; import { sofaLamp } from \"devices\";\n\
                 keep(sofaLamp.isOn, () => time.isBetween(\"19:00\", \"22:00\"));";
    assert_eq!(times(&run(&past, &["sofaLamp"], keeps), "lamp/1"), ["0 00:00 off", "0 19:00 on", "0 22:00 off"]);
    let once = "import { whenever, at } from \"home\"; import { sofaLamp } from \"devices\";\n\
                whenever(at(\"20:30\"), () => sofaLamp.turnOff());";
    assert_eq!(times(&run(&past, &["sofaLamp"], once), "lamp/1"), ["0 00:00 off", "0 20:00 on", "0 20:30 off"]);
}

#[test]
fn it_waits_and_makes_devices_in_the_time_that_is_played() {
    // Somebody comes by at noon. The lamp stays on for ten minutes, and the room gets colder.
    let then = vec![
        (12 * HOUR, Then::Said(motion(true))),
        (12 * HOUR + MINUTE, Then::Said(motion(false))),
        (13 * HOUR, Then::Said(temperature(17.))),
        (14 * HOUR, Then::Said(temperature(22.))),
    ];
    let past = past(1, vec![lamp(false), motion(false), temperature(21.)], then);
    let code = r#"
import { delayAsync, Mode, keep, whenever } from "home";
import { sofaLamp, hallMotion, roomTemperature } from "devices";
export const cold = new Mode("Cold", ["No", "Yes"]);
whenever(hallMotion.hasMotion, async () => { await sofaLamp.turnOnAsync(); await delayAsync("10 min"); sofaLamp.turnOff(); });
whenever(() => roomTemperature.temperature() < 18, () => { cold.set("Yes"); });
"#;
    let played = run(&past, &["sofaLamp", "hallMotion", "roomTemperature"], code);
    assert_eq!(times(&played, "lamp/1"), ["0 00:00 off", "0 12:00 on", "0 12:10 off"]);
    let mode: Vec<_> = played.rows["it/cold"]
        .steps
        .iter()
        .map(|step| (step.at.as_millisecond() - MONDAY, step.mode.clone().unwrap()))
        .collect();
    assert_eq!(mode, [(0, "No".into()), (13 * HOUR, "Yes".into())]);
}

#[test]
fn a_lamp_lives_through_what_its_plug_did() {
    let mut floor = device("floor", "floorLamp", DeviceKind::Light, Some("floor_lamp"), false);
    floor.rows[0].details.made_of = Some(vec!["plug/1".into()]);
    let plug = |is_on| device("plug", "plug", DeviceKind::Switch, Some("outlet"), is_on);
    let then = vec![(20 * HOUR, Then::Said(plug(true))), (21 * HOUR, Then::Said(plug(false)))];
    let past = past(1, vec![floor, plug(false)], then);
    let nothing = "import { floorLamp } from \"devices\"; floorLamp;";
    assert_eq!(times(&run(&past, &["floorLamp"], nothing), "floor/1"), ["0 00:00 off", "0 20:00 on", "0 21:00 off"]);
    let keeps = "import { keep, time } from \"home\"; import { floorLamp } from \"devices\";\n\
                 keep(floorLamp.isOn, () => time.isBetween(\"19:00\", \"22:00\"));";
    let played = run(&past, &["floorLamp"], keeps);
    assert_eq!(times(&played, "floor/1"), ["0 00:00 off", "0 19:00 on", "0 22:00 off"]);
    assert_eq!(played.rows["floor/1"].files.iter().collect::<Vec<_>>(), ["it"]);
    assert!(played.rows["plug/1"].files.is_empty(), "people read about the lamp");
}

/// A home with many devices that say something all the time, and a few automations that each only use some of them.
#[test]
#[ignore = "says how fast it is"]
fn a_week_with_many_values() {
    const DEVICES: i64 = 20;
    const FILES: i64 = 6;
    let of = |number: i64, degrees: f64| {
        let id = format!("room{number}");
        let mut told = device(&id, &id, DeviceKind::Sensor, Some("temperature"), true);
        (told.rows[0].is_on, told.rows[0].value, told.rows[0].unit) = (None, Some(degrees), Some("°C".into()));
        told
    };
    let steps = (0..60_000i64)
        .map(|number| (number * 7 * DAY / 60_000, Then::Said(of(number % DEVICES, 20. + (number % 41) as f64 / 10.))));
    let lamps = (0..FILES).map(|number| {
        let id = format!("lamp{number}");
        device(&id, &id, DeviceKind::Light, None, false)
    });
    let past = past(7, (0..DEVICES).map(|number| of(number, 21.)).chain(lamps).collect(), steps.collect());
    let files = (0..FILES).map(|number| RuleFile {
        name: format!("file{number}"),
        version: "1".into(),
        code: format!(
            "import {{ keep, celsius }} from \"home\"; import {{ lamp{number}, room{number} }} from \"devices\";\n\
             keep(lamp{number}.isOn, () => room{number}.temperature().celsius < 21);"
        ),
        devices: vec![format!("lamp{number}"), format!("room{number}")],
        ..RuleFile::default()
    });
    let files: Vec<_> = files.collect();
    let thread = std::thread::Builder::new().stack_size(4 * 1024 * 1024);
    let began = std::time::Instant::now();
    let played = thread.spawn(move || play(&past, files, Duration::from_secs(120))).unwrap().join().unwrap();
    println!("{} steps in {:?}, {:?}", played.rows["lamp1/1"].steps.len(), began.elapsed(), played.problems);
}
