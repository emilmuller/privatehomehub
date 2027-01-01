//! The Thread network as a picture: who passes the messages of a device on until they are at the hub, and how good the
//! connections between them are. `arrange` says where each of them is in the picture, and `health` what isn't as it should
//! be.

mod arrange;
mod health;

use std::collections::BTreeMap;

use hub_protocol::house::{Device, ThreadDevice, ThreadKind, ThreadLink, ThreadMember, ThreadNetwork};
use jiff::Timestamp;
use uuid::Uuid;

pub use arrange::{CORNER, GLOW, NAME, Place, Point, arrange, bend, reach, to_name};
pub use health::{Finding, Grade, Health, Severity, health};

/// Somebody in the picture.
#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    /// Where it is in the network, which can change.
    pub address: u16,
    /// The address of its radio, which can't. None until it has answered.
    pub radio: Option<String>,
    pub who: Who,
    pub name: String,
    pub room: Option<String>,
    pub kind: ThreadKind,
    pub is_border_router: bool,
    /// The next one on the way to the hub, as a place in [`Map::nodes`], and how well the two hear each other.
    pub next: Option<(usize, ThreadLink)>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Who {
    Hub,
    Device(Own),
    /// It hasn't said who it is yet, or it belongs to another system.
    Unknown,
}

/// Whether the hub can talk with a device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Contact {
    Connected,
    /// The smart home has just started, and nobody knows yet whether it's there.
    Connecting,
    /// Since then, if that's known.
    Offline(Option<Timestamp>),
}

/// A device of this home.
#[derive(Debug, Clone, PartialEq)]
pub struct Own {
    /// The first of its parts in the hub, where people look for it. None for a moment after it was added.
    pub id: Option<Uuid>,
    pub contact: Contact,
    pub drops: u32,
    pub sent: u64,
    pub heard: u64,
}

impl Node {
    pub fn own(&self) -> Option<&Own> {
        if let Who::Device(own) = &self.who { Some(own) } else { None }
    }

    pub fn is_hub(&self) -> bool {
        self.who == Who::Hub
    }

    pub fn is_router(&self) -> bool {
        self.kind == ThreadKind::Router
    }

    /// Whether the other one is the same, also if only one of the two knows the address of its radio.
    pub fn is_same(&self, other: &Self) -> bool {
        match (&self.radio, &other.radio) {
            (Some(one), Some(other)) => one == other,
            _ => self.address == other.address,
        }
    }
}

/// Two that hear each other.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub ends: [usize; 2],
    pub link: ThreadLink,
    /// Messages of a device go over it on their way to the hub.
    pub is_way: bool,
}

/// A device of this home that isn't in the picture.
#[derive(Debug, Clone, PartialEq)]
pub struct Absent {
    pub own: Own,
    pub name: String,
    pub room: Option<String>,
}

/// Everyone, with the hub first.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Map {
    pub nodes: Vec<Node>,
    pub lines: Vec<Line>,
    pub absent: Vec<Absent>,
}

/// How good a connection is, in three steps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Strength {
    Weak,
    Medium,
    Strong,
}

impl Strength {
    pub fn words(self) -> &'static str {
        match self {
            Self::Weak => "Weak",
            Self::Medium => "Medium",
            Self::Strong => "Strong",
        }
    }
}

/// None as long as nobody has said it.
pub fn strength(link: &ThreadLink) -> Option<Strength> {
    match link.quality? {
        3.. => Some(Strength::Strong),
        2 => Some(Strength::Medium),
        _ => Some(Strength::Weak),
    }
}

/// Such as `−62 dBm`, with the sign that people write and not the one of a keyboard.
pub fn signal(dbm: i8) -> String {
    format!("{}{} dBm", if dbm < 0 { "−" } else { "" }, dbm.unsigned_abs())
}

/// What a connection costs in the eyes of Thread, which takes the cheapest way.
fn cost(link: &ThreadLink) -> u32 {
    match strength(link) {
        Some(Strength::Strong) => 1,
        Some(Strength::Medium) => 2,
        Some(Strength::Weak) => 4,
        // Messages do get through there, and nobody knows how well.
        None => 6,
    }
}

