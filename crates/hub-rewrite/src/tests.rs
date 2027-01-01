use hub_typescript::compile;

use super::*;

const TYPES: &str =
    "import type { AdjustableBlind, BatteryPowered, Button, ContactSensor, DimmableLight, Gate, Light, Lock, \
MotionSensor, Plug, WhiteLight } from \"home\";

/** Wall button */
export declare const wallButton: BatteryPowered & { readonly button1: Button; readonly button2: Button };
/** Desk button */
export declare const deskButton: Button;
/** Hall sensor */
export declare const hallSensor: MotionSensor & BatteryPowered;
/** Hall lamp */
export declare const hallLamp: DimmableLight;
/** Lamp by the stairs */
export declare const stairsLamp: Light;
/** Lamp on the landing */
export declare const landingLamp: Light;
/** Reading lamp */
export declare const readingLamp: WhiteLight;
/** Garden blinds */
export declare const gardenBlinds: AdjustableBlind;
/** Garage */
export declare const garage: Gate;
/** Light */
export declare const light: Plug;
/** Front door */
export declare const frontDoor: Lock;
/** Window */
export declare const window: ContactSensor;
";

fn names() -> Vec<Name> {
    let name = |name: &str, called: &str, things: &[&str]| Name {
        name: name.into(),
        called: called.into(),
        things: things.iter().map(|&thing| thing.into()).collect(),
    };
    vec![
        name("event.wall_button_1", "Button (1)", &["wallButton.button1"]),
        name("event.wall_button_2", "Button (2)", &["wallButton.button2"]),
        name("event.desk", "Desk", &["deskButton"]),
        name("binary_sensor.hall", "Occupancy", &["hallSensor"]),
        name("light.hall", "Hall lamp", &["hallLamp"]),
        name("light.upstairs", "Upstairs", &["stairsLamp", "landingLamp"]),
        name("light.reading", "Reading", &["readingLamp"]),
        name("cover.garden", "Garden", &["gardenBlinds"]),
        name("cover.garage", "Garage", &["garage"]),
        name("switch.light", "Light", &["light"]),
        name("0f0f", "Light", &["light"]),
        name("lock.front", "Front door", &["frontDoor"]),
        name("binary_sensor.window", "Window", &["window"]),
    ]
}

fn read(code: &str) -> Option<Written> {
    let written = try_read(code).ok()?;
    if let Err(mistakes) = compile(&written.code, |_| false) {
        panic!("{mistakes:?} in\n{}", written.code);
    }
    Some(written)
}

fn try_read(code: &str) -> Result<Written, Unknown> {
    rewrite(code, &names(), &Home::read(TYPES))
}

/// What is written below the two lines that import something.
fn body(code: &str) -> (String, String) {
    let Written { code, about } = read(code).unwrap_or_else(|| panic!("not understood:\n{code}"));
    (code.split_once("\n\n").unwrap().1.trim_end().into(), about)
}

const MOTION: &str = "- id: '1'
  alias: Hall
  use_blueprint:
    path: homeassistant/motion_light.yaml
    input:
      motion_entity: binary_sensor.hall
      light_target:
        entity_id: light.hall

# The blueprint homeassistant/motion_light.yaml:
blueprint:
  name: Motion-activated Light
  domain: automation
  input:
    motion_entity:
      name: Motion Sensor
    light_target:
      name: Light
    no_motion_wait:
      name: Wait time
      default: 120
mode: restart
max_exceeded: silent
triggers:
  trigger: state
  entity_id: !input motion_entity
  from: \"off\"
  to: \"on\"
actions:
  - alias: \"Turn on the light\"
    action: light.turn_on
    target: !input light_target
  - alias: \"Wait until there is no motion from device\"
    wait_for_trigger:
      trigger: state
      entity_id: !input motion_entity
      from: \"on\"
      to: \"off\"
  - alias: \"Wait the number of seconds that has been set\"
    delay: !input no_motion_wait
  - alias: \"Turn off the light\"
    action: light.turn_off
    target: !input light_target
";

