//! Scenes that people make: which devices can be in one, how each of them will be, and whether everything is like that.

use hub_protocol::house::{Command, Device, DeviceKind, InScene, Layout, SetScene};
use hub_words::Region;
use uuid::Uuid;

use super::{expect, how, measure, parts, plain, rooms};

/// More of them than this are too much to read at a glance.
const NAMED: usize = 5;

/// How a device is when it has done this. Unlike [`expect`], it doesn't stop on the way.
pub fn set(device: &mut Device, command: &Command) {
    expect(device, command);
    let (state, is_on, level) = match (device.kind, command.name.as_str()) {
        (DeviceKind::Cover, "open") => ("open", true, Some(100.)),
        (DeviceKind::Cover, "close") => ("closed", false, Some(0.)),
        (DeviceKind::Lock, "lock") => ("locked", false, None),
        (DeviceKind::Vacuum, "start") => ("cleaning", true, None),
        (DeviceKind::Vacuum, "dock") => ("docked", false, None),
        (DeviceKind::Media, "on" | "mode") => {
            // Nobody has chosen what it opens, or one of its inputs instead.
            device.details.app = None;
            device.mode = device.mode.take().filter(|_| command.name == "mode");
            ("on", true, device.level)
        }
        (DeviceKind::Media, "play") => ("playing", true, device.level),
        (DeviceKind::Media, "pause") => ("paused", false, device.level),
        // In a scene, a lamp always comes on with the same brightness.
        (DeviceKind::Light, "on") if device.can("level") => ("on", true, Some(device.level.unwrap_or(100.))),
        _ => return,
    };
    (device.state, device.is_on) = (Some(state.into()), Some(is_on));
    device.level = level.filter(|_| device.can("level"));
}

/// The device as it will be in the scene.
pub fn as_in(device: &Device, scene: &[Command]) -> Device {
    let mut device = answering(device);
    if device.kind == DeviceKind::Light {
        // It stays in the color that it has if the scene doesn't say one.
        (device.details.color, device.details.warmth) = (None, None);
    }
    scene.iter().for_each(|command| set(&mut device, command));
    device
}

/// The device as it is at first when somebody adds it to a scene: the way it is now. What is open or unlocked will be closed
/// and locked, because a scene can't do anything else with it. None if it can't be in one.
pub fn at_first(device: &Device) -> Option<Device> {
    let device = answering(device);
    if device.in_scene().is_some() {
        return Some(device);
    }
    ["lock", "close", "off"].into_iter().filter(|command| device.can(command)).find_map(|command| {
        let mut safe = device.clone();
        set(&mut safe, &Command::new(command));
        safe.in_scene().is_some().then_some(safe)
    })
}

/// One that is offline can be in a scene as well, and is set when it's back.
fn answering(device: &Device) -> Device {
    let mut device = Device { reachable: true, ..device.clone() };
    (device.details.is_updating, device.details.by_hand) = (false, None);
    device
}

/// How a device will be, in as few words as possible.
pub fn how_in_scene(device: &Device, region: &Region) -> String {
    let target = || device.target.map(|target| measure(target, device.unit.as_deref(), region));
    let state = || device.state.as_deref().map(plain).unwrap_or_default();
    match device.kind {
        DeviceKind::Climate => match device.mode.as_deref().filter(|_| device.can("mode")) {
            Some("off") => "Off".into(),
            mode => mode.map(plain).into_iter().chain(target()).collect::<Vec<_>>().join(", "),
        },
        DeviceKind::Media => {
            let is_on = device.is_on == Some(true);
            let screen = device.details.app.clone().filter(|_| device.can("app")).or(device.mode.clone());
            let state = screen.filter(|_| is_on && device.can("off")).unwrap_or_else(state);
            match device.level.filter(|_| device.can("level") && is_on) {
                Some(level) => format!("{state}, volume {}", measure(level, Some("%"), region)),
                None => state,
            }
        }
        _ => how(device, region),
    }
}