/// What both ends say about their connection, where the worse one counts.
fn worse(one: &ThreadLink, other: &ThreadLink) -> ThreadLink {
    let least = |one: Option<u8>, other: Option<u8>| one.into_iter().chain(other).min();
    ThreadLink {
        to: one.to,
        quality: least(one.quality, other.quality),
        signal: one.signal.into_iter().chain(other.signal).min(),
        lost: one.lost.into_iter().chain(other.lost).max(),
    }
}

/// The part of a device that stands for all of it, and its name. One that has several parts has a name of its own.
fn part_of<'a>(of: &ThreadDevice, all: &'a [Device]) -> (Option<&'a Device>, String) {
    let parts: Vec<&Device> = all.iter().filter(|part| part.details.inside == Some(of.device)).collect();
    let main = parts.iter().min_by_key(|part| (part.minor, part.hidden, part.kind)).copied();
    let only = main.filter(|_| parts.iter().filter(|part| !part.minor).count() == 1);
    (main, only.map_or_else(|| of.name.clone(), |only| only.name.clone()))
}

fn own(of: &ThreadDevice, part: Option<&Device>) -> Own {
    let ThreadDevice { is_connected, drops, sent, heard, .. } = *of;
    let contact = match part {
        _ if is_connected => Contact::Connected,
        Some(part) if part.is_connecting() => Contact::Connecting,
        part => Contact::Offline(part.and_then(|part| part.silent_since)),
    };
    Own { id: part.map(|part| part.id), contact, drops, sent, heard }
}

fn node(member: &ThreadMember, network: &ThreadNetwork, all: &[Device]) -> Node {
    let device = network.devices.iter().find(|device| device.address == Some(member.address));
    let known = Node {
        address: member.address,
        radio: member.radio_address.clone(),
        who: Who::Unknown,
        name: String::new(),
        room: None,
        kind: member.kind,
        is_border_router: member.is_border_router,
        next: None,
    };
    if member.is_hub {
        return Node { who: Who::Hub, name: "Your hub".into(), ..known };
    }
    if let Some(device) = device {
        let (part, name) = part_of(device, all);
        return Node {
            who: Who::Device(own(device, part)),
            name,
            room: part.and_then(|part| part.room.clone()),
            ..known
        };
    }
    // Most say nothing.
    let said = [&member.product, &member.maker].into_iter().flatten().find(|said| !said.is_empty());
    let name = match said {
        Some(name) => name.clone(),
        None if member.is_border_router => "Border router".into(),
        None => "Unknown device".into(),
    };
    Node { name, ..known }
}

impl Map {
    /// Everyone in the network, with the devices of the hub that they are.
    pub fn new(network: &ThreadNetwork, all: &[Device]) -> Self {
        let mut nodes: Vec<Node> = network.members.iter().map(|member| node(member, network, all)).collect();
        if !nodes.iter().any(Node::is_hub) {
            let hub = ThreadMember { is_hub: true, address: u16::MAX, kind: ThreadKind::Router, ..Default::default() };
            nodes.push(node(&hub, network, all));
        }
        // So that the picture stays as it is when something else about the network changes. What is in the same room is
        // near each other there as well.
        nodes.sort_by_cached_key(|node| {
            let room = node.room.as_ref().map(|room| room.to_lowercase());
            (!node.is_hub(), room.is_none(), room, node.name.to_lowercase(), node.radio.clone(), node.address)
        });
        let places: BTreeMap<u16, usize> =
            nodes.iter().enumerate().map(|(place, node)| (node.address, place)).collect();
        let mut links: BTreeMap<[usize; 2], ThreadLink> = BTreeMap::new();
        for member in &network.members {
            for link in &member.links {
                let (Some(from), Some(to)) = (places.get(&member.address), places.get(&link.to)) else { continue };
                if from != to {
                    let both = links.entry([*from.min(to), *from.max(to)]);
                    both.and_modify(|known| *known = worse(known, link)).or_insert_with(|| link.clone());
                }
            }
        }
        let lines = links.into_iter().map(|(ends, link)| Line { ends, link, is_way: false });
        let mut map = Self { nodes, lines: lines.collect(), absent: absent(network, all) };
        map.find_ways();
        map
    }