#[test]
fn a_light_that_is_on_while_somebody_moves_is_one_rule() {
    let written = read(MOTION).unwrap();
    assert_eq!(
        written.code,
        "import { keep } from \"home\";\nimport { hallLamp, hallSensor } from \"devices\";\n\nconst isStill = \
         hallSensor.hasMotion.hasBeenFalseFor(\"2 min\");\n\nkeep(hallLamp.isOn, () => !isStill());\n"
    );
    assert_eq!(
        written.about,
        "Turns on “Hall lamp” when “Hall sensor” notices motion, and off after 2 minutes without motion."
    );
    // The same with two triggers, at night, for several lamps.
    let (code, about) = body(
        "- alias: Stairs
  triggers:
  - {trigger: state, entity_id: binary_sensor.hall, to: 'on', id: moves}
  - {trigger: state, entity_id: binary_sensor.hall, to: 'off', for: {minutes: 5}, id: still}
  conditions:
  - {condition: sun, after: sunset, before: sunrise}
  actions:
  - if: [{condition: trigger, id: moves}]
    then: [{action: light.turn_on, target: {entity_id: light.upstairs}}]
    else: [{action: light.turn_off, target: {entity_id: light.upstairs}}]",
    );
    assert_eq!(
        code,
        "const upstairs = [stairsLamp, landingLamp];\n\nconst isStill = hallSensor.hasMotion.hasBeenFalseFor(\"5 min\");\n\n\
         for (const light of upstairs) keep(light.isOn, () => sun.isDown() && !isStill());"
    );
    assert_eq!(
        about,
        "If the sun is down: turns on “Upstairs” when “Hall sensor” notices motion, and off after 5 minutes without motion."
    );
    // With a brightness, and a trigger of the newer kind.
    let (code, _) = body(
        "- mode: restart
  triggers: [{trigger: motion.detected, target: {entity_id: binary_sensor.hall}}]
  actions:
  - {action: light.turn_on, target: {entity_id: light.hall}, data: {brightness_pct: 40}}
  - delay: '00:10:00'
  - {action: light.turn_off, target: {entity_id: light.hall}}",
    );
    assert!(code.contains("hasBeenFalseFor(\"10 min\")") && code.ends_with("keep(hallLamp.level, () => percent(40));"));
}

/// Two buttons with the same and with other gestures, and a template that asks which one it was.
fn remote(first: &str, second: &str, held: &str) -> String {
    let toggles = |what: &str| match what {
        "" => "[]".to_owned(),
        what => format!(
            "\n      - action: light.toggle\n        metadata: {{}}\n        target:\n          entity_id: {what}\n        data: {{}}"
        ),
    };
    format!(
        "- id: '2'
  alias: Upstairs
  use_blueprint:
    path: someone/dual-button.yaml
    input:
      button1_event:
      - event.wall_button_1
      button2_event:
      - event.wall_button_2
      button1_single: {}
      button2_single: {}
      button2_long: {}

# The blueprint someone/dual-button.yaml:
blueprint:
  name: Two buttons
  input:
    first:
      name: First button
      input:
        button1_event: {{selector: {{entity: {{multiple: true}}}}}}
        button1_single: {{default: []}}
        button1_double: {{default: []}}
    second:
      name: Second button
      input:
        button2_event: {{default: []}}
        button2_single: {{default: []}}
        button2_long: {{default: []}}
mode: single
max_exceeded: silent
trigger:
- platform: state
  entity_id: !input button1_event
  id: first
- platform: state
  entity_id: !input button2_event
  id: second
condition:
- \"{{{{ trigger.from_state is not none and trigger.from_state.state not in ['unavailable', 'unknown'] }}}}\"
action:
- variables:
    kind: \"{{{{ trigger.to_state.attributes.event_type }}}}\"
- choose:
  - conditions: \"{{{{ trigger.id == 'first' and kind in ['multi_press_1', 'single_press'] }}}}\"
    sequence: !input button1_single
  - conditions:
    - condition: trigger
      id: first
    - \"{{{{ kind == 'multi_press_2' }}}}\"
    sequence: !input button1_double
  - conditions:
    - condition: trigger
      id: [second]
    - condition: template
      value_template: >-
        {{{{ kind == 'multi_press_1' }}}}
    sequence: !input button2_single
  - conditions: \"{{{{ trigger.id == 'second' and kind == 'long_press' }}}}\"
    sequence: !input button2_long
  - conditions: \"{{{{ kind in ['multi_press_2', 'long_press'] }}}}\"
    sequence:
    - repeat:
        while: \"{{{{ not wait.completed }}}}\"
        sequence:
        - !input button1_double
        - wait_for_trigger: [{{trigger: state, entity_id: !input button2_event}}]
          timeout: 1
",
        toggles(first),
        toggles(second),
        toggles(held)
    )
}

