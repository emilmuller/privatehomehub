//! Lamps, heating, locks and whatever else plugins know in the house. See `hub-plugins`.

use std::time::Duration;

use futures::{StreamExt, stream};
use hub_protocol::{
    ai::Area,
    changes::{ChangedThing, How, Said},
    children::ChildArea,
    house::{Command, Device, Floor, LATER, Later, Layout, Period, Room, is_same},
};
use jiff::{Timestamp, tz::TimeZone};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{Failure, Job, Output, Request, Sent, Work, capital};
use crate::{account::Account, backs::Back, clock};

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
    /// #ffb46b, for mode one of its modes, for app one of its apps, for press one of its buttons, for type the text,
    /// for period the start and the end, such as 2026-12-24T08:00/2027-01-02T18:00.
    #[serde(default)]
    to: Option<To>,
    /// Only for what should happen later, once: when, such as 2026-12-24T08:00. The hub then does it automatically, also if
    /// nobody is there. One plan per time, so a stay away from Friday to Sunday is two orders.
    #[serde(default)]
    at: Option<String>,
    /// True to cancel what is planned. do and at say which plan, and without at it's every plan of that kind.
    #[serde(default)]
    cancel: bool,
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

/// A start and an end, with a slash between them.
fn period(text: &str, zone: &TimeZone) -> Result<Period, Failure> {
    let (from, until) =
        text.split_once('/').ok_or_else(|| Failure("Give the start and the end with / between them".into()))?;
    let at = |text: &str| clock::read(text.trim(), zone).map_err(Failure);
    Ok(Period { from: Some(at(from)?), until: Some(at(until)?) })
}

/// Which devices should do what. Fails if one of them is not there or cannot do it, before anything happens.
fn plan(all: &[Device], layout: &Layout, orders: &[Order], zone: &TimeZone) -> Result<Vec<(Device, Command)>, Failure> {
    let mut plan: Vec<(Device, Command)> = Vec::new();
    for order in orders {
        let to = match &order.to {
            None => Value::Null,
            Some(To::Number(number)) => (*number).into(),
            Some(To::Text(text)) if is_same(&order.does, "period") => json!(period(text, zone)?),
            Some(To::Text(text)) => text.as_str().into(),
        };
        let at = order.at.as_ref().map(|at| clock::read(at, zone)).transpose().map_err(Failure)?;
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
            if order.cancel {
                let is_meant = |plan: &&Later| {
                    plan.is_planned && plan.command.name == command.name && at.is_none_or(|at| at == plan.at)
                };
                let cancelled: Vec<_> = device.details.later.iter().filter(is_meant).map(Later::cancels).collect();
                // For a whole room, most of them have no plan.
                if cancelled.is_empty() && !order.devices.is_empty() {
                    let planned = coming(device, zone).unwrap_or_else(|| "Nothing is planned".into());
                    let what = format!("There is no such plan for {}", device.name);
                    return Err(Failure(format!("{what}. {planned}")));
                }
                plan.extend(cancelled.into_iter().map(|command| (device.clone(), command)));
                continue;
            }
            let command = match at {
                Some(_) if !device.can(LATER) => {
                    return Err(Failure(format!("Nothing can be planned for {}. Use create_schedule", device.name)));
                }
                Some(at) => command.later(at),
                None => command,
            };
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
        "period" => match device.details.period {
            Some(period) => vec![Command::to("period", json!(period))],
            None => vec![Command::new("off")],
        },
        LATER => return Some(plans_back(device, command)),
        _ => return None,
    };
    let is_possible = |command: &Command| device.can(&command.name) && !device.needs_care(command);
    old.iter().all(is_possible).then_some(old)
}

/// What brings the plans of a device back to what they are now.
fn plans_back(device: &Device, command: &Command) -> Vec<Command> {
    let planned = |plans: &[Later]| plans.iter().filter(|plan| plan.is_planned).cloned().collect::<Vec<_>>();
    let (old, mut new) = (planned(&device.details.later), device.details.later.clone());
    Later::change(&mut new, command);
    let new = planned(&new);
    let gone = new.iter().filter(|plan| !old.contains(plan)).map(Later::cancels);
    let back = old.iter().filter(|plan| !new.contains(plan)).map(|plan| plan.command.clone().later(plan.at));
    gone.chain(back).collect()
}

/// Such as "On" or "Level 40", for people.
fn in_words(command: &Command) -> String {
    let name = capital(&command.name.replace('_', " "));
    match &command.to {
        Value::Null => name,
        Value::String(value) => format!("{name} {value}"),
        value => format!("{name} {value}"),
    }
}

/// How a device was and how it is after the command, or the same about its plans.
fn change_of(device: &Device, command: &Command, back: &[Command], zone: &TimeZone) -> ChangedThing {
    let told = ChangedThing::new(How::Changed, "device", device.id, &*device.name);
    if command.name != LATER {
        return told.with("State", back.first().map(|back| in_words(back).into()), Said::from(in_words(command)));
    }
    let said = |commands: &[Command]| {
        let plans: Vec<String> = commands.iter().filter_map(Command::plans).map(|plan| in_plan(&plan, zone)).collect();
        (!plans.is_empty()).then(|| Said::from(plans.join(", ")))
    };
    told.with("Scheduled", said(back), said(std::slice::from_ref(command)))
}

