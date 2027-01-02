//! Tests that files bring along.

use std::{sync::Arc, time::Duration};

use hub_automations::{Layout, RuleFile, TestHome, Told, try_out};
use hub_house_line::{Row, RulesTried};
use hub_protocol::house::DeviceKind;
use serde_json::json;

fn device(id: &str, name: &str, known_as: &str, rows: serde_json::Value) -> Told {
    let rows: Vec<Row> = serde_json::from_value(rows).unwrap();
    Told { id: id.into(), name: name.into(), known_as: known_as.into(), rows }
}

fn row(key: &str, name: &str, kind: &str, more: serde_json::Value) -> serde_json::Value {
    let mut row = json!({
        "key": key, "name": name, "kind": kind, "details": {}, "can": [], "careful": [], "reachable": true
    });
    row.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    row
}

/// Everything in it is some other way now than a test begins with.
fn home() -> TestHome {
    let can = ["on", "off", "level"];
    TestHome {
        devices: vec![
            device(
                "lamp",
                "Hall lamp",
                "hallLamp",
                json!([row(
                    "lamp/1",
                    "Hall lamp",
                    "light",
                    json!({
                        "is_on": true, "state": "on", "level": 10, "can": can
                    })
                )]),
            ),
            device(
                "sensor",
                "Hall sensor",
                "hallSensor",
                json!([row(
                    "sensor/1",
                    "Hall sensor",
                    "sensor",
                    json!({
                        "what": "motion", "is_on": true, "state": "detected", "reachable": false
                    })
                )]),
            ),
            device(
                "button",
                "Button",
                "hallButton",
                json!([row("button/1", "Button", "other", json!({ "what": "button" }))]),
            ),
            device(
                "outside",
                "Outside",
                "outside",
                json!([row(
                    "outside/1",
                    "Outside",
                    "sensor",
                    json!({
                        "what": "temperature", "value": 41, "unit": "°F"
                    })
                )]),
            ),
            device(
                "plug",
                "Heater",
                "heaterPlug",
                json!([row(
                    "plug/1",
                    "Heater",
                    "switch",
                    json!({
                        "what": "outlet", "is_on": true, "state": "on", "can": ["on", "off"]
                    })
                )]),
            ),
        ],
        place: Some((59.9, 10.7)),
        layout: Layout::default(),
        offset: Arc::new(|_| 60),
    }
}

fn file(name: &str, code: &str) -> RuleFile {
    let names = ["hallLamp", "hallSensor", "hallButton", "outside", "heaterPlug"];
    let devices: Vec<String> = names.into_iter().filter(|name| code.contains(name)).map(str::to_owned).collect();
    let uses = devices.join(", ");
    RuleFile {
        name: name.into(),
        version: "1".into(),
        code: format!(
            "import {{ at, celsius, computed, electricity, expect, keep, millimeters, observable, Mode, percent, \
             perKilowattHour, sun, tell, test, weather, whenever }} from \"home\";\n\
             import {{ {uses} }} from \"devices\";\n{code}"
        ),
        devices,
        ..RuleFile::default()
    }
}

fn run(files: &[RuleFile]) -> RulesTried {
    let about: Vec<String> = files.iter().map(|file| file.name.clone()).collect();
    let files = files.to_vec();
    // It needs more than a test has.
    let work = move || try_out(&home(), &files, &about, Duration::from_secs(20));
    std::thread::Builder::new().stack_size(4 * 1024 * 1024).spawn(work).unwrap().join().unwrap()
}

/// What is wrong with the only test of a file with this code.
fn problem(code: &str) -> Option<String> {
    let tried = run(&[file("hall", code)]);
    assert_eq!((tried.broken.len(), tried.tests.len()), (0, 1), "{tried:?}");
    tried.tests.into_iter().next().unwrap().problem.map(|problem| problem.words)
}

const HALL: &str = r#"
const isDark = () => sun.isDown();
keep(hallLamp.isOn, () => isDark() && !hallSensor.hasMotion.hasBeenFalseFor("5 min")());
"#;