#[test]
fn a_button_turns_lamps_on_and_off() {
    let written = read(&remote("light.upstairs", "light.upstairs", "")).unwrap();
    assert_eq!(
        written.code,
        "import { anyOf, toggleAll, whenever } from \"home\";\nimport { landingLamp, stairsLamp, wallButton } from \
         \"devices\";\n\nconst upstairs = [stairsLamp, landingLamp];\n\nwhenever(anyOf(wallButton.button1.pressed, \
         wallButton.button2.pressed), () => toggleAll(upstairs));\n"
    );
    assert_eq!(written.about, "Turns “Upstairs” on or off when someone presses “Wall button”.");
    let (code, about) = body(&remote("light.hall", "", "light.reading"));
    assert_eq!(
        code,
        "whenever(wallButton.button1.pressed, () => hallLamp.toggle());\n\nwhenever(wallButton.button2.heldDown, () => \
         readingLamp.toggle());"
    );
    assert_eq!(
        about,
        "Turns “Hall lamp” on or off when someone presses button 1 of “Wall button”. Turns “Reading lamp” on or off when \
         someone holds button 2 of “Wall button” down."
    );
    assert_eq!(
        read(&remote("", "light.hall", "light.reading")),
        None,
        "a long press would do what a short one does, too"
    );
}

#[test]
fn a_button_in_the_ways_that_people_write_it() {
    let trigger = |trigger: &str, more: &str| {
        let action = "{action: homeassistant.toggle, target: {entity_id: switch.light}}";
        read(&format!("- triggers: [{trigger}]\n{more}  actions: [{action}]")).map(|written| written.code)
    };
    let pressed = "import { whenever } from \"home\";\nimport { deskButton, light as lightDevice } from \"devices\";\n\n\
                   whenever(deskButton.pressed, () => lightDevice.toggle());\n";
    for how in [
        "{trigger: state, entity_id: event.desk}",
        "{trigger: state, entity_id: event.desk, not_from: [unavailable], not_to: [unavailable, unknown]}",
        "{platform: state, entity_id: [event.desk], attribute: event_type, to: multi_press_1}",
        "{trigger: event.received, target: {entity_id: event.desk}, options: {event_type: [single_press]}}",
        "{trigger: button.pressed, target: {entity_id: event.desk}, options: {press_count: '1'}}",
    ] {
        assert_eq!(trigger(how, "").as_deref(), Some(pressed), "{how}");
    }
    let asks =
        "  conditions: [{condition: state, entity_id: event.desk, attribute: event_type, state: initial_press}]\n";
    assert_eq!(trigger("{trigger: state, entity_id: event.desk}", asks).as_deref(), Some(pressed));
    let twice = trigger("{trigger: button.pressed, target: {entity_id: event.desk}, options: {press_count: 2}}", "");
    assert!(twice.unwrap().contains("deskButton.pressedTwice"));
    assert_eq!(
        trigger("{trigger: button.pressed, target: {entity_id: event.desk}, options: {press_count: 3}}", ""),
        None
    );
    assert_eq!(trigger("{trigger: button.pressed, target: {area_id: hall}}", ""), None);
}

#[test]
fn times_and_the_sun() {
    let (code, about) = body(
        "- triggers:
  - {trigger: time, at: ['07:00:00', '8:30'], weekday: [mon, tue, wed, thu, fri]}
  conditions:
  - condition: state
    entity_id: binary_sensor.window
    state: 'off'
  actions:
  - {action: cover.set_cover_position, target: {entity_id: cover.garden}, data: {position: 50}}
  - {action: light.turn_on, target: {entity_id: light.reading}, data: {color_temp_kelvin: 2700, brightness: 128, transition: 2}}",
    );
    assert_eq!(
        code,
        "whenever(anyOf(at(\"07:00\", { on: [\"Monday\", \"Tuesday\", \"Wednesday\", \"Thursday\", \"Friday\"] }), at(\"08:30\", { \
         on: [\"Monday\", \"Tuesday\", \"Wednesday\", \"Thursday\", \"Friday\"] })), () => {\n  if (!window.isOpen()) {\n    \
         gardenBlinds.position.set(percent(50));\n    readingLamp.whiteness.set(kelvin(2700));\n    \
         readingLamp.dimTo(percent(50));\n  }\n});"
    );
    assert_eq!(
        about,
        "Moves “Garden blinds” to 50%, sets “Reading lamp” to 2700 K and turns on “Reading lamp” at 50% at 07:00 on weekdays \
         or at 08:30 on weekdays, if “Window” is closed."
    );
    let (code, about) = body(
        "- triggers:
  - {trigger: sun, event: sunset, offset: 0}
  - {trigger: state, entity_id: switch.light, to: 'off', for: '00:30:00'}
  conditions: [{condition: time, after: '15:00:00', before: '23:00:00'}]
  mode: restart
  actions:
  - {action: light.turn_on, target: {entity_id: light.hall}}
  - delay: {hours: 1}
  - condition: state
    entity_id: binary_sensor.hall
    state: 'off'
  - {action: light.turn_off, target: {entity_id: light.hall}}
  - {action: lock.lock, target: {entity_id: lock.front}}",
    );
    assert_eq!(
        code,
        "whenever(anyOf(sun.sets, lightDevice.isOn.hasBeenFalseFor(\"30 min\").becameTrue), async () => {\n  if \
         (time.isBetween(\"15:00\", \"23:00\")) {\n    hallLamp.turnOn();\n    await delayAsync(\"1 h\");\n    if \
         (!hallSensor.hasMotion()) {\n      hallLamp.turnOff();\n      frontDoor.lock();\n    }\n  }\n}, { ifRunning: \
         \"restart\" });"
    );
    assert_eq!(
        about,
        "Turns on “Hall lamp”, waits 1 hour, then turns off “Hall lamp” and locks “Front door” if “Hall sensor” notices no \
         motion when the sun sets or “Light” has been off for 30 minutes, if it's between 15:00 and 23:00."
    );
}