/// Such as "Target 21 at 2026-12-24 08:00".
fn in_plan(plan: &Later, zone: &TimeZone) -> String {
    format!("{} at {}", in_words(&plan.command), zone.to_datetime(plan.at).strftime("%Y-%m-%d %H:%M"))
}

/// What is going to happen with a device, as far as anybody knows.
pub(super) fn coming(device: &Device, zone: &TimeZone) -> Option<String> {
    let one = |plan: &Later| {
        let why = match &plan.automation {
            _ if plan.is_planned => "planned".into(),
            Some(file) => format!("by the automation {file}"),
            None => "by an automation".into(),
        };
        let starts = plan.starts.map(|at| format!(", starts at {}", zone.to_datetime(at).strftime("%Y-%m-%d %H:%M")));
        format!("{} ({why}{})", in_plan(plan, zone), starts.unwrap_or_default())
    };
    let all: Vec<String> = device.details.later.iter().map(one).collect();
    (!all.is_empty()).then(|| format!("Coming: {}", all.join(", ")))
}

/// How long something is on that has a start and an end, such as a holiday mode.
fn in_period(device: &Device, zone: &TimeZone) -> Option<String> {
    let Period { from, until } = device.details.period?;
    let at = |at: Timestamp| zone.to_datetime(at).strftime("%Y-%m-%d %H:%M").to_string();
    let parts = [from.map(|from| format!("from {}", at(from))), until.map(|until| format!("until {}", at(until)))];
    Some(capital(&parts.into_iter().flatten().collect::<Vec<_>>().join(" ")))
}

async fn planned(work: &Work, input: &UseInput) -> Result<Vec<(Device, Command)>, Failure> {
    let plugins = &work.account.hub.plugins;
    let (devices, layout) = (plugins.devices().await?, plugins.layout().await?);
    plan(&devices, &layout, &input.orders, &clock::zone(&work.account.time_zone().await?))
}

pub struct UseDevices;

impl Job for UseDevices {
    type Input = UseInput;
    const NAME: &'static str = USE_DEVICES;
    const ABOUT: &'static str = "Does something with devices in the house, as many as you like in one call: lamps, \
        heating, blinds, locks, speakers, scenes. What there is and how it is now is in house_devices in home, \
        together with entities, and its column can has the commands each one understands. Just do it when someone \
        asks. The hub asks them automatically for what needs care, such as opening a lock. It answers with how the \
        devices are afterwards. Something for later, once, is an order with at: closing the blinds tonight at ten, \
        or the mode of the house for when they come home. Rooms with a thermostat start heating before that, so that \
        they are warm in time, and you don't have to work out when. Set the mode or the target for the time when \
        they want it. For what should happen again and again, or as soon as something else happens in the house, \
        write an automation with save_automation if you have it, because it runs without you. What you have to think \
        about at that time is for create_schedule.";
    const CHANGES: bool = true;
    const UNASKED: Option<Area> = Some(Area::Devices);
    const CARE: Option<ChildArea> = Some(ChildArea::Devices);

    fn title(input: &Self::Input) -> String {
        input.what.clone()
    }