/// The devices that somebody can still add, as they are sorted in the rooms of the home.
pub fn to_add<'a>(all: &'a [Device], layout: &'a Layout, scene: &[Uuid]) -> Vec<(Option<String>, Vec<&'a Device>)> {
    let fits = |device: &&Device| !scene.contains(&device.id) && at_first(device).is_some();
    let of = |room: super::Room<'a>| {
        let name = room.id.and_then(|id| layout.room(id)).map(|room| layout.full_name(room));
        // The fan speed of a heat pump is below the heat pump.
        let with_settings = |device: &'a Device| [device].into_iter().chain(parts(device, all).settings);
        let devices = room.tiles.into_iter().flat_map(with_settings).filter(fits);
        (name.or_else(|| room.name.map(str::to_owned)), devices.collect::<Vec<_>>())
    };
    rooms(all, layout, false).into_iter().map(of).filter(|(_, devices)| !devices.is_empty()).collect()
}

/// Whether everything is as the scene sets it.
pub fn is_active(scene: &SetScene, all: &[Device]) -> bool {
    let is_like = |one: &InScene| found(one, all).is_some_and(|device| device.is_like(&one.to));
    !scene.devices.is_empty() && scene.devices.iter().all(is_like)
}

/// What the scene sets, such as `Ceiling (Off), Shelf (20%)`.
pub fn sets(scene: &SetScene, all: &[Device], region: &Region) -> String {
    let one = |one: &InScene| {
        let device = found(one, all)?;
        Some(format!("{} ({})", device.name, how_in_scene(&as_in(device, &one.to), region)))
    };
    let mut words: Vec<String> = scene.devices.iter().filter_map(one).collect();
    if words.len() > NAMED + 1 {
        let more = words.split_off(NAMED).len();
        words.push(format!("{more} more"));
    }
    words.join(", ")
}

/// What brings everything back to how it is now, for those devices that the scene changes.
pub fn before(scene: &SetScene, all: &[Device]) -> Vec<(Uuid, Vec<Command>)> {
    let changed = scene.devices.iter().filter_map(|one| Some((one, found(one, all)?)));
    let changed = changed.filter(|(one, device)| !device.is_like(&one.to));
    changed.filter_map(|(_, device)| Some((device.id, device.in_scene()?))).collect()
}

