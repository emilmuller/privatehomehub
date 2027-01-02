//! The rooms at home with what is in them, and how people sort them.

use std::{
    borrow::Cow,
    cmp::Reverse,
    collections::HashSet,
    hash::{DefaultHasher, Hash, Hasher},
};

use hub_protocol::house::{self, ChangeDevice, Device, DeviceKind, Floor, Layout, is_same};
use uuid::Uuid;

use super::{main_of, warmth};

/// What stands under each other for one room, or for everything that is in none.
#[derive(Debug, Clone, PartialEq)]
pub struct Room<'a> {
    pub id: Option<Uuid>,
    pub name: Option<&'a str>,
    pub floor: Option<&'a Floor>,
    pub scenes: Vec<&'a Device>,
    /// What can be used.
    pub tiles: Vec<&'a Device>,
    /// What can only be looked at.
    pub readings: Vec<&'a Device>,
    /// Both, of what nobody looks for.
    pub more: Vec<&'a Device>,
    pub warmth: Option<(f64, String)>,
}

impl Room<'_> {
    /// Such as a room that somebody has just added.
    pub fn is_empty(&self) -> bool {
        self.scenes.len() + self.tiles.len() + self.readings.len() + self.more.len() == 0
    }
}

/// The floors with their rooms as they are above each other, and at the end the rooms that are on none.
pub fn groups(layout: &Layout) -> Vec<(Option<&Floor>, Vec<&house::Room>)> {
    let of = |floor: Option<&Uuid>| layout.on(floor.copied()).collect::<Vec<_>>();
    let floors = layout.floors.iter().rev().map(|floor| (Some(floor), of(Some(&floor.id))));
    let others = Some((None, of(None))).filter(|(_, rooms)| !rooms.is_empty());
    floors.chain(others).collect()
}

/// All rooms in that order, and what is in none of them at the end. Those that only devices know of, because the hub is an
/// older one or has just heard of them, come after the others, the ones with the most in them first.
pub fn rooms<'a>(all: &'a [Device], layout: &'a Layout, with_hidden: bool) -> Vec<Room<'a>> {
    // The plug of a lamp is on the page of the lamp.
    let is_shown = |device: &&Device| (with_hidden || !device.hidden) && device.part_of.is_none();
    // So are the settings of a heat pump.
    let shown: Vec<&Device> = all.iter().filter(is_shown).filter(|device| main_of(device, all).is_none()).collect();
    let of = |id: Option<Uuid>, name: Option<&'a str>, floor: Option<&'a Floor>| {
        let here: Vec<&Device> = shown.iter().copied().filter(|device| device.room_id == id).collect();
        let of = |wanted: &dyn Fn(&Device) -> bool| -> Vec<&Device> {
            let mut some: Vec<&Device> = here.iter().copied().filter(|device| wanted(device)).collect();
            some.sort_by_key(|device| (device.kind, device.name.to_lowercase()));
            some
        };
        let is_scene = |device: &Device| device.kind == DeviceKind::Scene;
        // A lamp is no reading, also when nothing controls it yet.
        let is_tile = |device: &Device| device.is_appliance() || !device.can.is_empty();
        Room {
            id,
            name,
            floor,
            scenes: of(&|device| !device.minor && is_scene(device)),
            tiles: of(&|device| !device.minor && !is_scene(device) && is_tile(device)),
            readings: of(&|device| !device.minor && !is_scene(device) && !is_tile(device)),
            more: of(&|device| device.minor),
            warmth: id.and_then(|_| warmth(&here)),
        }
    };
    let sorted = groups(layout).into_iter().flat_map(|(floor, rooms)| rooms.into_iter().map(move |room| (floor, room)));
    let mut rooms: Vec<Room> = sorted.map(|(floor, room)| of(Some(room.id), Some(&room.name), floor)).collect();
    let mut known: HashSet<Uuid> = layout.rooms.iter().map(|room| room.id).collect();
    let others = shown.iter().filter_map(|device| Some((device.room_id?, device.room.as_deref()?)));
    let mut others: Vec<Room> =
        others.filter(|(id, _)| known.insert(*id)).map(|(id, name)| of(Some(id), Some(name), None)).collect();
    others.sort_by_key(|room| (Reverse(room.tiles.len()), room.name.map(str::to_lowercase)));
    rooms.extend(others);
    rooms.extend(Some(of(None, None, None)).filter(|room| !room.is_empty()));
    rooms
}