#[test]
fn nothing_is_written_that_was_not_understood() {
    let with = |trigger: &str, action: &str| {
        let written = try_read(&format!("- triggers: [{trigger}]\n  actions: [{action}]"));
        written.err().map(|what| what.to_string())
    };
    let (at, off) = ("{trigger: time, at: '22:00'}", "{action: light.turn_off, target: {entity_id: light.hall}}");
    assert_eq!(with(at, off), None);
    assert_eq!(with("{trigger: device, domain: switch, type: turned_on, device_id: a, entity_id: 0f0f}", off), None);
    for (trigger, what) in [
        ("{trigger: time, at: input_datetime.evening}", "trigger time"),
        ("{trigger: sun, event: sunset, offset: '-00:30:00'}", "trigger sun"),
        ("{trigger: numeric_state, entity_id: sensor.air, above: 20}", "trigger numeric_state"),
        ("{trigger: state, entity_id: binary_sensor.not_here, to: 'on'}", "a binary_sensor that isn't here"),
        ("{trigger: state, entity_id: light.upstairs, to: 'on'}", "trigger state"),
        ("{trigger: homeassistant, event: start}", "trigger homeassistant"),
        ("", "combination of steps"),
    ] {
        assert_eq!(with(trigger, off).as_deref(), Some(what), "{trigger}");
    }
    for (action, what) in [
        ("{action: cover.open_cover, target: {entity_id: cover.garage}}", "action cover.open_cover"),
        ("{action: lock.unlock, target: {entity_id: lock.front}}", "action lock.unlock"),
        (
            "{action: light.turn_on, target: {entity_id: light.upstairs}, data: {brightness_pct: 20}}",
            "action light.turn_on",
        ),
        ("{action: light.turn_on, target: {entity_id: light.hall}, data: {effect: colorloop}}", "action light.turn_on"),
        ("{action: light.turn_off, target: {area_id: hall}}", "action light.turn_off"),
        ("{action: notify.to_bob, data: {message: Hello}}", "action notify"),
        ("{repeat: {count: 3, sequence: [{action: light.toggle, target: {entity_id: light.hall}}]}}", "action repeat"),
        (
            "{wait_template: \"{{ is_state('light.hall', 'on') }}\"}, \
             {action: light.turn_off, target: {entity_id: light.hall}}",
            "action wait_template",
        ),
        (
            "{if: [\"{{ is_state('light.hall', 'on') }}\"], \
             then: [{action: light.turn_off, target: {entity_id: light.hall}}]}",
            "condition template",
        ),
        ("{if: [\"{{ is_state('light.hall', 'on') }}\"], then: []}", "combination of steps"),
        ("", "combination of steps"),
    ] {
        assert_eq!(with(at, action).as_deref(), Some(what), "{action}");
    }
    // Here, the second one ends the wait of the first.
    let waits = "- mode: restart
  triggers:
  - {trigger: state, entity_id: switch.light, to: 'on', id: a}
  - {trigger: state, entity_id: switch.light, to: 'off', id: b}
  actions:
  - choose:
    - conditions: [{condition: trigger, id: a}]
      sequence: [{delay: 60}, {action: light.turn_on, target: {entity_id: light.hall}}]
    default: [{action: light.turn_off, target: {entity_id: light.hall}}]";
    assert_eq!(try_read(waits), Err(Unknown::Together));
    assert!(read(&waits.replace("{delay: 60}, ", "")).is_some());
}