fn found<'a>(one: &InScene, all: &'a [Device]) -> Option<&'a Device> {
    all.iter().find(|device| device.id == one.device)
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::super::tests::device;
    use super::*;

    fn lamp(id: u128, more: Value) -> Device {
        let mut all = json!({ "id": Uuid::from_u128(id), "can": ["on", "off", "level", "color", "warmth"] });
        all.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        device(all)
    }

    fn region() -> Region {
        Region::from_locale("nb-NO")
    }

    #[test]
    fn a_device_begins_the_way_it_is() {
        let on = lamp(1, json!({ "is_on": true, "state": "on", "level": 40 }));
        assert_eq!(at_first(&on).map(|device| how_in_scene(&device, &region())).as_deref(), Some("40%"));
        let door = json!({ "kind": "lock", "state": "unlocked", "is_on": true, "can": ["lock", "unlock"], "careful": ["unlock"] });
        assert_eq!(at_first(&device(door)).map(|door| how_in_scene(&door, &region())).as_deref(), Some("Locked"));
        let gate =
            json!({ "kind": "cover", "state": "open", "is_on": true, "can": ["open", "close"], "careful": ["open"] });
        assert_eq!(at_first(&device(gate)).map(|gate| how_in_scene(&gate, &region())).as_deref(), Some("Closed"));
        let away = lamp(1, json!({ "reachable": false }));
        assert_eq!(at_first(&away).and_then(|lamp| lamp.in_scene()), Some(vec![Command::new("off")]));
        assert_eq!(at_first(&device(json!({ "kind": "sensor", "value": 21 }))), None);
    }

    #[test]
    fn what_people_set_is_what_the_scene_does() {
        let mut shown =
            at_first(&lamp(1, json!({ "is_on": false, "state": "off", "details": { "color": "#ff0000" } }))).unwrap();
        set(&mut shown, &Command::new("on"));
        set(&mut shown, &Command::to("warmth", 2700.));
        assert_eq!(shown.in_scene(), Some(vec![Command::to("warmth", 2700.), Command::to("level", 100.)]));
        let blind = json!({ "kind": "cover", "state": "closed", "is_on": false, "level": 0, "can": ["open", "close", "level"] });
        let mut blind = at_first(&device(blind)).unwrap();
        set(&mut blind, &Command::new("open"));
        assert_eq!(blind.in_scene(), Some(vec![Command::new("open")]));
        set(&mut blind, &Command::to("level", 30.));
        assert_eq!(
            (blind.in_scene(), how_in_scene(&blind, &region())),
            (Some(vec![Command::to("level", 30.)]), "30% open".into())
        );
        let pump = json!({ "kind": "climate", "mode": "off", "target": 21, "value": 18, "unit": "°C", "can": ["mode", "target"] });
        let pump = as_in(&device(pump), &[Command::to("mode", "heat"), Command::to("target", 19.)]);
        assert_eq!(how_in_scene(&pump, &region()), "Heat, 19°");
        let speaker = json!({ "kind": "media", "state": "playing", "is_on": true, "level": 30, "can": ["play", "pause", "level"] });
        let mut speaker = at_first(&device(speaker)).unwrap();
        assert_eq!(speaker.in_scene(), Some(vec![Command::to("level", 30.), Command::new("play")]));
        assert_eq!(how_in_scene(&speaker, &region()), "Playing, volume 30%");
        set(&mut speaker, &Command::new("pause"));
        assert_eq!(
            (speaker.in_scene(), how_in_scene(&speaker, &region())),
            (Some(vec![Command::new("pause")]), "Paused".into())
        );
        let tv = json!({ "kind": "media", "state": "off", "is_on": false, "level": 12, "can": ["on", "off", "app", "mode", "level"],
            "details": { "apps": ["Netflix"], "modes": ["TV", "HDMI"] } });
        let mut tv = at_first(&device(tv)).unwrap();
        assert_eq!((tv.in_scene(), how_in_scene(&tv, &region())), (Some(vec![Command::new("off")]), "Off".into()));
        let volume = Command::to("level", 12.);
        for (command, words) in [
            (Command::new("on"), "On, volume 12%"),
            (Command::to("app", "Netflix"), "Netflix, volume 12%"),
            (Command::to("mode", "HDMI"), "HDMI, volume 12%"),
            (Command::new("on"), "On, volume 12%"),
        ] {
            set(&mut tv, &command);
            assert_eq!((tv.in_scene(), how_in_scene(&tv, &region())), (Some(vec![command, volume.clone()]), words.into()));
        }
    }

    #[test]
    fn a_scene_knows_whether_it_is_on_and_what_was_before() {
        let (one, two) = (lamp(1, json!({ "is_on": true, "level": 70 })), lamp(2, json!({ "is_on": false })));
        let wants = |device: &Device, to: Command| InScene { device: device.id, to: vec![to] };
        let devices = vec![wants(&one, Command::to("level", 20.)), wants(&two, Command::new("off"))];
        let scene = SetScene { devices, ..SetScene::default() };
        let all = [one.clone(), two.clone()];
        assert!(!is_active(&scene, &all));
        assert_eq!(before(&scene, &all), [(one.id, vec![Command::to("level", 70.)])]);
        assert_eq!(sets(&scene, &all, &region()), "Ceiling (20%), Ceiling (Off)");
        let dimmed = lamp(1, json!({ "is_on": true, "level": 20.4 }));
        assert!(is_active(&scene, &[dimmed, two]));
        assert!(!is_active(&SetScene::default(), &all), "it does nothing");
    }
}