/// A hub before 0.5.0 only knows the names of rooms. Then all devices with the same one are in the same room here, too.
pub fn with_ids(mut devices: Vec<Device>) -> Vec<Device> {
    for device in devices.iter_mut().filter(|device| device.room_id.is_none()) {
        device.room_id = device.room.as_ref().map(|name| {
            let mut hasher = DefaultHasher::new();
            name.trim().to_lowercase().hash(&mut hasher);
            Uuid::from_u128(hasher.finish().into())
        });
    }
    devices
}

/// What people would look for in a room, by name. One for each real device, because some have several parts, and without
/// the settings of automations.
pub fn things(all: &[Device]) -> Vec<&Device> {
    let is_thing = |device: &&Device| !device.hidden && device.kind != DeviceKind::Setting && device.part_of.is_none();
    let mut things: Vec<&Device> = all.iter().filter(is_thing).collect();
    let mut known = HashSet::new();
    // What people know it by.
    things.sort_by_key(|device| (device.minor, device.can.is_empty()));
    let is_alone = |device: &Device| device.whole() == (device.id, "");
    things.retain(|device| if is_alone(device) { !device.minor } else { known.insert(device.whole()) });
    things.sort_by_key(|device| device.name.to_lowercase());
    things
}

/// What a real device is called: what the names of its parts begin with, such as “Balcony” for “Balcony temperature” and
/// “Balcony humidity”.
pub fn name_of_thing<'a>(device: &'a Device, all: &[Device]) -> &'a str {
    let is_part = |other: &&Device| other.is_one_with(device) && !other.minor && !other.hidden;
    let begins = all.iter().filter(is_part).fold(device.name.as_str(), |name, part| {
        let mut end = 0;
        for (word, other) in name.split_inclusive(' ').zip(part.name.split(' ')) {
            if word.trim_end() != other {
                break;
            }
            end += word.len();
        }
        &name[..end]
    });
    match begins.trim_end() {
        "" => &device.name,
        name => name,
    }
}

/// The name next to what it measures. An icon and the unit say already what “Balcony humidity” is about, so it's only
/// “Balcony” there. “Clear” says nothing about what is clear, so it's the other way round for the two parts of “Hall alarm”:
/// “Smoke” and “Carbon monoxide”, as long as nothing else in the room notices the same. “Front door” stays as it is, because
/// nothing else in that device needs a name.
pub fn name_beside<'a>(device: &'a Device, others: &[&Device]) -> Cow<'a, str> {
    let whole = Cow::Borrowed(device.name.as_str());
    let Some(what) = device.what.as_deref().filter(|_| device.reachable) else { return whole };
    let what_it_is = what.replace('_', " ");
    let thing = device.name.strip_suffix(&what_it_is).map(str::trim_end).filter(|thing| !thing.is_empty());
    let Some(thing) = thing else { return whole };
    let parts = others.iter().filter(|other| other.is_one_with(device) && other.name.starts_with(thing)).count();
    let alike = others.iter().filter(|other| other.what == device.what).count();
    match device.unit {
        _ if parts < 2 => whole,
        Some(_) => Cow::Borrowed(thing),
        None if alike < 2 => Cow::Owned(hub_words::capital(&what_it_is)),
        None => whole,
    }
}

/// Rooms that most homes have, without those that are there already.
pub fn ideas(layout: &Layout) -> Vec<&'static str> {
    const USUAL: [&str; 8] =
        ["Living room", "Kitchen", "Bedroom", "Bathroom", "Hallway", "Office", "Laundry room", "Garage"];
    USUAL.into_iter().filter(|name| !layout.rooms.iter().any(|room| is_same(&room.name, name))).collect()
}

