//! Lamps, heating, locks and whatever else plugins know in the house. See `hub-plugins`.

use std::time::Duration;

use futures::{StreamExt, stream};
use hub_protocol::{
    ai::Area,
    changes::{ChangedThing, How, Said},
    children::ChildArea,
    house::{Command, Device, Floor, Layout, Room, is_same},
};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::Value;

use super::{Failure, Job, Output, Request, Sent, Work, capital};
use crate::{account::Account, backs::Back};

pub const USE_DEVICES: &str = "use_devices";
const AT_ONCE: usize = 8;
/// Until a device has usually done what it should and said so.
const A_MOMENT: Duration = Duration::from_millis(1200);

#[derive(Deserialize, JsonSchema)]
pub struct UseInput {
    /// What you do, in a few words of the person's language, such as: turning off the lights downstairs. They see it.
    what: String,
    orders: Vec<Order>,
}

#[derive(Deserialize, JsonSchema)]
struct Order {
    /// Names or ids of devices. Leave it out for all in a room, on a floor or of a kind, or any of these together.
    #[serde(default)]
    devices: Vec<String>,
    #[serde(default)]
    room: Option<String>,
    #[serde(default)]
    floor: Option<String>,
    /// light, switch, climate, cover, lock, alarm, media, fan, vacuum, mower, valve, scene or setting.
    #[serde(default)]
    kind: Option<String>,
    /// One of the commands that the device can do.
    #[serde(rename = "do")]
    does: String,
    /// For level a number from 0 to 100, for target a number in its unit, for warmth kelvin, for color such as
    /// #ffb46b, for mode one of its modes.
    #[serde(default)]
    to: Option<To>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(untagged)]
enum To {
    Number(f64),
    Text(String),
}

/// The one with this name or id, or what to say instead. `place` is where it has to be, for the words.
fn find<'a>(
    all: &'a [Device],
    name: &str,
    is_there: &dyn Fn(&&'a Device) -> bool,
    place: &str,
) -> Result<&'a Device, Failure> {
    let mut known: Vec<_> = match name.trim().parse::<uuid::Uuid>() {
        Ok(id) => all.iter().filter(|device| device.id == id).collect(),
        Err(_) => all.iter().filter(|device| is_there(device)).filter(|device| is_same(&device.name, name)).collect(),
    };
    // A lamp is often called like its plug, and people mean the lamp.
    if known.iter().any(|device| device.part_of.is_none()) {
        known.retain(|device| device.part_of.is_none());
    }
    match known[..] {
        [one] => Ok(one),
        [] => {
            let small = name.to_lowercase();
            let near = all.iter().filter(|device| device.name.to_lowercase().contains(&small)).take(8);
            let near = near.map(|device| device.name.as_str()).collect::<Vec<_>>().join(", ");
            let near = if near.is_empty() { "Look into house_devices".into() } else { format!("There is {near}") };
            Err(Failure(format!("There is no device called “{name}”{place}. {near}")))
        }
        _ => {
            let several =
                known.iter().map(|device| format!("{} in {}", device.id, device.room.as_deref().unwrap_or("no room")));
            let several = several.collect::<Vec<_>>().join(", ");
            Err(Failure(format!("Several are called “{name}”, so use an id: {several}")))
        }
    }
}

/// The device with this name or id.
pub fn named(all: &[Device], name: &str) -> Result<Device, Failure> {
    find(all, name, &|_| true, "").cloned()
}

/// The rooms and floors that somebody means with a name, or what to say instead.
fn called<'a, T>(
    all: &'a [T],
    names: impl Fn(&'a T) -> Vec<String>,
    what: &str,
    name: &str,
) -> Result<Vec<&'a T>, Failure> {
    let found: Vec<&T> = all.iter().filter(|one| names(one).iter().any(|known| is_same(known, name))).collect();
    if !found.is_empty() {
        return Ok(found);
    }
    let known: Vec<String> = all.iter().filter_map(|one| names(one).pop()).collect();
    let known = if known.is_empty() { String::new() } else { format!(". There is {}", known.join(", ")) };
    Err(Failure(format!("There is no {what} called “{name}”{known}")))
}

