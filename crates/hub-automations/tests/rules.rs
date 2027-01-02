//! Rules the way that the smart home runs them. The files are JavaScript here, as the hub sends them.

use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, mpsc},
    time::{Duration, Instant},
};

use hub_automations::{
    Acted, Around, Automations, ByHand, FileNow, Order, Origin, RuleFile, Shown, Told, appliance::see,
};
use hub_house_line::Row;
use hub_protocol::house::{Command, DeviceKind};
use serde_json::{Map, Value, json};

/// A home that writes down what the rules want.
#[derive(Clone, Default)]
struct Home(Arc<Mutex<Inner>>);

#[derive(Default)]
struct Inner {
    ordered: Vec<(u64, String, String, Option<Origin>)>,
    published: BTreeMap<String, Row>,
    saved: BTreeMap<String, Map<String, Value>>,
    told: Vec<String>,
    problems: Vec<String>,
    notes: Vec<String>,
    by_hand: BTreeMap<String, ByHand>,
    due: Vec<(String, Command)>,
}

impl Around for Home {
    fn order(&self, Order { id, row, command, stays_off, origin, .. }: Order) {
        let to = if command.to.is_null() { String::new() } else { format!(" {}", command.to) };
        let words = format!("{}{to}{}", command.name, if stays_off { ", stays off" } else { "" });
        self.0.lock().unwrap().ordered.push((id, row, words, origin));
    }
    fn stay_on(&self, _: &str, row: &str, time: Duration) {
        self.0.lock().unwrap().notes.push(format!("{row} for {} min", time.as_secs() / 60));
    }
    fn was_due(&self, row: &str, command: &Command) {
        self.0.lock().unwrap().due.push((row.into(), command.clone()));
    }
    fn publish(&self, _: &str, rows: Vec<Row>, _: Vec<Shown>) {
        self.0.lock().unwrap().published.extend(rows.into_iter().map(|row| (row.key.clone(), row)));
    }
    fn withdraw(&self, _: &str, keys: &[String]) {
        self.0.lock().unwrap().published.retain(|key, _| !keys.contains(key));
    }
    fn saved(&self, file: &str) -> Map<String, Value> {
        self.0.lock().unwrap().saved.get(file).cloned().unwrap_or_default()
    }
    fn save(&self, file: &str, name: &str, value: Option<Value>) {
        let mut inner = self.0.lock().unwrap();
        let all = inner.saved.entry(file.into()).or_default();
        match value {
            Some(value) => drop(all.insert(name.into(), value)),
            None => drop(all.remove(name)),
        }
    }
    fn by_hand(&self, row: &str, by_hand: Option<ByHand>) {
        let mut inner = self.0.lock().unwrap();
        match by_hand {
            Some(by_hand) => drop(inner.by_hand.insert(row.into(), by_hand)),
            None => drop(inner.by_hand.remove(row)),
        }
    }
    fn tell(&self, _: &str, whom: &str, words: &str) {
        self.0.lock().unwrap().told.push(format!("{whom}: {words}"));
    }
    fn log(&self, file: Option<&str>, is_error: bool, words: &str) {
        let mut inner = self.0.lock().unwrap();
        let line = format!("{}: {words}", file.unwrap_or("?"));
        if is_error { inner.problems.push(line) } else { inner.notes.push(line) }
    }
    fn offset(&self, _: i64) -> i32 {
        60
    }
}

impl Home {
    fn start(&self) -> Automations {
        Automations::start(self.clone()).unwrap()
    }

    /// Waits until everything that was said before has been dealt with.
    fn after(&self, rules: &Automations) -> Vec<FileNow> {
        let (done, now) = mpsc::channel();
        rules.overview(move |now| drop(done.send(now)));
        let now = now.recv_timeout(Duration::from_secs(20)).unwrap();
        // What came of the last one is done when the next question is answered.
        let (done, last) = mpsc::channel();
        rules.overview(move |_| {
            let _ = done.send(());
        });
        last.recv_timeout(Duration::from_secs(20)).unwrap();
        now
    }

    fn ordered(&self) -> Vec<String> {
        let all = std::mem::take(&mut self.0.lock().unwrap().ordered);
        all.into_iter().map(|(_, row, command, _)| format!("{row} {command}")).collect()
    }