    /// Finds the cheapest way from everyone to the hub, as Thread does. Only routers pass messages on.
    fn find_ways(&mut self) {
        let hub = self.nodes.iter().position(Node::is_hub).unwrap_or(0);
        let mut costs: Vec<Option<(u32, u32)>> = vec![None; self.nodes.len()];
        let mut is_done = vec![false; self.nodes.len()];
        costs[hub] = Some((0, 0));
        while let Some((cost_here, here)) =
            (0..self.nodes.len()).filter(|one| !is_done[*one]).filter_map(|one| Some((costs[one]?, one))).min()
        {
            is_done[here] = true;
            if here != hub && !self.nodes[here].is_router() {
                continue;
            }
            for line in &self.lines {
                let there = match line.ends {
                    [one, other] if one == here => other,
                    [one, other] if other == here => one,
                    _ => continue,
                };
                let whole = (cost_here.0 + cost(&line.link), cost_here.1 + 1);
                if !is_done[there] && costs[there].is_none_or(|before| whole < before) {
                    costs[there] = Some(whole);
                    self.nodes[there].next = Some((here, line.link.clone()));
                }
            }
        }
        for line in &mut self.lines {
            let [one, other] = line.ends;
            let goes = |from: usize, to: usize| self.nodes[from].next.as_ref().is_some_and(|(next, _)| *next == to);
            line.is_way = goes(one, other) || goes(other, one);
        }
    }

    /// From this one to the hub, with both of them. Only itself if nobody knows its way yet.
    pub fn way(&self, from: usize) -> Vec<usize> {
        let next = |one: &usize| self.nodes[*one].next.as_ref().map(|(next, _)| *next);
        std::iter::successors(Some(from), next).collect()
    }

    /// Everyone whose messages go through this one.
    pub fn behind(&self, one: usize) -> Vec<usize> {
        if self.nodes[one].is_hub() {
            return Vec::new();
        }
        (0..self.nodes.len()).filter(|other| *other != one && self.way(*other).contains(&one)).collect()
    }

    /// Everyone whom the hub can't reach without this one: other routers that nobody else hears, with all that is behind
    /// them. Those that only have this one as their router look for another one, and nobody knows whether there is one.
    pub fn cut_off_without(&self, one: usize) -> Vec<usize> {
        if self.nodes[one].is_hub() {
            return Vec::new();
        }
        let mut reached = vec![false; self.nodes.len()];
        let mut open: Vec<usize> = self.nodes.iter().position(Node::is_hub).into_iter().collect();
        while let Some(here) = open.pop() {
            if here == one || std::mem::replace(&mut reached[here], true) {
                continue;
            }
            if self.nodes[here].is_router() || self.nodes[here].is_hub() {
                let others = self.lines.iter().filter(|line| line.ends.contains(&here)).flat_map(|line| line.ends);
                open.extend(others.filter(|other| *other != here));
            }
        }
        let depends = |other: &usize| {
            let node = &self.nodes[*other];
            let has_it_as_router = !node.is_router() && node.next.as_ref().is_some_and(|(next, _)| *next == one);
            *other != one && !reached[*other] && node.next.is_some() && !has_it_as_router
        };
        (0..self.nodes.len()).filter(depends).collect()
    }

    /// The devices that have this one as their router.
    pub fn children(&self, one: usize) -> Vec<usize> {
        let is_child = |node: &Node| {
            !node.is_router() && !node.is_hub() && node.next.as_ref().is_some_and(|(next, _)| *next == one)
        };
        (0..self.nodes.len()).filter(|other| is_child(&self.nodes[*other])).collect()
    }