/// Which devices should do what. Fails if one of them is not there or cannot do it, before anything happens.
fn plan(all: &[Device], layout: &Layout, orders: &[Order]) -> Result<Vec<(Device, Command)>, Failure> {
    let mut plan: Vec<(Device, Command)> = Vec::new();
    for order in orders {
        let to = match &order.to {
            None => Value::Null,
            Some(To::Number(number)) => (*number).into(),
            Some(To::Text(text)) => text.as_str().into(),
        };
        let names = |room: &Room| vec![room.name.clone(), layout.full_name(room)];
        let rooms = order.room.as_ref().map(|name| called(&layout.rooms, names, "room", name)).transpose()?;
        let names = |floor: &Floor| vec![floor.name.clone()];
        let floors = order.floor.as_ref().map(|name| called(&layout.floors, names, "floor", name)).transpose()?;
        let is_there = |device: &&Device| {
            let kind = serde_json::to_value(device.kind).unwrap_or_default();
            let room = device.room_id.and_then(|id| layout.room(id));
            let floor = room.and_then(|room| room.floor);
            rooms.as_ref().is_none_or(|rooms| room.is_some_and(|room| rooms.contains(&room)))
                && floors.as_ref().is_none_or(|floors| floors.iter().any(|one| floor == Some(one.id)))
                && order.kind.as_ref().is_none_or(|wanted| kind.as_str().is_some_and(|kind| is_same(kind, wanted)))
        };
        let place: Vec<&str> = order.room.iter().chain(&order.floor).map(String::as_str).collect();
        let place = if place.is_empty() { String::new() } else { format!(" in {}", place.join(", ")) };
        let mut found: Vec<&Device> = Vec::new();
        if order.devices.is_empty() {
            if order.room.is_none() && order.floor.is_none() && order.kind.is_none() {
                return Err(Failure("Say which devices, or a room, floor or kind".into()));
            }
            let is_meant = |device: &&Device| !device.hidden && device.part_of.is_none() && device.can(&order.does);
            found.extend(all.iter().filter(is_there).filter(is_meant));
            if found.is_empty() {
                return Err(Failure(format!("There is nothing{place} that can do “{}”", order.does)));
            }
        }
        for name in &order.devices {
            found.push(find(all, name, &is_there, &place)?);
        }
        for device in found {
            let command = Command { name: order.does.trim().to_lowercase(), to: to.clone() };
            plan.push((device.clone(), command.check(device).map_err(Failure)?));
        }
    }
    if plan.is_empty() { Err(Failure("There is nothing to do".into())) } else { Ok(plan) }
}

/// What brings a device back to how it is now, after this command. None if nothing does.
fn way_back(device: &Device, command: &Command) -> Option<Vec<Command>> {
    let to = |name: &str, value: Option<f64>| Some(vec![Command::to(name, value?)]);
    let old = match command.name.as_str() {
        "on" | "off" | "level" | "open" | "close" => {
            let (on, off) = if device.can("open") { ("open", "close") } else { ("on", "off") };
            match (device.is_on?, device.level.filter(|_| device.can("level"))) {
                (true, Some(level)) => vec![Command::to("level", level)],
                (true, None) => vec![Command::new(on)],
                (false, _) => vec![Command::new(off)],
            }
        }
        "target" => to("target", device.target)?,
        "warmth" => to("warmth", device.details.warmth)?,
        "color" => vec![Command::to("color", device.details.color.clone()?)],
        "mode" => vec![Command::to("mode", device.mode.clone()?)],
        _ => return None,
    };
    let is_possible = |command: &Command| device.can(&command.name) && !device.needs_care(&command.name);
    old.iter().all(is_possible).then_some(old)
}

/// Such as "On" or "Level 40", for people.
fn in_words(command: &Command) -> Said {
    let name = capital(&command.name.replace('_', " "));
    match &command.to {
        Value::Null => name.into(),
        Value::String(value) => format!("{name} {value}").into(),
        value => format!("{name} {value}").into(),
    }
}

async fn planned(work: &Work, input: &UseInput) -> Result<Vec<(Device, Command)>, Failure> {
    let plugins = &work.account.hub.plugins;
    let (devices, layout) = (plugins.devices().await?, plugins.layout().await?);
    plan(&devices, &layout, &input.orders)
}

pub struct UseDevices;