#[test]
fn a_test_says_what_a_rule_does() {
    let code = HALL.to_owned()
        + r#"
test("When someone walks through the hall in the dark, the lamp is on until 5 minutes after the last motion", async (home) => {
  await home.waitUntilAsync("21:00");
  expect(!hallLamp.isOn());
  await home.setAsync(hallSensor.hasMotion, true);
  expect(hallLamp.isOn());
  await home.setAsync(hallSensor.hasMotion, false);
  await home.waitAsync("4 min");
  await home.setAsync(hallSensor.hasMotion, true);
  await home.setAsync(hallSensor.hasMotion, false);
  await home.waitAsync("4 min");
  expect(hallLamp.isOn());
  await home.waitAsync("1 min");
  expect(!hallLamp.isOn());
});
test("During the day it stays off", async (home) => {
  await home.waitUntilAsync("12:00");
  await home.setAsync(hallSensor.hasMotion, true);
  expect(!hallLamp.isOn());
});
test("In June it isn't dark at 21:00", async (home) => {
  await home.waitUntilAsync("21:00");
  await home.setAsync(hallSensor.hasMotion, true);
  expect(!hallLamp.isOn());
}, { on: "2027-06-21" });
test("When someone turns it off by hand, it stays off", async (home) => {
  await home.waitUntilAsync("21:00");
  await home.setAsync(hallSensor.hasMotion, true);
  await home.setAsync(hallLamp.isOn, false);
  expect(!hallLamp.isOn());
  await home.waitAsync("10 min");
  expect(!hallLamp.isOn());
});
test("When the lamp is back, it's on", async (home) => {
  await home.waitUntilAsync("21:00");
  await home.disconnectAsync(hallLamp);
  await home.setAsync(hallSensor.hasMotion, true);
  await home.reconnectAsync(hallLamp);
  expect(hallLamp.isOn());
});
"#;
    let began = std::time::Instant::now();
    let tried = run(&[file("hall", &code)]);
    eprintln!("{} tests in {:?}", tried.tests.len(), began.elapsed());
    assert_eq!(tried.broken, []);
    let problems: Vec<_> = tried.tests.iter().filter(|test| test.problem.is_some()).collect();
    assert!(problems.is_empty(), "{problems:#?}");
    assert_eq!(tried.tests.len(), 5);
    assert!(tried.tests[0].words.starts_with("When someone walks"));
    assert!(tried.tests[0].place.as_ref().unwrap().starts_with("rules/hall:"), "{:?}", tried.tests[0].place);
}

#[test]
fn a_test_that_fails_says_where_and_what_happened_before() {
    let code = HALL.replace("5 min", "2 min")
        + r#"
whenever(at("21:01"), () => tell("everyone", "Good night"));
test("It's on for five minutes", async (home) => {
  await home.waitUntilAsync("21:00");
  await home.setAsync(hallSensor.hasMotion, true);
  await home.setAsync(hallSensor.hasMotion, false);
  await home.waitAsync("5 min");
  expect(hallLamp.isOn());
});
"#;
    let tried = run(&[file("hall", &code)]);
    let problem = tried.tests[0].problem.clone().unwrap();
    assert_eq!((problem.words.as_str(), problem.clock.as_str()), ("This isn't true", "21:05"));
    let line = code.lines().position(|line| line.contains("expect(")).unwrap() + 3;
    assert!(problem.place.as_ref().unwrap().starts_with(&format!("rules/hall:{line}:")), "{problem:?}");
    let happened = [
        "21:00: Hall sensor: Has motion = yes",
        "21:00: Hall sensor: Has motion = no",
        "21:00: Hall lamp: on",
        "21:01: Message to everyone: Good night",
        "21:02: Hall lamp: off",
    ];
    assert_eq!(problem.happened, happened);
}

#[test]
fn a_test_can_do_what_happens_at_home() {
    let code = r#"
export const house = new Mode("House", ["Normal", "Vacation"]);
export const brightness = observable(percent(40), { label: "Brightness" });
keep(heaterPlug.isOn, () => house() === "Normal" && outside.temperature() < celsius(5));
whenever(hallButton.pressed, () => hallLamp.dimTo(brightness()));
whenever(() => outside.temperature() < celsius(-10), () => tell("Anna", "It's very cold"), { label: "Very cold" });
test("Everything", async (home) => {
  expect(outside.temperature().equals(celsius(20)));
  await home.setAsync(outside.temperature, celsius(-12));
  expect(outside.temperature() < celsius(-11.9) && outside.temperature() > celsius(-12.1));
  expect(heaterPlug.isOn());
  expect(home.messages.length === 1 && home.messages[0].to === "Anna");
  await home.setAsync(house, "Vacation");
  expect(!heaterPlug.isOn());
  await home.setAsync(brightness, percent(25));
  await home.happensAsync(hallButton.pressed);
  expect(hallLamp.isOn() && hallLamp.level().equals(percent(25)));
});
"#;
    assert_eq!(problem(code), None);
}

#[test]
fn a_test_can_choose_the_weather() {
    let code = r#"
const coming = weather.isWet.ahead("6 h");
const staysDry = computed(() => !weather.isWet() && !coming().some((change) => change.value));
keep(hallLamp.isOn, () => staysDry() && weather.temperature() > celsius(5));
test("The lamp is on while it's mild and dry, and off before it rains or when it's cold", async (home) => {
  await home.waitAsync("1 min");
  expect(hallLamp.isOn());
  await home.setWeatherAsync({ for: "8 h" }, { precipitation: millimeters(2), for: "1 h" }, { temperature: celsius(6) });
  expect(hallLamp.isOn());
  await home.waitAsync("3 h");
  expect(!hallLamp.isOn());
  await home.waitAsync("6 h");
  expect(hallLamp.isOn());
  await home.setWeatherAsync({ temperature: celsius(-3) });
  expect(!hallLamp.isOn());
});
"#;
    let tried = run(&[file("hall", code)]);
    assert_eq!((tried.broken, tried.tests[0].problem.clone()), (Vec::new(), None));
}