    fn problems(&self) -> String {
        std::mem::take(&mut self.0.lock().unwrap().problems).join("\n")
    }

    fn wait_for(&self, is_so: impl Fn(&Inner) -> bool) {
        let begin = Instant::now();
        while !is_so(&self.0.lock().unwrap()) {
            assert!(begin.elapsed() < Duration::from_secs(20), "it never happened: {}", self.problems());
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

fn file(name: &str, imports: &[&str], devices: &[&str], code: &str) -> RuleFile {
    let all = |names: &[&str]| names.iter().map(|name| (*name).to_owned()).collect();
    RuleFile {
        name: name.into(),
        version: format!("{}", code.len()),
        code: code.into(),
        imports: all(imports),
        devices: all(devices),
        is_private: false,
        ..RuleFile::default()
    }
}

fn device(id: &str, known_as: &str, kind: DeviceKind, what: Option<&str>, is_on: bool, can: &[&str]) -> Told {
    let row = Row {
        key: format!("{id}/1"),
        name: id.into(),
        kind,
        what: what.map(str::to_owned),
        is_on: Some(is_on),
        can: can.iter().map(|name| (*name).to_owned()).collect(),
        reachable: true,
        ..Row::default()
    };
    Told { id: id.into(), name: id.into(), known_as: known_as.into(), rows: vec![row] }
}

fn lamp(is_on: bool) -> Told {
    device("lamp", "sofaLamp", DeviceKind::Light, None, is_on, &["on", "off"])
}

fn motion(is_on: bool) -> Told {
    device("motion", "hallMotion", DeviceKind::Sensor, Some("motion"), is_on, &[])
}

const HALL: &str = r#"
import { keep } from "home";
import { sofaLamp, hallMotion } from "devices";
keep(sofaLamp.isOn, () => hallMotion.hasMotion(), { label: "Light when someone comes" });
"#;

#[test]
fn a_rule_switches_a_lamp() {
    let home = Home::default();
    let rules = home.start();
    rules.hear(vec![lamp(false), motion(false)]);
    rules.files(vec![file("hall", &[], &["sofaLamp", "hallMotion"], HALL)]);
    let now = home.after(&rules);
    assert_eq!((home.problems(), now[0].problem.clone()), (String::new(), None));
    assert_eq!(home.ordered(), ["lamp/1 off"]);
    let rule = &now[0].rules[0];
    assert_eq!((&rule["kind"], &rule["label"]), (&json!("keep"), &json!("Light when someone comes")));
    assert!(rule["at"].as_str().unwrap().starts_with("rules/hall:4:"), "{rule}");
    assert_eq!(rule["because"][0]["row"], "motion/1");

    rules.hear(vec![motion(true)]);
    let now = home.after(&rules);
    assert_eq!(now[0].rules[0]["keeps"]["value"], true);
    let origin = home.0.lock().unwrap().ordered[0].3.clone().unwrap();
    assert_eq!(origin.file, "hall");
    assert_eq!(home.ordered(), ["lamp/1 on"]);

    // Somebody turns it off by hand, and the program starts again.
    rules.hear(vec![lamp(false)]);
    home.after(&rules);
    drop(rules);
    let rules = home.start();
    rules.files(vec![file("hall", &[], &["sofaLamp", "hallMotion"], HALL)]);
    home.after(&rules);
    rules.hear(vec![lamp(false), motion(true)]);
    home.after(&rules);
    assert!(home.ordered().is_empty(), "it stays as somebody has left it");
    rules.hear(vec![motion(false)]);
    home.after(&rules);
    assert_eq!(home.ordered(), ["lamp/1 off"]);
}

#[test]
fn a_mistake_stays_in_its_file() {
    let home = Home::default();
    let rules = home.start();
    rules.hear(vec![lamp(false), motion(true)]);
    rules.files(vec![
        file("typo", &[], &[], "import { keeep } from \"home\";"),
        file("throws", &[], &[], "export const guests = 1;\nnull.something;"),
        file("uses", &["throws"], &[], "import { guests } from \"./throws\";"),
        file("waits", &[], &[], "await new Promise(() => {});"),
        file("one", &["other"], &[], "import \"./other\";"),
        file("other", &["one"], &[], "import \"./one\";"),
        file("inside", &[], &[], "import { take } from \"inside\";"),
        file("hall", &[], &["sofaLamp", "hallMotion"], HALL),
    ]);
    let now = home.after(&rules);
    let problem = |name: &str| now.iter().find(|file| file.file == name).unwrap().problem.clone().unwrap_or_default();
    assert!(problem("typo").contains("keeep"), "{}", problem("typo"));
    assert!(problem("throws").contains("rules/throws:2:"), "{}", problem("throws"));
    assert!(problem("uses").contains("“throws”"), "{}", problem("uses"));
    assert!(problem("waits").contains("outside of a function"), "{}", problem("waits"));
    assert!(problem("one").contains("third file") && problem("other").contains("third file"));
    assert!(problem("inside").contains("inside"), "{}", problem("inside"));
    assert_eq!(problem("hall"), "");
    assert_eq!(home.ordered(), ["lamp/1 on"]);
}

#[test]
fn an_endless_loop_stops_only_its_own_file() {
    let home = Home::default();
    let rules = home.start();
    rules.hear(vec![lamp(false), motion(false)]);
    let endless = "import { whenever } from \"home\";\nimport { hallMotion } from \"devices\";\n\
                   whenever(hallMotion.hasMotion, () => { while (true); });";
    rules.files(vec![
        file("endless", &[], &["hallMotion"], endless),
        file("hall", &[], &["sofaLamp", "hallMotion"], HALL),
    ]);
    home.after(&rules);
    home.ordered();
    rules.hear(vec![motion(true)]);
    let now = home.after(&rules);
    assert!(now[0].problem.as_ref().unwrap().contains("more than 5 seconds"), "{:?}", now[0].problem);
    assert_eq!(home.ordered(), ["lamp/1 on"]);
}

#[test]
fn values_and_virtual_devices_are_there_for_everybody() {
    let home = Home::default();
    let rules = home.start();
    rules.hear(vec![lamp(false)]);
    let guests =
        "import { observable } from \"home\";\nexport const guests = observable(false, { label: \"We have guests\" });";
    let evening = "import { keep } from \"home\";\nimport { sofaLamp } from \"devices\";\nimport { guests } from \"./guests\";\nkeep(sofaLamp.isOn, guests);";
    let apart = "import { devices, Switch, whenever, tell } from \"home\";\n\
                 whenever(() => devices.of(Switch).some((one) => one.name === \"We have guests\" && one.isOn()), () => tell(\"everyone\", \"Guests\"));";
    let files = || {
        vec![
            file("evening", &["guests"], &["sofaLamp"], evening),
            file("guests", &[], &[], guests),
            file("apart", &[], &[], apart),
        ]
    };
    rules.files(files());
    home.after(&rules);
    assert_eq!(home.problems(), "");
    assert_eq!(home.0.lock().unwrap().published["guests/guests"].name, "We have guests");
    let (done, answer) = mpsc::channel();
    rules.act("guests/guests".into(), Command::new("on"), move |did| {
        let _ = done.send(did);
    });
    assert_eq!(answer.recv().unwrap(), Acted::Done);
    home.after(&rules);
    assert_eq!(home.ordered(), ["lamp/1 off", "lamp/1 on"]);
    assert_eq!(home.0.lock().unwrap().told, ["everyone: Guests"]);

    // It is still so after a restart, and nobody hears of it again.
    drop(rules);
    home.0.lock().unwrap().published.clear();
    let rules = home.start();
    assert!(!home.0.lock().unwrap().published["guests/guests"].reachable, "its file doesn't run yet");
    rules.files(files());
    rules.hear(vec![lamp(true)]);
    home.after(&rules);
    assert_eq!(home.0.lock().unwrap().published["guests/guests"].is_on, Some(true));
    assert!(home.ordered().is_empty());
    assert_eq!(home.0.lock().unwrap().told.len(), 1);
    rules.files(Vec::new());
    home.after(&rules);
    assert!(home.0.lock().unwrap().published.is_empty());
}

#[test]
fn code_waits_for_devices_and_for_time() {
    let home = Home::default();
    let rules = home.start();
    let mut gate = device("gate", "gate", DeviceKind::Cover, Some("gate"), false, &["open", "close"]);
    gate.rows[0].careful = vec!["open".into()];
    rules.hear(vec![lamp(false), gate]);
    // The hub writes `carry` after each `await`, so that the engine knows what the code after it belongs to.
    let code = r#"import { carry } from "compiled";
import { delayAsync, once } from "home";
import { sofaLamp, gate } from "devices";
once(() => true, async () => {
  await carry(sofaLamp.turnOnAsync());
  await carry(delayAsync("20 ms"));
  sofaLamp.turnOff();
  console.log("done", { gate: typeof gate.open });
  await carry(sofaLamp.turnOnAsync());
});"#;
    rules.files(vec![file("waits", &[], &["sofaLamp", "gate"], code)]);
    home.wait_for(|inner| !inner.ordered.is_empty());
    let (order, ..) = home.0.lock().unwrap().ordered[0].clone();
    rules.answered(order, None);
    home.wait_for(|inner| inner.ordered.len() == 3);
    assert_eq!(home.0.lock().unwrap().notes, ["waits: done {\"gate\":\"undefined\"}"]);
    let (order, ..) = home.0.lock().unwrap().ordered[2].clone();
    assert_eq!(home.ordered(), ["lamp/1 on", "lamp/1 off", "lamp/1 on"]);
    rules.answered(order, Some("The lamp didn't answer".into()));
    home.after(&rules);
    let problems = home.problems();
    assert!(problems.starts_with("waits: ") && problems.contains("The lamp didn't answer"), "{problems}");
}

#[test]
fn the_library_names_and_describes_devices() {
    let home = Home::default();
    let rules = home.start();
    let (done, names) = mpsc::channel();
    rules.names(vec!["Sofa lamp".into(), "Sofa lamp".into()], vec![], move |all| drop(done.send(all)));
    assert_eq!(names.recv().unwrap(), ["sofaLamp", "sofaLamp2"]);
    let (done, types) = mpsc::channel();
    rules.describe(vec![lamp(false)], move |described| drop(done.send(described.types)));
    assert!(types.recv().unwrap().contains("export declare const sofaLamp: Light;"));
}

#[test]
fn a_file_that_uses_a_device_starts_again_when_that_is_something_else() {
    let home = Home::default();
    let rules = home.start();
    let dims = "import { sofaLamp } from \"devices\";\nimport { DimmableLight } from \"home\";\nconsole.log(sofaLamp instanceof DimmableLight);";
    rules.files(vec![file("dims", &[], &["sofaLamp"], dims)]);
    home.after(&rules);
    rules.hear(vec![device("lamp", "sofaLamp", DeviceKind::Light, None, true, &["on", "off", "level"])]);
    home.after(&rules);
    assert_eq!(home.0.lock().unwrap().notes, ["dims: false", "dims: true"]);
}

#[test]
fn using_ends_what_it_began() {
    let home = Home::default();
    let rules = home.start();
    // What the hub makes of `using`.
    let code = r#"import usingCtx from "compiled/helpers/usingCtx";
const named = (name) => ({ [Symbol.dispose]() { console.log("end", name); } });
try {
  var _ = usingCtx();
  _.u(named("first"));
  _.u(null);
  _.u(named("second"));
  throw new Error("in between");
} catch (error) { _.e = error; } finally { _.d(); }"#;
    rules.files(vec![file("using", &[], &[], code)]);
    let now = home.after(&rules);
    assert!(now[0].problem.as_ref().is_some_and(|problem| problem.contains("in between")), "{:?}", now[0].problem);
    assert_eq!(home.0.lock().unwrap().notes, ["using: end second", "using: end first"]);
}

/// A lamp that can be dimmed.
fn dimmed(is_on: bool, level: f64) -> Told {
    let mut lamp = device("lamp", "sofaLamp", DeviceKind::Light, None, is_on, &["on", "off", "level"]);
    lamp.rows[0].level = Some(level);
    lamp
}

#[test]
fn how_bright_a_lamp_is_does_not_turn_it_on() {
    const NIGHT: &str = r#"
import { keep, percent } from "home";
import { sofaLamp, hallMotion } from "devices";
keep(sofaLamp.level, () => (hallMotion.hasMotion() ? percent(5) : percent(60)));
keep(sofaLamp.isOn, () => hallMotion.hasMotion());
"#;
    let home = Home::default();
    let rules = home.start();
    rules.hear(vec![dimmed(true, 100.), motion(false)]);
    rules.files(vec![file("night", &[], &["sofaLamp", "hallMotion"], NIGHT)]);
    home.after(&rules);
    assert_eq!(home.problems(), "");
    assert_eq!(home.ordered(), ["lamp/1 off", "lamp/1 level 60, stays off"]);
    // It hears first that it should be dark.
    rules.hear(vec![dimmed(false, 60.), motion(true)]);
    home.after(&rules);
    assert_eq!(home.ordered(), ["lamp/1 level 5", "lamp/1 on"]);
    rules.hear(vec![dimmed(true, 5.)]);
    rules.hear(vec![motion(false)]);
    home.after(&rules);
    assert_eq!(home.ordered(), ["lamp/1 off", "lamp/1 level 60, stays off"]);
    // This one didn't listen while it was off, and somebody turns it on at the wall.
    rules.hear(vec![dimmed(false, 5.)]);
    home.after(&rules);
    rules.hear(vec![dimmed(true, 5.)]);
    home.after(&rules);
    assert_eq!(home.ordered(), ["lamp/1 level 60, stays off"]);
}

#[test]
fn a_lamp_that_is_dimmed_in_the_app_is_on_by_hand() {
    const OFF: &str = r#"
import { keep } from "home";
import { sofaLamp } from "devices";
keep(sofaLamp.isOn, () => false);
"#;
    let home = Home::default();
    let rules = home.start();
    let by_hand = || home.0.lock().unwrap().by_hand.get("lamp/1").cloned();
    rules.hear(vec![dimmed(false, 60.)]);
    rules.files(vec![file("off", &[], &["sofaLamp"], OFF)]);
    home.after(&rules);
    rules.by_hand("lamp/1".into(), Command::to("level", 30));
    home.after(&rules);
    assert_eq!(by_hand().map(|held| held.wants.name), Some("off".into()));
    rules.by_hand("lamp/1".into(), Command::to("level", 0));
    home.after(&rules);
    assert!(by_hand().is_none());
}

#[test]
fn a_rule_can_turn_a_lamp_on_dimmed() {
    const DIM: &str = r#"
import { percent, whenever } from "home";
import { sofaLamp, hallMotion } from "devices";
whenever(() => hallMotion.hasMotion(), () => sofaLamp.dimTo(percent(20)));
"#;
    let home = Home::default();
    let rules = home.start();
    rules.hear(vec![dimmed(false, 60.), motion(true)]);
    rules.files(vec![file("dim", &[], &["sofaLamp", "hallMotion"], DIM)]);
    home.after(&rules);
    assert_eq!((home.problems(), home.ordered()), (String::new(), vec!["lamp/1 level 20".into(), "lamp/1 on".into()]));
}

#[test]
fn what_somebody_sets_by_hand_comes_first() {
    let home = Home::default();
    let rules = home.start();
    let by_hand = || home.0.lock().unwrap().by_hand.get("lamp/1").cloned();
    rules.hear(vec![lamp(false), motion(false)]);
    rules.files(vec![file("hall", &[], &["sofaLamp", "hallMotion"], HALL)]);
    home.after(&rules);
    let answer = |rules: &Automations| {
        let orders = std::mem::take(&mut home.0.lock().unwrap().ordered);
        orders.iter().for_each(|(order, ..)| rules.answered(*order, None));
        orders.into_iter().map(|(.., command, _)| command).collect::<Vec<_>>()
    };
    assert_eq!(answer(&rules), ["off"]);
    // In the app. In the night at the latest, the rule decides again.
    rules.by_hand("lamp/1".into(), Command::new("on"));
    rules.hear(vec![lamp(true)]);
    home.after(&rules);
    let held = by_hand().unwrap();
    assert!(held.until.is_some() && (held.file.as_str(), held.wants.name.as_str()) == ("hall", "off"));
    // Somebody comes, so it wants the same, and turns it off afterwards.
    rules.hear(vec![motion(true)]);
    home.after(&rules);
    assert_eq!((by_hand(), answer(&rules)), (None, vec!["on".into()]));
    rules.hear(vec![motion(false)]);
    home.after(&rules);
    assert_eq!(answer(&rules), ["off"]);
    // It says itself that it's off now, which is nobody's hand.
    rules.hear(vec![lamp(false)]);
    home.after(&rules);
    assert_eq!(by_hand(), None);
    // Back to automatic.
    rules.by_hand("lamp/1".into(), Command::new("on"));
    rules.automatic("lamp/1".into());
    home.after(&rules);
    assert_eq!((by_hand(), answer(&rules)), (None, vec!["off".into()]));
    // After a start it's still by hand.
    rules.by_hand("lamp/1".into(), Command::new("on"));
    home.after(&rules);
    drop(rules);
    home.0.lock().unwrap().by_hand.clear();
    let rules = home.start();
    rules.hear(vec![lamp(true), motion(false)]);
    rules.files(vec![file("hall", &[], &["sofaLamp", "hallMotion"], HALL)]);
    home.after(&rules);
    assert!(by_hand().is_some() && home.ordered().is_empty());
    // Somebody uses the switch on the wall.
    rules.hear(vec![lamp(false)]);
    home.after(&rules);
    assert_eq!(by_hand(), None);
    rules.hear(vec![lamp(true)]);
    home.after(&rules);
    assert!(by_hand().is_some() && home.ordered().is_empty());
    assert_eq!(home.problems(), "");
}

#[test]
fn a_rule_says_how_long_a_hand_counts() {
    const CELLAR: &str = r#"
import { keep } from "home";
import { sofaLamp } from "devices";
keep(sofaLamp.isOn, () => false, { byHand: "1 s" });
"#;
    let home = Home::default();
    let rules = home.start();
    rules.hear(vec![lamp(false)]);
    rules.files(vec![file("cellar", &[], &["sofaLamp"], CELLAR)]);
    home.after(&rules);
    assert_eq!(home.ordered(), ["lamp/1 off"]);
    rules.by_hand("lamp/1".into(), Command::new("on"));
    home.wait_for(|inner| !inner.by_hand.is_empty());
    home.wait_for(|inner| !inner.ordered.is_empty() && inner.by_hand.is_empty());
    assert_eq!((home.ordered(), home.problems()), (vec!["lamp/1 off".into()], String::new()));
}

/// A lamp that these devices control, next to them.
fn floor_lamp(parts: &[&Told]) -> Vec<Told> {
    let rows: Vec<&Row> = parts.iter().flat_map(|part| &part.rows).collect();
    let mut told = device("floor", "floorLamp", DeviceKind::Light, Some("floor_lamp"), false, &[]);
    told.rows[0].details.made_of = Some(rows.iter().map(|row| row.key.clone()).collect());
    told.rows[0] = see(&told.rows[0], &rows);
    parts.iter().map(|part| (*part).clone()).chain([told]).collect()
}

fn bulb(id: &str, is_on: bool, reachable: bool) -> Told {
    let mut told = device(id, id, DeviceKind::Light, None, is_on, &["on", "off", "level"]);
    (told.rows[0].level, told.rows[0].reachable) = (Some(100.), reachable);
    told
}

fn socket(is_on: bool) -> Told {
    device("socket", "socket", DeviceKind::Switch, Some("outlet"), is_on, &["on", "off"])
}

const FLOOR: &str = r#"
import { keep, percent } from "home";
import { floorLamp, hallMotion } from "devices";
keep(floorLamp.isOn, () => hallMotion.hasMotion());
keep(floorLamp.level, () => percent(20));
"#;

#[test]
fn a_rule_about_a_lamp_goes_to_what_controls_it() {
    let home = Home::default();
    let rules = home.start();
    let by_hand = || home.0.lock().unwrap().by_hand.keys().cloned().collect::<Vec<_>>();
    let ordered = |rules: &Automations| {
        let orders = std::mem::take(&mut home.0.lock().unwrap().ordered);
        orders.iter().for_each(|(order, ..)| rules.answered(*order, None));
        orders.into_iter().map(|(_, row, command, _)| format!("{row} {command}")).collect::<Vec<_>>()
    };
    // Two bulbs behind a plug, and one of them is gone.
    rules.hear(
        [floor_lamp(&[&socket(true), &bulb("one", true, true), &bulb("two", true, false)]), vec![motion(false)]]
            .concat(),
    );
    rules.files(vec![file("floor", &[], &["floorLamp", "hallMotion"], FLOOR)]);
    home.after(&rules);
    assert_eq!(home.problems(), "");
    assert_eq!(ordered(&rules), ["one/1 off", "one/1 level 20, stays off"], "the bulbs need the plug");
    rules.hear(floor_lamp(&[&socket(true), &bulb("one", false, true), &bulb("two", true, true)]));
    home.after(&rules);
    assert_eq!(ordered(&rules), ["two/1 off", "two/1 level 20, stays off"], "it's back");
    // Somebody has turned off the plug meanwhile.
    rules.hear(floor_lamp(&[&socket(false), &bulb("one", false, false), &bulb("two", false, false)]));
    rules.hear(vec![motion(true)]);
    home.after(&rules);
    assert_eq!(ordered(&rules), ["socket/1 on"]);
    rules.hear(floor_lamp(&[&socket(true), &bulb("one", true, true), &bulb("two", true, true)]));
    home.after(&rules);
    assert_eq!(ordered(&rules), ["one/1 level 20", "one/1 on", "two/1 level 20", "two/1 on"]);
    assert_eq!(by_hand(), Vec::<String>::new());

    // By hand, in the app and at one of the bulbs.
    rules.by_hand("floor/1".into(), Command::new("off"));
    home.after(&rules);
    assert_eq!(by_hand(), ["one/1", "two/1"]);
    rules.automatic("floor/1".into());
    home.after(&rules);
    assert_eq!((by_hand(), ordered(&rules).len()), (Vec::new(), 4));
}

#[test]
fn another_bulb_does_what_the_old_one_did() {
    const ALWAYS: &str = r#"
import { keep } from "home";
import { floorLamp } from "devices";
keep(floorLamp.isOn, () => true);
"#;
    let home = Home::default();
    let rules = home.start();
    rules.hear(floor_lamp(&[&bulb("one", false, true)]));
    rules.files(vec![file("floor", &[], &["floorLamp"], ALWAYS)]);
    home.after(&rules);
    assert_eq!(home.ordered(), ["one/1 on"]);
    rules.hear(floor_lamp(&[&bulb("one", true, true)]));
    rules.hear(floor_lamp(&[&bulb("two", false, true)]));
    home.after(&rules);
    assert_eq!(home.ordered(), ["two/1 on"], "the old one stays as it is");
    // Now something else can have the old one. The lamp is gone, and its bulb is free as well.
    rules.by_hand("one/1".into(), Command::new("off"));
    rules.gone(vec!["floor".into()]);
    rules.by_hand("two/1".into(), Command::new("off"));
    home.after(&rules);
    assert!(home.0.lock().unwrap().by_hand.is_empty() && home.ordered().is_empty());
}

#[test]
fn code_tells_a_lamp_once() {
    const ONCE: &str = r#"
import { whenever } from "home";
import { floorLamp, hallMotion } from "devices";
whenever(hallMotion.hasMotion, async () => { await floorLamp.turnOnAsync(); console.log("It's on"); });
"#;
    let home = Home::default();
    let rules = home.start();
    rules.hear([floor_lamp(&[&bulb("one", false, true), &bulb("two", false, true)]), vec![motion(false)]].concat());
    rules.files(vec![file("once", &[], &["floorLamp", "hallMotion"], ONCE)]);
    rules.hear(vec![motion(true)]);
    home.after(&rules);
    let orders = std::mem::take(&mut home.0.lock().unwrap().ordered);
    assert_eq!(orders.iter().map(|(_, row, ..)| row.as_str()).collect::<Vec<_>>(), ["one/1", "two/1"]);
    rules.answered(orders[0].0, Some("It doesn't answer".into()));
    home.after(&rules);
    assert!(home.0.lock().unwrap().notes.is_empty(), "the other one may still do it");
    rules.answered(orders[1].0, None);
    home.wait_for(|inner| inner.notes.iter().any(|note| note.contains("It's on")));
    assert_eq!(home.problems(), "");
    // Without anything that controls it, it can't do that.
    rules.hear([floor_lamp(&[]), vec![motion(false)]].concat());
    home.after(&rules);
}

/// Cold, with a heater that is off.
fn cold_room() -> Vec<Told> {
    let sensor = device("sensor", "atticSensor", DeviceKind::Sensor, Some("temperature"), false, &[]);
    let warm = Row { value: Some(18.0), unit: Some("°C".into()), is_on: None, ..sensor.rows[0].clone() };
    vec![
        Told { rows: vec![warm], ..sensor },
        device("heater", "atticHeater", DeviceKind::Switch, None, false, &["on", "off"]),
    ]
}

const ATTIC: &str = r#"
import { celsius, RoomThermostat } from "home";
import { atticSensor, atticHeater } from "devices";
export const attic = new RoomThermostat("Attic", { sensors: [atticSensor], heatWith: [atticHeater], target: celsius(18) });
"#;

#[test]
fn what_is_planned_for_a_virtual_device_happens_as_if_by_hand() {
    // The target is what an automation wants, until the plan is due.
    const KEPT: &str = r#"
import { celsius, keep } from "home";
import { attic } from "./attic";
keep(attic.targetTemperature, () => celsius(17), { label: "Nobody is up there" });
"#;
    let home = Home::default();
    let rules = home.start();
    rules.hear(cold_room());
    let files =
        || vec![file("attic", &[], &["atticSensor", "atticHeater"], ATTIC), file("kept", &["attic"], &[], KEPT)];
    rules.files(files());
    home.after(&rules);
    let attic = || home.0.lock().unwrap().published.values().next().cloned().unwrap();
    assert_eq!((home.problems(), attic().target), (String::new(), Some(17.0)));
    let plan = |at: jiff::Timestamp| Command::to("later", json!({ "at": at.to_string(), "do": "target", "to": 21 }));
    let act = |rules: &Automations, command: Command| {
        let (done, did) = mpsc::channel();
        rules.act(attic().key, command, move |does| {
            let _ = done.send(does);
        });
        did.recv_timeout(Duration::from_secs(20)).unwrap()
    };
    let soon = jiff::Timestamp::now() + Duration::from_secs(2);
    assert_eq!(act(&rules, plan(soon)), Acted::Done);
    home.after(&rules);
    assert_eq!(attic().details.later.len(), 1, "{:?}", attic().details);
    assert!(attic().details.later[0].is_planned);
    // It holds over a start, and isn't by hand before its time.
    drop(rules);
    assert!(home.0.lock().unwrap().by_hand.is_empty());
    let rules = home.start();
    rules.hear(cold_room());
    rules.files(files());
    home.after(&rules);
    assert_eq!((attic().details.later.len(), attic().target), (1, Some(17.0)));
    home.wait_for(|inner| !inner.due.is_empty());
    home.after(&rules);
    assert_eq!((attic().target, attic().details.later.len()), (Some(21.0), 0));
    let (key, due) = (attic().key, std::mem::take(&mut home.0.lock().unwrap().due));
    assert_eq!(due, [(key.clone(), Command::to("target", 21))]);
    assert_eq!(home.0.lock().unwrap().by_hand[&key].file, "kept");
    assert_eq!(home.problems(), "");
}

#[test]
fn a_room_goes_by_what_the_hub_has_learned() {
    let home = Home::default();
    let rules = home.start();
    rules.hear(cold_room());
    rules.files(vec![file("attic", &[], &["atticSensor", "atticHeater"], ATTIC)]);
    home.after(&rules);
    let attic = || home.0.lock().unwrap().published.values().next().cloned().unwrap();
    let at = jiff::Timestamp::now() + Duration::from_secs(10 * 3600);
    let plan = Command::to("later", json!({ "at": at.to_string(), "do": "target", "to": 21 }));
    rules.act(attic().key, plan, |_| ());
    home.after(&rules);
    // In hours before the time. Without anything learned, it's 1 °C in an hour.
    let early = || (at - attic().details.later[0].starts.unwrap()).as_secs_f64() / 3600.0;
    assert!((early() - 3.0).abs() < 0.01, "{}", early());
    let learned = |gain: f64| BTreeMap::from([(attic().key, json!({ "heat": { "gain": gain, "loss": 0 } }))]);
    rules.learned(learned(2.0));
    home.after(&rules);
    assert!((early() - 1.5).abs() < 0.01, "{}", early());
    // Another version of its file knows it from the beginning.
    rules.files(vec![file("attic", &[], &["atticSensor", "atticHeater"], &format!("{ATTIC}\n"))]);
    home.after(&rules);
    assert!((early() - 1.5).abs() < 0.01, "{}", early());
    rules.learned(BTreeMap::new());
    home.after(&rules);
    assert!((early() - 3.0).abs() < 0.01, "{}", early());
    assert_eq!((home.problems(), home.ordered()), (String::new(), vec!["heater/1 off".into()]));
}