    /// The connections of this one, the best first.
    pub fn lines_of(&self, one: usize) -> Vec<(usize, &Line)> {
        let other = |line: &Line| if line.ends[0] == one { line.ends[1] } else { line.ends[0] };
        let mut lines: Vec<_> =
            self.lines.iter().filter(|line| line.ends.contains(&one)).map(|line| (other(line), line)).collect();
        lines.sort_by_key(|(other, line)| {
            (!line.is_way, std::cmp::Reverse(line.link.quality), std::cmp::Reverse(line.link.signal), *other)
        });
        lines
    }

    /// The part of the hub with this id.
    pub fn place_of(&self, device: Uuid) -> Option<usize> {
        self.nodes.iter().position(|node| node.own().is_some_and(|own| own.id == Some(device)))
    }
}

fn absent(network: &ThreadNetwork, all: &[Device]) -> Vec<Absent> {
    let is_shown = |address: u16| network.members.iter().any(|member| member.address == address);
    let missing = network.devices.iter().filter(|device| !device.address.is_some_and(is_shown));
    let mut absent: Vec<Absent> = missing
        .map(|device| {
            let (part, name) = part_of(device, all);
            Absent { own: own(device, part), name, room: part.and_then(|part| part.room.clone()) }
        })
        .collect();
    // Those that are gone since a short time come first.
    absent.sort_by_cached_key(|one| (std::cmp::Reverse(one.own.contact), one.name.to_lowercase()));
    absent
}

#[cfg(test)]
pub(crate) mod tests {
    use serde_json::json;

    use super::*;

    /// A part of the device that has the same number in the smart home.
    pub fn device(number: u128, name: &str, room: Option<&str>) -> Device {
        serde_json::from_value(json!({
            "id": Uuid::from_u128(number + 100),
            "plugin": Uuid::nil(),
            "name": name,
            "kind": "switch",
            "room": room,
            "reachable": true,
            "details": { "inside": Uuid::from_u128(number) },
            "changed_at": Timestamp::UNIX_EPOCH,
        }))
        .unwrap()
    }

    pub fn link(to: u16, quality: u8) -> ThreadLink {
        ThreadLink { to, quality: Some(quality), ..ThreadLink::default() }
    }

    pub fn member(address: u16, kind: ThreadKind, links: Vec<ThreadLink>) -> ThreadMember {
        ThreadMember { address, radio_address: Some(format!("{address:016x}")), kind, links, ..ThreadMember::default() }
    }

    pub fn thread_device(number: u128, name: &str, address: Option<u16>) -> ThreadDevice {
        ThreadDevice {
            device: Uuid::from_u128(number),
            name: name.into(),
            address,
            is_connected: address.is_some(),
            ..ThreadDevice::default()
        }
    }

    /// The hub hears the plug well and the lamp badly, the lamp hears the plug, and the heater only hears the lamp. Two
    /// sensors sleep at the plug and at the heater, and something unknown is a border router.
    pub fn home() -> (ThreadNetwork, Vec<Device>) {
        const HUB: u16 = 0x0400;
        const PLUG: u16 = 0x0800;
        const LAMP: u16 = 0x0C00;
        const HEATER: u16 = 0x1000;
        const SPEAKER: u16 = 0x1400;
        use ThreadKind::{Router, Sleeping};
        let hub =
            ThreadMember { is_hub: true, ..member(HUB, Router, vec![link(PLUG, 3), link(LAMP, 1), link(SPEAKER, 2)]) };
        let speaker = ThreadMember {
            is_border_router: true,
            maker: Some("Apple".into()),
            ..member(SPEAKER, Router, vec![link(HUB, 3)])
        };
        let members = vec![
            member(LAMP, Router, vec![link(HUB, 2), link(PLUG, 3), link(HEATER, 2)]),
            member(HEATER, Router, vec![link(LAMP, 3)]),
            member(HEATER | 1, Sleeping, vec![link(HEATER, 1)]),
            hub,
            member(PLUG, Router, vec![link(HUB, 3), link(LAMP, 3)]),
            member(PLUG | 7, Sleeping, vec![link(PLUG, 3)]),
            speaker,
        ];
        let devices = vec![
            thread_device(1, "Plug", Some(PLUG)),
            thread_device(2, "Lamp", Some(LAMP)),
            thread_device(3, "Heater", Some(HEATER)),
            thread_device(4, "Window", Some(HEATER | 1)),
            thread_device(5, "Motion", Some(PLUG | 7)),
            thread_device(6, "Garage plug", None),
        ];
        let network = ThreadNetwork {
            state: hub_protocol::house::ThreadState::Joined,
            is_complete: true,
            members,
            devices,
            ..ThreadNetwork::default()
        };
        let all = vec![
            device(1, "Coffee machine", Some("Kitchen")),
            device(2, "Lamp", Some("Living room")),
            device(3, "Heater", Some("Bathroom")),
            device(4, "Window", Some("Bathroom")),
            device(5, "Motion", Some("Hallway")),
            device(6, "Garage plug", None),
        ];
        (network, all)
    }