    async fn permission(work: &Work, input: &Self::Input) -> Result<Option<Request>, Failure> {
        let plan = planned(work, input).await?;
        let careful: Vec<_> = plan.iter().filter(|(device, command)| device.needs_care(command)).collect();
        if careful.is_empty() {
            return Ok(None);
        }
        let zone = clock::zone(&work.account.time_zone().await?);
        // Whoever always allows something now hasn't said that it may happen when nobody is there.
        let key = careful.iter().map(|(device, command)| match command.plans() {
            Some(_) => format!("{}={LATER} {}", device.id, command.does()),
            None => format!("{}={}", device.id, command.name),
        });
        let lines = careful.iter().map(|(device, command)| {
            let room = device.room.as_deref().map(|room| format!(" ({room})")).unwrap_or_default();
            let what = command.plans().map_or_else(|| command.name.clone(), |plan| in_plan(&plan, &zone));
            format!("{}{room}: {what}", device.name)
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
            let what = format!("{}: {}", device.name, command.does());
            (!ability.reaches.is_empty()).then(|| Sent { to: ability.reaches.join(", "), what })
        });
        Ok(sent.collect())
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let plugins = &work.account.hub.plugins;
        let plan = planned(work, &input).await?;
        let zone = clock::zone(&work.account.time_zone().await?);
        for (device, command) in &plan {
            match way_back(device, command) {
                Some(commands) => {
                    let told = change_of(device, command, &commands, &zone);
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
            Ok(()) => {
                let device = now.iter().find(|known| known.id == device.id).unwrap_or(device);
                let parts = [Some(describe(device)), in_period(device, &zone), coming(device, &zone)];
                parts.into_iter().flatten().collect::<Vec<_>>().join(". ")
            }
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
        device.details.app.as_ref().map(|app| format!("app {app}")),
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
            let plan = plan(&house(), &home(), &orders, &TimeZone::UTC).map_err(|failure| failure.0)?;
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
            let orders = [Order::deserialize(order).unwrap()];
            let plan = plan(&house, &home(), &orders, &TimeZone::UTC).map_err(|failure| failure.0)?;
            Ok::<_, String>(plan.iter().map(|(device, _)| device.id.as_u128()).collect::<Vec<_>>())
        };
        assert_eq!(order(json!({ "kind": "light", "do": "off" })), Ok(vec![1, 2, 4, 5]));
        assert_eq!(order(json!({ "devices": ["porch"], "do": "off" })), Ok(vec![5]));
        assert_eq!(order(json!({ "devices": [id(6)], "do": "off" })), Ok(vec![6]), "who says so means it");
        assert!(all_by_room(&house, &home()).unwrap().ends_with("- No room: Porch (light, string_lights)"));
    }

    #[test]
    fn what_is_planned_can_be_cancelled_and_undone() {
        let (mut house, zone) = (house(), TimeZone::UTC);
        house[2].can.push(LATER.into());
        let order = |house: &[Device], order: Value| {
            let orders = [Order::deserialize(order).unwrap()];
            plan(house, &home(), &orders, &zone).map(|mut plan| plan.remove(0).1).map_err(|failure| failure.0)
        };
        let day = zone.to_datetime(jiff::Timestamp::now()).date().tomorrow().unwrap();
        let (evening, morning) = (format!("{day}T22:00"), format!("{day}T08:00"));
        let close = order(&house, json!({ "devices": ["Blinds"], "do": "close", "at": evening })).unwrap();
        assert_eq!((close.does(), plans_back(&house[2], &close)[0].plans()), ("close", None));
        Later::change(&mut house[2].details.later, &close);
        assert_eq!(coming(&house[2], &zone), Some(format!("Coming: Close at {day} 22:00 (planned)")));

        // Another one at the same time is instead of it, and going back brings it again.
        let open = order(&house, json!({ "devices": ["Blinds"], "do": "open", "at": evening })).unwrap();
        let back = way_back(&house[2], &open).unwrap();
        assert_eq!(back.iter().map(|command| command.plans().is_some()).collect::<Vec<_>>(), [false, true]);
        let told = change_of(&house[2], &open, &back, &zone);
        assert!(format!("{told:?}").contains(&format!("Close at {day} 22:00")));

        let cancel = |at: Option<&str>, does: &str| {
            order(&house, json!({ "devices": ["Blinds"], "do": does, "at": at, "cancel": true }))
        };
        assert_eq!(cancel(None, "close").unwrap(), house[2].details.later[0].cancels());
        assert!(cancel(Some(&*morning), "close").unwrap_err().contains("22:00 (planned)"));
        assert!(cancel(None, "open").is_err());
        let porch = order(&house, json!({ "devices": ["Porch"], "do": "off", "at": evening }));
        assert!(porch.unwrap_err().contains("create_schedule"));
    }

    #[test]
    fn something_is_on_from_one_day_to_another() {
        let mut house = house();
        house[2].can.push("period".into());
        let zone = TimeZone::get("Europe/Oslo").unwrap();
        let order = |to: &str| {
            let order = json!({ "devices": [house[2].name], "do": "period", "to": to });
            plan(&house, &home(), &[Order::deserialize(order).unwrap()], &zone).map_err(|failure| failure.0)
        };
        let (device, command) = order("2099-12-24T08:00/2100-01-02T18:00").unwrap().remove(0);
        assert_eq!(command.to, json!({ "from": "2099-12-24T07:00:00Z", "until": "2100-01-02T17:00:00Z" }));
        assert!(order("2099-12-24T08:00").unwrap_err().contains('/'));
        assert!(order("2100-12-24T08:00/2100-01-02T18:00").is_err(), "it ends before it starts");
        let mut device = Device { can: vec!["period".into(), "off".into()], ..device };
        assert_eq!(way_back(&device, &command), Some(vec![Command::new("off")]));
        device.details.period = serde_json::from_value(command.to.clone()).unwrap();
        assert_eq!(way_back(&device, &command), Some(vec![command]));
        assert_eq!(in_period(&device, &zone).unwrap(), "From 2099-12-24 08:00 until 2100-01-02 18:00");
    }

    #[test]
    fn the_rooms_are_known() {
        let known = "- Ground floor, Kitchen: Ceiling (light), Blinds (cover)\n- Ground floor, Hall: Ceiling (light)\n\
            - Upstairs, Hall: Spots (light)\n- Shed: no devices\n- No room: Porch (light)";
        assert_eq!(all_by_room(&house(), &home()).as_deref(), Some(known));
        assert_eq!(all_by_room(&[], &Layout::default()), None);
    }
}