#[test]
fn a_test_can_choose_what_electricity_costs() {
    let code = r#"
keep(heaterPlug.isOn, () => electricity.isAmongCheapest("2 h"));
keep(hallLamp.isOn, () => electricity.isExpensive());
test("The water gets warm when electricity is cheap", async (home) => {
  await home.waitAsync("1 min");
  expect(heaterPlug.isOn());
  const [dear, cheap] = [perKilowattHour(3), perKilowattHour(0.5)];
  await home.setPricesAsync({ for: "5 h", price: dear }, { for: "3 h", price: cheap }, { price: perKilowattHour(1.5) });
  expect(!heaterPlug.isOn() && hallLamp.isOn() && electricity.price() > cheap);
  await home.waitAsync("6 h");
  expect(heaterPlug.isOn() && !hallLamp.isOn());
  await home.waitAsync("3 h");
  expect(!heaterPlug.isOn());
});
"#;
    let tried = run(&[file("hall", code)]);
    assert_eq!((tried.broken, tried.tests[0].problem.clone()), (Vec::new(), None));
}

#[test]
fn a_test_that_cannot_say_anything_fails() {
    let test = |body: &str| problem(&format!("{HALL}\ntest(\"Words\", async (home) => {{ {body} }});"));
    assert_eq!(test("await home.waitAsync(\"5 min\");").unwrap(), "This test has no `expect`, so it checks nothing.");
    assert_eq!(
        test("home.setAsync(hallSensor.hasMotion, true); expect(hallLamp.isOn());").unwrap(),
        "The step before this needs an `await`."
    );
    assert_eq!(
        test("expect(true); await new Promise(() => {});").unwrap(),
        "This waited for a week for something that didn't happen"
    );
    assert!(test("expect(hallLamp.level() > percent(10)); nothing();").unwrap().contains("nothing"));
    assert!(test("await home.disconnectAsync(hallLamp); expect(hallLamp.isOn());").unwrap().contains("unknown"));
    assert_eq!(
        test("await home.happensAsync(sun.sets);").unwrap(),
        "This happens when something else does. Set that, or wait until then."
    );
}

#[test]
fn a_file_that_does_not_start_is_known_before_it_runs_at_home() {
    let tried = run(&[file("hall", "hallLamp.isOn.nothing();")]);
    assert_eq!(tried.tests, []);
    assert!(tried.broken[0].0 == "hall" && tried.broken[0].1.contains("not a function"), "{tried:?}");
}

#[test]
fn a_private_file_can_be_tried_with_one_for_everyone() {
    let house = RuleFile {
        exports: vec!["house".into()],
        ..file("house", "export const house = new Mode(\"House\", [\"Normal\", \"Vacation\"]);")
    };
    let own = file(
        "mine",
        r#"import { house } from "./house";
keep(hallLamp.isOn, () => house() === "Vacation");
test("On a vacation, the lamp is on", async (home) => {
  expect(!hallLamp.isOn());
  await home.setAsync(house, "Vacation");
  expect(hallLamp.isOn());
});"#,
    );
    let own = RuleFile { imports: vec!["house".into()], is_private: true, seen_by: Some("anna".into()), ..own };
    let tried = run(&[house, own]);
    assert!(tried.broken.is_empty() && tried.tests.len() == 1 && tried.tests[0].problem.is_none(), "{tried:#?}");
}

#[test]
fn a_switch_on_the_wall_turns_off_the_plug_of_a_lamp() {
    let mut home = home();
    home.devices.push(Told {
        id: "floor".into(),
        name: "Floor lamp".into(),
        known_as: "floorLamp".into(),
        rows: vec![
            serde_json::from_value(row(
                "floor/1",
                "Floor lamp",
                "light",
                json!({ "is_on": true, "state": "on", "can": ["on", "off"], "details": { "made_of": ["plug/1"] } }),
            ))
            .unwrap(),
        ],
    });
    assert_eq!(home.devices.last().unwrap().rows[0].kind, DeviceKind::Light);
    let code = r#"
keep(floorLamp.isOn, () => sun.isDown());
test("It's on in the dark, until someone turns it off", async (home) => {
  await home.waitUntilAsync("21:00");
  expect(floorLamp.isOn() && heaterPlug.isOn());
  await home.setAsync(floorLamp.isOn, false);
  expect(!floorLamp.isOn() && !heaterPlug.isOn());
});"#;
    let mut file = file("floor", code);
    file.devices.push("floorLamp".into());
    file.code = file.code.replace("import { heaterPlug }", "import { heaterPlug, floorLamp }");
    let work = move || try_out(&home, &[file], &["floor".into()], Duration::from_secs(20));
    let tried = std::thread::Builder::new().stack_size(4 * 1024 * 1024).spawn(work).unwrap().join().unwrap();
    assert!(tried.broken.is_empty() && tried.tests[0].problem.is_none(), "{tried:#?}");
}