/// What makes devices as they are now again after a change to one of them. The other parts of the same thing come along into
/// another room if they were in the same one, so they go back as well. Whatever controls a lamp is always where the lamp is.
pub fn back(all: &[Device], id: Uuid, change: &ChangeDevice) -> Vec<(Uuid, ChangeDevice)> {
    let Some(device) = all.iter().find(|device| device.id == id) else { return Vec::new() };
    let mut before = ChangeDevice {
        name: change.name.as_ref().map(|_| device.name.clone()),
        hidden: change.hidden.map(|_| device.hidden),
        ..ChangeDevice::default()
    };
    if change.room.is_none() && change.room_id.is_none() {
        return vec![(id, before)];
    }
    // A hub that knows no ids goes by the name.
    before.room = Some(device.room.clone().unwrap_or_default());
    before.room_id = device.room_id;
    before.only_this_part = true;
    let only_room = ChangeDevice { name: None, hidden: None, ..before.clone() };
    let comes_along = |other: &&Device| {
        let is_free = other.part_of.is_none() && other.id != id;
        is_free && other.is_one_with(device) && other.room_id == device.room_id
    };
    let others = all.iter().filter(comes_along).filter(|_| !change.only_this_part);
    [(id, before)].into_iter().chain(others.map(|other| (other.id, only_room.clone()))).collect()
}

// Sorting them

/// On which floor a room is, and how many others are before it there.
pub fn place_in(layout: &Layout, room: Uuid) -> Option<(Option<Uuid>, usize)> {
    let floor = layout.room(room)?.floor;
    Some((floor, layout.on(floor).position(|other| other.id == room)?))
}

/// With a room in another place.
pub fn arranged(layout: &Layout, room: Uuid, floor: Option<Uuid>, at: usize) -> Layout {
    let Some(room) = layout.room(room) else { return layout.clone() };
    let floors = layout.floors.iter().map(|floor| Some(floor.id)).chain([None]);
    let rooms = floors.flat_map(|on| {
        let mut rooms: Vec<_> = layout.on(on).filter(|other| other.id != room.id).cloned().collect();
        if on == floor {
            rooms.insert(at.min(rooms.len()), house::Room { floor, ..room.clone() });
        }
        rooms
    });
    Layout { floors: layout.floors.clone(), rooms: rooms.collect() }
}

/// What somebody drags a room over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Over {
    Room(Uuid),
    /// The name of a floor, or the one above the rooms that are on none.
    Floor(Option<Uuid>),
}