impl Job for UseDevices {
    type Input = UseInput;
    const NAME: &'static str = USE_DEVICES;
    const ABOUT: &'static str = "Does something with devices in the house, as many as you like in one call: lamps, \
        heating, blinds, locks, speakers, scenes. What there is and how it is now is in house_devices in home, together \
        with entities, and its column can has the commands each one understands. Just do it when someone asks. The hub asks them automatically for what needs care, such as opening a lock. It answers with how the devices are \
        afterwards. For what should happen again and again, or as soon as something else happens in the house, write an \
        automation with save_automation if you have it, because it runs without you. Plan everything else that is for \
        later with create_schedule.";
    const CHANGES: bool = true;
    const UNASKED: Option<Area> = Some(Area::Devices);
    const CARE: Option<ChildArea> = Some(ChildArea::Devices);

    fn title(input: &Self::Input) -> String {
        input.what.clone()
    }

    async fn permission(work: &Work, input: &Self::Input) -> Result<Option<Request>, Failure> {
        let plan = planned(work, input).await?;
        let careful: Vec<_> = plan.iter().filter(|(device, command)| device.needs_care(&command.name)).collect();
        if careful.is_empty() {
            return Ok(None);
        }
        let key = careful.iter().map(|(device, command)| format!("{}={}", device.id, command.name));
        let lines = careful.iter().map(|(device, command)| {
            let room = device.room.as_deref().map(|room| format!(" ({room})")).unwrap_or_default();
            format!("{}{room}: {}", device.name, command.name)
        });
        Ok(Some(Request {
            keys: vec![format!("house:{}", key.collect::<Vec<_>>().join(","))],
            question: format!("{}?", input.what.trim_end_matches(['.', '?', '!'])),
            details: lines.collect::<Vec<_>>().join("\n"),
            ..Request::default()
        }))
    }

    async fn sent(work: &Work, input: &Self::Input) -> Result<Vec<Sent>, Failure> {
        let plugins = &work.account.hub.plugins;
        let abilities = plugins.abilities();
        let plan = planned(work, input).await?;
        let sent = plan.iter().filter_map(|(device, command)| {
            let ability = abilities.iter().find(|ability| ability.plugin == device.plugin)?;
            let what = format!("{}: {}", device.name, command.name);
            (!ability.reaches.is_empty()).then(|| Sent { to: ability.reaches.join(", "), what })
        });
        Ok(sent.collect())
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let plugins = &work.account.hub.plugins;
        let plan = planned(work, &input).await?;
        for (device, command) in &plan {
            match way_back(device, command) {
                Some(commands) => {
                    let (was, now) = (commands.first().map(in_words), in_words(command));
                    let told =
                        ChangedThing::new(How::Changed, "device", device.id, &*device.name).with("State", was, now);
                    work.can_go_back(Back::Device { id: device.id, commands }, vec![told]).await?;
                }
                None if work.is_unasked() => {
                    let what = format!("“{}” cannot be undone for {}", command.name, device.name);
                    return Err(Failure(format!("{what}, so suggest it instead.")));
                }
                None => {}
            }
        }
        let done = stream::iter(plan)
            .map(|(device, command)| async move {
                let done = plugins.use_device(device.id, command, true).await;
                (device, done.map_err(|error| error.to_string()))
            })
            .buffered(AT_ONCE)
            .collect::<Vec<_>>()
            .await;
        if done.iter().all(|(_, done)| done.is_err()) {
            let why =
                done.iter().filter_map(|(device, done)| Some(format!("{}: {}", device.name, done.as_ref().err()?)));
            return Err(Failure(why.collect::<Vec<_>>().join("\n")));
        }
        tokio::time::sleep(A_MOMENT).await;
        let now = plugins.devices().await?;
        let lines = done.iter().map(|(device, done)| match done {
            Err(why) => format!("{}: failed: {why}", device.name),
            Ok(()) => describe(now.iter().find(|known| known.id == device.id).unwrap_or(device)),
        });
        Ok(lines.collect::<Vec<_>>().join("\n").into())
    }
}