    pub fn place(map: &Map, name: &str) -> usize {
        map.nodes.iter().position(|node| node.name == name).unwrap_or_else(|| panic!("no {name}"))
    }

    #[test]
    fn messages_take_the_cheapest_way() {
        let (network, all) = home();
        let map = Map::new(&network, &all);
        let way = |name: &str| -> Vec<&str> {
            map.way(place(&map, name)).into_iter().map(|one| map.nodes[one].name.as_str()).collect()
        };
        assert_eq!(way("Window"), ["Window", "Heater", "Lamp", "Coffee machine", "Your hub"]);
        assert_eq!(way("Motion"), ["Motion", "Coffee machine", "Your hub"], "it is called what its only part is");
        assert_eq!(way("Apple"), ["Apple", "Your hub"]);
        let direct = map.lines.iter().find(|line| line.ends.contains(&0) && line.ends.contains(&place(&map, "Lamp")));
        let direct = direct.unwrap();
        assert!(!direct.is_way);
        assert_eq!(strength(&direct.link), Some(Strength::Weak), "the worse of the two counts");
        assert_eq!(map.lines.len(), 7);
        assert_eq!(map.absent.iter().map(|one| one.name.as_str()).collect::<Vec<_>>(), ["Garage plug"]);
    }

    #[test]
    fn knows_what_depends_on_whom() {
        let (network, all) = home();
        let map = Map::new(&network, &all);
        let names =
            |places: Vec<usize>| -> Vec<&str> { places.into_iter().map(|one| map.nodes[one].name.as_str()).collect() };
        let at = |name| place(&map, name);
        assert_eq!(names(map.behind(at("Coffee machine"))), ["Heater", "Window", "Motion", "Lamp"]);
        assert_eq!(names(map.cut_off_without(at("Coffee machine"))), [""; 0], "the lamp also hears the hub");
        assert_eq!(names(map.cut_off_without(at("Lamp"))), ["Heater", "Window"]);
        assert_eq!(names(map.cut_off_without(at("Heater"))), [""; 0], "the window can look for another router");
        assert_eq!(names(map.children(at("Heater"))), ["Window"]);
        assert_eq!(names(map.behind(0)), [""; 0]);
    }

    #[test]
    fn a_hub_that_only_depends_on_another_router_has_a_way_too() {
        let hub = ThreadMember { is_hub: true, ..member(0x0801, ThreadKind::Awake, vec![link(0x0800, 2)]) };
        let members = vec![
            member(0x0800, ThreadKind::Router, vec![link(0x0C00, 3)]),
            hub,
            member(0x0C00, ThreadKind::Router, vec![link(0x0800, 3)]),
        ];
        let map = Map::new(&ThreadNetwork { members, ..ThreadNetwork::default() }, &[]);
        assert_eq!((map.way(2).len(), map.nodes[0].is_hub(), map.nodes[1].name.as_str()), (3, true, "Unknown device"));
        let nothing = Map::new(&ThreadNetwork::default(), &[]);
        assert_eq!((nothing.nodes.len(), nothing.lines.len()), (1, 0), "there is always the hub");
    }
}