/// The same while somebody drags a room: it takes the place of what is under it, wherever it comes from.
pub fn dragged(layout: &Layout, room: Uuid, over: Over) -> Layout {
    let Some((floor, at)) = place_in(layout, room) else { return layout.clone() };
    match over {
        Over::Room(other) if other != room => match place_in(layout, other) {
            // Without the one that is dragged, everything after it is one place earlier.
            Some((there, index)) => arranged(layout, room, there, index),
            None => layout.clone(),
        },
        // Up and out of its floor, to the end of the one above it.
        Over::Floor(on) if on == floor => {
            let shown = groups(layout);
            let above = shown.iter().take_while(|(other, _)| other.map(|other| other.id) != floor).last();
            match above {
                Some((above, rooms)) => arranged(layout, room, above.map(|above| above.id), rooms.len()),
                None => arranged(layout, room, floor, at),
            }
        }
        Over::Floor(on) => arranged(layout, room, on, 0),
        Over::Room(_) => layout.clone(),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{super::tests::device, *};

    const fn id(number: u128) -> Uuid {
        Uuid::from_u128(number)
    }

    /// Two floors with two rooms each, and a shed.
    fn home() -> Layout {
        let floor = |number, name: &str| Floor { id: id(number), name: name.into() };
        let room = |number, name: &str, floor: Option<u128>| house::Room {
            id: id(number),
            name: name.into(),
            floor: floor.map(id),
        };
        Layout {
            floors: vec![floor(1, "Ground floor"), floor(2, "Upstairs")],
            rooms: vec![
                room(11, "Hall", Some(1)),
                room(12, "Kitchen", Some(1)),
                room(21, "Bedroom", Some(2)),
                room(22, "Bathroom", Some(2)),
                room(31, "Shed", None),
            ],
        }
    }

    fn told(layout: &Layout) -> String {
        let group = |(floor, rooms): (Option<&Floor>, Vec<&house::Room>)| {
            let rooms: Vec<_> = rooms.iter().map(|room| room.name.as_str()).collect();
            format!("{}: {}", floor.map_or("None", |floor| &floor.name), rooms.join(", "))
        };
        groups(layout).into_iter().map(group).collect::<Vec<_>>().join("; ")
    }

    #[test]
    fn everything_has_its_place() {
        let all = [
            device(json!({ "name": "Roof", "can": ["on"] })),
            device(json!({ "name": "Spots", "room": "Kitchen", "room_id": id(12), "can": ["on", "off"] })),
            device(json!({ "name": "Battery", "room": "Kitchen", "room_id": id(12), "kind": "sensor", "minor": true })),
            device(json!({ "name": "Air", "room": "Bathroom", "room_id": id(22), "kind": "sensor",
                "what": "temperature", "value": 23 })),
            device(json!({ "name": "Lamp", "room": "Shed", "room_id": id(31), "kind": "light", "parts": [] })),
            device(json!({ "name": "Old", "room": "Attic", "room_id": id(99), "hidden": true })),
        ];
        let home = home();
        let names = |with_hidden| rooms(&all, &home, with_hidden).iter().map(|room| room.name).collect::<Vec<_>>();
        let known = ["Bedroom", "Bathroom", "Hall", "Kitchen", "Shed"].map(Some);
        assert_eq!(names(false), [&known[..], &[None]].concat());
        assert_eq!(names(true), [&known[..], &[Some("Attic"), None]].concat(), "a room that is not in the list yet");
        let rooms = rooms(&all, &home, false);
        assert_eq!((rooms[1].readings.len(), rooms[1].warmth.clone()), (1, Some((23., "°C".into()))));
        assert_eq!((rooms[3].tiles.len(), rooms[3].more.len(), rooms[0].is_empty()), (1, 1, true));
        assert_eq!((rooms[4].tiles.len(), rooms[4].readings.len()), (1, 0), "nothing controls the lamp yet");
        assert_eq!(rooms[1].floor.map(|floor| floor.name.as_str()), Some("Upstairs"));
    }

    #[test]
    fn an_older_hub_only_has_names() {
        let all = with_ids(vec![
            device(json!({ "name": "Roof", "can": ["on"] })),
            device(json!({ "name": "Air", "room": "Bath", "can": ["on"] })),
            device(json!({ "name": "Spots", "room": "kitchen", "can": ["on"] })),
            device(json!({ "name": "Oven", "room": "Kitchen", "can": ["on"] })),
        ]);
        let layout = Layout::default();
        let rooms = rooms(&all, &layout, false);
        let shown: Vec<_> = rooms.iter().map(|room| (room.name, room.tiles.len())).collect();
        assert_eq!(shown, [(Some("kitchen"), 2), (Some("Bath"), 1), (None, 1)]);
    }

    #[test]
    fn a_room_goes_where_somebody_drags_it() {
        let home = home();
        let drag = |room, over| told(&dragged(&home, id(room), over));
        assert_eq!(told(&home), "Upstairs: Bedroom, Bathroom; Ground floor: Hall, Kitchen; None: Shed");
        // Down and up within a floor.
        let turned = "Upstairs: Bathroom, Bedroom; Ground floor: Hall, Kitchen; None: Shed";
        assert_eq!((drag(21, Over::Room(id(22))), drag(22, Over::Room(id(21)))), (turned.into(), turned.into()));
        assert_eq!(
            drag(22, Over::Floor(Some(id(1)))),
            "Upstairs: Bedroom; Ground floor: Bathroom, Hall, Kitchen; None: Shed"
        );
        assert_eq!(
            drag(11, Over::Floor(Some(id(1)))),
            "Upstairs: Bedroom, Bathroom, Hall; Ground floor: Kitchen; None: Shed"
        );
        assert_eq!(drag(31, Over::Room(id(12))), "Upstairs: Bedroom, Bathroom; Ground floor: Hall, Shed, Kitchen");
        // There is nothing above the highest.
        assert_eq!(drag(21, Over::Floor(Some(id(2)))), told(&home));
        assert_eq!(place_in(&dragged(&home, id(31), Over::Room(id(12))), id(31)), Some((Some(id(1)), 1)));
    }

    #[test]
    fn a_change_is_undone_for_everything_that_came_along() {
        let of = |number, room: Option<u128>| {
            let room_name = room.and_then(|room| home().room(id(room)).map(|room| room.name.clone()));
            device(json!({ "id": id(number), "name": format!("Button {number}"), "room": room_name,
                "room_id": room.map(id), "details": { "inside": id(50) } }))
        };
        let all = [
            of(1, Some(12)),
            of(2, Some(12)),
            of(3, Some(11)),
            device(json!({ "id": id(4), "room_id": id(12) })),
            Device { part_of: Some(id(4)), ..of(5, Some(12)) },
        ];
        let to_bath = ChangeDevice { room: Some("Bathroom".into()), room_id: Some(id(22)), ..ChangeDevice::default() };
        let to_kitchen = ChangeDevice { room: Some("Kitchen".into()), room_id: Some(id(12)), ..to_bath.clone() };
        let to_kitchen = ChangeDevice { only_this_part: true, ..to_kitchen };
        let expected = [(id(1), to_kitchen.clone()), (id(2), to_kitchen)];
        assert_eq!(back(&all, id(1), &to_bath), expected);
        let only = ChangeDevice { only_this_part: true, ..to_bath.clone() };
        assert_eq!(back(&all, id(1), &only), expected[..1]);
        assert_eq!(back(&all, id(4), &to_bath).len(), 1, "it has no other parts");
        // Out of every room again.
        let nowhere = back(&[of(1, None)], id(1), &to_bath);
        assert_eq!((nowhere[0].1.room.as_deref(), nowhere[0].1.room_id), (Some(""), None));
        // What didn't change stays out of it.
        let hide = ChangeDevice { hidden: Some(true), ..ChangeDevice::default() };
        assert_eq!(
            back(&all, id(1), &hide),
            [(id(1), ChangeDevice { hidden: Some(false), ..ChangeDevice::default() })]
        );
    }

    #[test]
    fn a_device_with_several_parts_is_one_thing() {
        let of = |name: &str, more: serde_json::Value| {
            let mut whole = json!({ "id": Uuid::new_v4(), "name": name });
            whole.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            device(whole)
        };
        let all = [
            of("Oven", json!({ "room_id": id(12), "can": ["on"] })),
            of("Air", json!({ "kind": "sensor", "details": { "inside": id(5) } })),
            of("Air battery", json!({ "kind": "sensor", "minor": true, "details": { "inside": id(5) } })),
            of("Signal", json!({ "minor": true })),
            of("Signal of a plugin", json!({ "id": id(6), "minor": true, "details": { "inside": id(6) } })),
            of("Old", json!({ "hidden": true })),
            of("Brightness", json!({ "kind": "setting", "can": ["target"] })),
            of("Lamp", json!({ "can": ["on"] })),
        ];
        assert_eq!(things(&all).iter().map(|one| one.name.as_str()).collect::<Vec<_>>(), ["Air", "Lamp", "Oven"]);
        let part = |name: &str| of(name, json!({ "kind": "sensor", "details": { "inside": id(7) } }));
        let all = [part("Big balcony temperature"), part("Big balcony humidity"), of("Big oven", json!({}))];
        assert_eq!([0, 2].map(|index| name_of_thing(&all[index], &all)), ["Big balcony", "Big oven"]);
        let all = [part("Left"), part("Right")];
        assert_eq!(name_of_thing(&all[0], &all), "Left");
        assert_eq!(ideas(&home())[..3], ["Living room", "Hallway", "Office"]);
    }

    #[test]
    fn a_name_does_not_repeat_what_the_icon_says() {
        let one = |inside, name: &str, what: &str, unit: Option<&str>| {
            let details = json!({ "inside": id(inside) });
            device(json!({ "kind": "sensor", "name": name, "what": what, "unit": unit, "details": details }))
        };
        let all = [
            one(1, "Balcony temperature", "temperature", Some("°C")),
            one(1, "Balcony humidity", "humidity", Some("%")),
            one(2, "Front door", "door", None),
            one(3, "Humidity", "humidity", Some("%")),
            one(4, "Hall smoke", "smoke", None),
            one(4, "Hall carbon monoxide", "carbon_monoxide", None),
            one(5, "Stairs smoke", "smoke", None),
        ];
        let named = |all: &[Device]| {
            let all: Vec<&Device> = all.iter().collect();
            all.iter().map(|device| name_beside(device, &all).into_owned()).collect::<Vec<_>>()
        };
        let mut names = vec!["Balcony", "Balcony", "Front door", "Humidity", "Smoke", "Carbon monoxide"];
        assert_eq!(named(&all[..6]), names);
        // Which of the two would it be?
        names[4] = "Hall smoke";
        assert_eq!(named(&all), [&names[..], &["Stairs smoke"]].concat());
    }
}