/// How it is, on one line.
pub(super) fn describe(device: &Device) -> String {
    let unit = device.unit.as_deref().unwrap_or_default();
    let known = [
        (!device.reachable).then(|| "offline".to_owned()),
        device.state.clone(),
        device.level.map(|level| format!("level {level}")),
        device.value.map(|value| format!("is at {value} {unit}")),
        device.target.map(|target| format!("target {target} {unit}")),
        device.mode.as_ref().map(|mode| format!("mode {mode}")),
        device.details.color.clone(),
        device.details.warmth.map(|warmth| format!("{warmth} K")),
        device.details.title.as_ref().map(|title| format!("plays “{title}”")),
    ];
    let known = known.into_iter().flatten().collect::<Vec<_>>().join(", ");
    format!("{}: {}", device.name, if known.is_empty() { "done" } else { known.trim_end() })
}

/// The floors and rooms with their devices, without how they are, because that changes all the time.
pub async fn known(account: &Account) -> Option<String> {
    let plugins = &account.hub.plugins;
    let (devices, layout) = (plugins.devices().await.ok()?, plugins.layout().await.ok()?);
    all_by_room(&devices, &layout)
}

fn all_by_room(all: &[Device], layout: &Layout) -> Option<String> {
    const MOST: usize = 6000;
    let is_shown = |device: &&Device| !device.hidden && !device.minor && device.part_of.is_none();
    let with_kind = |device: &Device| {
        let kind = serde_json::to_value(device.kind).unwrap_or_default();
        let kind = kind.as_str().unwrap_or_default();
        match device.what.as_deref() {
            // A Christmas tree is one of the lights for whoever turns them off.
            Some(what) if device.is_appliance() => format!("{} ({kind}, {what})", device.name),
            what => format!("{} ({})", device.name, what.unwrap_or(kind)),
        }
    };
    let is_in = |device: &Device, room: Option<uuid::Uuid>| match device.room_id {
        Some(id) if layout.room(id).is_some() => room == Some(id),
        _ => room.is_none(),
    };
    let here = |room: Option<uuid::Uuid>| -> Vec<String> {
        all.iter().filter(is_shown).filter(|device| is_in(device, room)).map(with_kind).collect()
    };
    let mut rooms: Vec<(String, Vec<String>)> = Vec::new();
    for room in &layout.rooms {
        let floor = room.floor.and_then(|id| layout.floor(id)).map(|floor| format!("{}, ", floor.name));
        rooms.push((format!("{}{}", floor.unwrap_or_default(), room.name), here(Some(room.id))));
    }
    rooms.extend(Some(("No room".to_owned(), here(None))).filter(|(_, devices)| !devices.is_empty()));
    if rooms.is_empty() {
        return None;
    }
    let line = |(room, devices): &(String, Vec<String>)| match devices.is_empty() {
        true => format!("- {room}: no devices"),
        false => format!("- {room}: {}", devices.join(", ")),
    };
    let text = rooms.iter().map(line).collect::<Vec<_>>().join("\n");
    Some(if text.len() <= MOST {
        text
    } else {
        let counts = rooms.iter().map(|(room, devices)| format!("{room} ({})", devices.len()));
        format!("There are many, see house_devices. By room: {}", counts.collect::<Vec<_>>().join("; "))
    })
}

#[cfg(test)]
mod tests {
    use hub_protocol::house::DeviceKind;
    use serde_json::json;

    use super::*;

    const fn id(number: u128) -> uuid::Uuid {
        uuid::Uuid::from_u128(number)
    }

    fn home() -> Layout {
        let room = |number, name: &str, floor| Room { id: id(number), name: name.into(), floor };
        Layout {
            floors: vec![
                Floor { id: id(21), name: "Ground floor".into() },
                Floor { id: id(22), name: "Upstairs".into() },
            ],
            rooms: vec![
                room(11, "Kitchen", Some(id(21))),
                room(12, "Hall", Some(id(21))),
                room(13, "Hall", Some(id(22))),
                room(14, "Shed", None),
            ],
        }
    }

    fn house() -> Vec<Device> {
        let device = |number: u128, name: &str, room: u128, kind: &str, can: &[&str]| {
            let room = home().room(id(room)).cloned();
            serde_json::from_value(json!({
                "id": id(number), "plugin": uuid::Uuid::nil(), "name": name, "kind": kind, "can": can,
                "room": room.as_ref().map(|room| &room.name), "room_id": room.as_ref().map(|room| room.id),
                "reachable": true, "changed_at": "2026-12-24T12:00:00Z",
            }))
            .unwrap()
        };
        vec![
            device(1, "Ceiling", 11, "light", &["on", "off", "level"]),
            device(2, "Ceiling", 12, "light", &["on", "off"]),
            device(3, "Blinds", 11, "cover", &["open", "close"]),
            device(4, "Spots", 13, "light", &["on", "off"]),
            device(5, "Porch", 0, "light", &["on", "off"]),
        ]
    }

    #[test]
    fn orders_reach_the_right_devices() {
        let order = |order: Value| {
            let orders = [Order::deserialize(order).unwrap()];
            let plan = plan(&house(), &home(), &orders).map_err(|failure| failure.0)?;
            Ok::<_, String>(plan.iter().map(|(device, _)| device.id.as_u128()).collect::<Vec<_>>())
        };
        assert_eq!(order(json!({ "kind": "light", "do": "off" })), Ok(vec![1, 2, 4, 5]));
        assert_eq!(order(json!({ "room": "kitchen", "do": "off" })), Ok(vec![1]));
        assert_eq!(order(json!({ "devices": ["ceiling"], "room": "Hall", "do": "off" })), Ok(vec![2]));
        assert_eq!(order(json!({ "floor": "ground floor", "do": "off" })), Ok(vec![1, 2]));
        assert_eq!(order(json!({ "room": "Hall", "do": "off" })), Ok(vec![2, 4]), "both of them");
        assert_eq!(order(json!({ "room": "Hall, Upstairs", "do": "off" })), Ok(vec![4]));
        assert_eq!(order(json!({ "room": "Hall", "floor": "Upstairs", "do": "off" })), Ok(vec![4]));
        assert!(order(json!({ "devices": ["Ceiling"], "do": "off" })).unwrap_err().contains("use an id"));
        assert!(order(json!({ "devices": ["Blind"], "do": "open" })).unwrap_err().contains("There is Blinds"));
        assert!(order(json!({ "devices": ["Blinds"], "do": "level", "to": 5 })).unwrap_err().contains("cannot do"));
        assert!(order(json!({ "room": "Attic", "do": "off" })).unwrap_err().contains("Kitchen, Hall, Ground floor"));
        assert!(order(json!({ "floor": "Attic", "do": "off" })).unwrap_err().contains("Ground floor, Upstairs"));
        assert!(order(json!({ "do": "off" })).is_err());
    }

    #[test]
    fn a_plug_is_the_lamp_on_it() {
        let mut house = house();
        let mut plug = house[1].clone();
        (plug.id, plug.name, plug.kind, plug.part_of) = (id(6), "Porch".into(), DeviceKind::Light, Some(id(5)));
        (plug.room, plug.room_id) = (None, None);
        house.push(plug);
        (house[4].parts, house[4].what) = (Some(vec![id(6)]), Some("string_lights".into()));
        let order = |order: Value| {
            let plan = plan(&house, &home(), &[Order::deserialize(order).unwrap()]).map_err(|failure| failure.0)?;
            Ok::<_, String>(plan.iter().map(|(device, _)| device.id.as_u128()).collect::<Vec<_>>())
        };
        assert_eq!(order(json!({ "kind": "light", "do": "off" })), Ok(vec![1, 2, 4, 5]));
        assert_eq!(order(json!({ "devices": ["porch"], "do": "off" })), Ok(vec![5]));
        assert_eq!(order(json!({ "devices": [id(6)], "do": "off" })), Ok(vec![6]), "who says so means it");
        assert!(all_by_room(&house, &home()).unwrap().ends_with("- No room: Porch (light, string_lights)"));
    }

    #[test]
    fn the_rooms_are_known() {
        let known = "- Ground floor, Kitchen: Ceiling (light), Blinds (cover)\n- Ground floor, Hall: Ceiling (light)\n\
            - Upstairs, Hall: Spots (light)\n- Shed: no devices\n- No room: Porch (light)";
        assert_eq!(all_by_room(&house(), &home()).as_deref(), Some(known));
        assert_eq!(all_by_room(&[], &Layout::default()), None);
    }
}
