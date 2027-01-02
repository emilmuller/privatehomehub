//! The networks in which the devices are: the one of the home, and a Thread network if there is an antenna.
//!
//! A device can say in both that it is there, such as one with Thread when a speaker in the home is a border router. Then
//! the shorter way counts, and the other one is there for when the antenna is gone.

use std::{
    collections::{BTreeMap, BTreeSet},
    future::pending,
    net::{IpAddr, Ipv6Addr, SocketAddr, SocketAddrV6},
    sync::Arc,
    time::Duration,
};

use futures::FutureExt;
use hub_matter::{Controller, Datagram, Heard, Keys, KeysError, Memory, Place, Reaches, Versions, Wire};
use hub_thread::{Host, Join, Network, Pinger, Port, Socket, State as ThreadState, ThreadError};
use tokio::sync::{mpsc, watch};

use crate::{
    lan::{Lan, OWN_PORT, look_around, place_of},
    network::{InThread, Messages},
};

/// What devices register as that belong to a home, and those that wait to be added to one.
pub(crate) const MATTER: &str = "_matter._tcp";
pub(crate) const WAITS: &str = "_matterc._udp";

/// Numbers of devices from here on are given by the hub, which knows its own devices. Home Assistant counts from 1 in the
/// same home, and whatever it adds later belongs here as well.
pub(crate) const OWN_NUMBERS: u64 = 1 << 32;

/// How long a ping may take in the Thread network, in which each message goes from router to router.
const PING: Duration = Duration::from_secs(5);

#[derive(Debug, thiserror::Error)]
pub enum HouseError {
    #[error(transparent)]
    Thread(#[from] ThreadError),
    #[error(transparent)]
    Keys(#[from] KeysError),
}

/// What says in a network that it is there.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Registered {
    name: String,
    is_waiting: bool,
    /// Such as `SII=5000`.
    details: Vec<String>,
    /// None if it has said goodbye.
    pub place: Option<Place>,
    /// Goes up whenever it says it again, and then it's certainly there.
    pub fresh: u32,
}

impl Registered {
    /// Its name without what kind of thing it is.
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn new(name: &str, is_waiting: bool, details: Vec<String>, at: Option<SocketAddr>, fresh: u32) -> Self {
        let place = at.map(|address| place_of(address, &details));
        let name = name.split('.').next().unwrap_or(name).to_owned();
        Self { name, is_waiting, details, place, fresh }
    }

    fn detail(&self, name: &str) -> Option<&str> {
        let entries = self.details.iter().filter_map(|entry| entry.split_once('='));
        entries.filter(|(own, _)| own.eq_ignore_ascii_case(name)).map(|(_, value)| value).next()
    }
}

/// A device in a network that waits to be added.
#[derive(Debug, Clone, PartialEq)]
pub struct Waiting {
    /// Tells it apart from others, see [`Code::fits`](hub_matter::Code::fits).
    pub mark: u16,
    pub made: Option<(u16, u16)>,
    pub place: Place,
}

/// What there is around right now.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Around {
    pub waiting: Vec<Waiting>,
    /// The antenna is there, and in its network.
    pub has_thread: bool,
}

/// A device of this home, as it was known before.
#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    pub number: u64,
    /// The number of the last thing that happened there.
    pub last_event: Option<u64>,
    /// Where it was then.
    pub place: Option<Place>,
    /// The values that are still there from then.
    pub versions: Versions,
}

/// All devices of the home that can be reached.
pub struct House {
    pub devices: Controller,
    pub around: watch::Receiver<Around>,
    /// What there is to know about the Thread network, while the hub is in one.
    pub(crate) in_network: watch::Sender<Option<InThread>>,
    /// The number of the home in the Matter network.
    number: u64,
    says_around: watch::Sender<Around>,
    threads: mpsc::UnboundedSender<Thread>,
    /// For whoever wants to know whether a device is in the Thread network at all.
    pings: watch::Sender<Option<(Pinger, watch::Receiver<ThreadState>)>>,
    in_thread: watch::Sender<Vec<Registered>>,
    /// Where devices were before, as if they had registered there.
    before: Vec<Registered>,
}

impl House {
    /// Keeps in touch with every device in the network at home that belongs to this home. What the devices say goes to
    /// `heard`. Those that are `gone` were removed, even if they don't know it.
    pub async fn open(
        keys: &Keys,
        known: &[Node],
        mut gone: BTreeSet<u64>,
        heard: mpsc::UnboundedSender<Heard>,
        memory: Memory,
    ) -> Result<Self, HouseError> {
        // That isn't a device. Home Assistant may still be running, and then it is there under the number that it had, which
        // is the hub's own now.
        gone.insert(keys.node());
        let (to_devices, goes) = mpsc::unbounded_channel();
        let (came, from_devices) = mpsc::unbounded_channel();
        let (pings, pinger) = watch::channel(None);
        let wire = Wire { to_devices, from_devices, reaches: Some(reaches(pinger)) };
        let devices = Controller::start_with(keys, wire, heard, memory)?;
        for node in known {
            devices.follow_on(node.number, node.last_event, node.versions.clone());
        }
        let home = keys.home()?;
        let before = known.iter().filter(|node| node.place.is_some()).map(|node| Registered {
            name: hub_matter::name_of(node.number, home),
            is_waiting: false,
            details: Vec::new(),
            place: node.place,
            fresh: 0,
        });
        let before = before.collect();
        let lan =
            Lan::open(OWN_PORT).await.inspect_err(|error| tracing::warn!(%error, "Only devices with Thread can be reached"));
        let at_home =
            look_around().inspect_err(|error| tracing::warn!(%error, "No device is found in the network at home"));
        let (threads, joins) = mpsc::unbounded_channel();
        tokio::spawn(carry(goes, came, lan.ok(), joins));
        let ((in_thread, threads_say), (says_around, around)) =
            (watch::channel(vec![]), watch::channel(Around::default()));
        let at_home = at_home.unwrap_or_else(|_| watch::channel(vec![]).1);
        tokio::spawn(find([threads_say, at_home], devices.clone(), home, gone, says_around.clone()));
        let in_network = watch::channel(None).0;
        Ok(Self { devices, around, in_network, number: home, says_around, threads, pings, in_thread, before })
    }

    /// Joins the Thread network as well. The devices in there are found until it ends.
    pub async fn join(&self, antenna: Port, join: Join) -> Result<Network, HouseError> {
        let network = Network::join(antenna, join).await?;
        let messages = Arc::<Messages>::default();
        let socket = network.open(OWN_PORT).await?;
        let _ = self.threads.send(Thread { socket, state: network.state(), messages: messages.clone() });
        let lookout = network.lookout();
        self.in_network.send_replace(Some(InThread {
            home: self.number,
            state: network.state(),
            mesh: lookout.mesh(),
            look: Arc::new(move |time| lookout.look(time)),
            messages,
        }));
        self.pings.send_replace(Some((network.pinger(), network.state())));
        let (mut state, found, around) = (network.state(), self.in_thread.clone(), self.says_around.clone());
        let is_in = move |is_in: bool| {
            around.send_if_modified(|around| std::mem::replace(&mut around.has_thread, is_in) != is_in);
        };
        let (mut before, in_network) = (self.before.clone(), self.in_network.clone());
        tokio::spawn(async move {
            let mut times = BTreeMap::new();
            while state.changed().await.is_ok() {
                let state = state.borrow_and_update();
                let is_here = !matches!(state.role, hub_thread::Role::Off | hub_thread::Role::Searching);
                let mut there = registered(&state, &mut times);
                remember(&mut before, &there);
                if is_here {
                    add_still_there(&mut there, &before, &state);
                }
                found.send_replace(there);
                is_in(is_here);
            }
            found.send_replace(Vec::new());
            in_network.send_replace(None);
            is_in(false);
        });
        Ok(network)
    }
}

/// A Thread network with a port in it.
struct Thread {
    socket: Socket,
    state: watch::Receiver<ThreadState>,
    messages: Arc<Messages>,
}

impl Thread {
    /// Whether an address is in the network. All others are somewhere at home.
    fn has(&self, ip: Ipv6Addr) -> bool {
        let state = self.state.borrow();
        is_inside(ip, &state)
    }
}

pub(crate) fn is_inside(ip: Ipv6Addr, state: &ThreadState) -> bool {
    // A device can have an address from a border router of somebody else, which this node has none of.
    is_near(ip, state) || state.hosts.iter().any(|host| host.addresses.contains(&ip))
}

/// Pings devices in the Thread network. About those with Wi-Fi, nobody here can say anything.
fn reaches(pinger: watch::Receiver<Option<(Pinger, watch::Receiver<ThreadState>)>>) -> Reaches {
    Arc::new(move |address, sleeps| {
        let pinger = pinger.borrow().clone();
        async move {
            let ((pinger, state), SocketAddr::V6(to)) = (pinger?, address) else { return None };
            if !is_inside(*to.ip(), &state.borrow()) {
                return None;
            }
            let is_there = pinger.ping(*to.ip(), PING + sleeps).await;
            if is_there == Some(false) {
                let state = state.borrow();
                tracing::debug!(%to, neighbors = ?state.neighbors, routers = ?state.routers, "A device isn't in the network");
            }
            is_there
        }
        .boxed()
    })
}

/// Whether an address belongs to the same network as one of this node's own.
fn is_near(ip: Ipv6Addr, state: &ThreadState) -> bool {
    state.addresses.iter().any(|own| network_of(own.ip) == network_of(ip))
}

/// The first half of an address, which all in the same network share.
fn network_of(ip: Ipv6Addr) -> u128 {
    u128::from(ip) >> 64
}

/// Brings messages to where their devices are, and back.
async fn carry(
    mut goes: mpsc::UnboundedReceiver<Datagram>,
    came: mpsc::UnboundedSender<Datagram>,
    lan: Option<Lan>,
    mut joins: mpsc::UnboundedReceiver<Thread>,
) {
    let mut thread: Option<Thread> = None;
    loop {
        let from_thread = async {
            match &mut thread {
                Some(thread) => thread.socket.receive().await,
                None => pending().await,
            }
        };
        let from_home = async {
            match &lan {
                Some(lan) => lan.receive().await,
                None => pending().await,
            }
        };
        tokio::select! {
            datagram = goes.recv() => {
                let Some(datagram) = datagram else { return };
                let inside = match (&thread, datagram.address) {
                    (Some(thread), SocketAddr::V6(to)) if thread.has(*to.ip()) => Some((thread, to)),
                    _ => None,
                };
                if let Some((thread, to)) = inside {
                    thread.messages.sent(*to.ip());
                    // When the network has just ended, this is noticed below.
                    let _ = thread.socket.send(to, datagram.bytes);
                } else if let Some(lan) = &lan
                    && let Err(error) = lan.send(&datagram).await
                {
                    tracing::debug!(%error, address = %datagram.address, "A message can't be sent");
                }
            }
            Some(new) = joins.recv() => thread = Some(new),
            datagram = from_thread => match datagram {
                Some(datagram) => {
                    if let Some(thread) = &thread {
                        thread.messages.heard(*datagram.address.ip());
                    }
                    let _ = came.send(Datagram { address: datagram.address.into(), bytes: datagram.bytes });
                }
                None => thread = None,
            },
            datagram = from_home => drop(came.send(datagram)),
        }
    }
}

/// Where the devices of this home are, by what they say in both networks. Thread comes first, because there the hub talks
/// with them itself. The other way is tried when that one doesn't work.
type Places = BTreeMap<u64, [Option<(Place, u32)>; 2]>;

/// Tells the controller where each device of this home is, and everybody else who waits to be added.
async fn find(
    [mut threads, mut at_home]: [watch::Receiver<Vec<Registered>>; 2],
    devices: Controller,
    home: u64,
    gone: BTreeSet<u64>,
    says: watch::Sender<Around>,
) {
    let mut known = Places::new();
    loop {
        let now = {
            let (threads, at_home) = (threads.borrow_and_update(), at_home.borrow_and_update());
            let waiting = waiting([&threads, &at_home]);
            says.send_if_modified(|around| {
                let is_new = around.waiting != waiting;
                around.waiting = waiting;
                is_new
            });
            places([&threads, &at_home], home)
        };
        for (node, place) in news(&known, &now) {
            // Somebody else has added it to this home.
            if node < OWN_NUMBERS && !known.contains_key(&node) && !gone.contains(&node) {
                devices.follow(node);
            }
            tracing::debug!(node, ways = place.len(), "A device has said where it is");
            devices.place(node, place);
        }
        // Whoever was there once is still known, so that it is only followed once.
        let absent = known.into_keys().map(|node| (node, [None; 2]));
        known = absent.chain(now).collect();
        // One of the two may never say anything, because it isn't there.
        let next = async |list: &mut watch::Receiver<Vec<Registered>>| {
            if list.changed().await.is_err() {
                pending::<()>().await;
            }
        };
        tokio::select! {
            () = next(&mut threads) => {}
            () = next(&mut at_home) => {}
            () = says.closed() => return,
        }
    }
}

fn places(lists: [&[Registered]; 2], home: u64) -> Places {
    let mut places = Places::new();
    for (index, list) in lists.into_iter().enumerate() {
        for one in list.iter().filter(|one| !one.is_waiting) {
            let Some(node) = hub_matter::node_of(&one.name, home) else { continue };
            places.entry(node).or_default()[index] = one.place.map(|place| (place, one.fresh));
        }
    }
    places
}

/// What the controller has to hear: where a device is now, or that it is there because it has just said so again.
fn news(before: &Places, now: &Places) -> Vec<(u64, Vec<Place>)> {
    let ways = |places: &Places, node: &u64| -> Vec<(Place, u32)> {
        places.get(node).into_iter().flatten().flatten().copied().collect()
    };
    let nodes: BTreeSet<_> = before.keys().chain(now.keys()).collect();
    let changed = nodes.into_iter().filter_map(|node| {
        let (was, is) = (ways(before, node), ways(now, node));
        let is_new = is.iter().any(|(place, fresh)| !was.iter().any(|(at, before)| at == place && before >= fresh));
        let is_less = is.len() < was.len();
        (is_new || is_less || !before.contains_key(node))
            .then(|| (*node, is.into_iter().map(|(place, _)| place).collect()))
    });
    changed.collect()
}

fn waiting(lists: [&[Registered]; 2]) -> Vec<Waiting> {
    let waiting = lists.into_iter().flatten().filter(|one| one.is_waiting && one.detail("CM") != Some("0"));
    let waiting = waiting.filter_map(|one| {
        let made = one.detail("VP").map(|made| {
            let (maker, product) = made.split_once('+').unwrap_or((made, "0"));
            (maker.parse().unwrap_or(0), product.parse().unwrap_or(0))
        });
        Some(Waiting { mark: one.detail("D")?.parse().ok()?, made, place: one.place? })
    });
    waiting.collect()
}

/// What has registered at the hub's own node, with how often each has done so.
fn registered(state: &ThreadState, times: &mut BTreeMap<String, (u32, u32)>) -> Vec<Registered> {
    let mut found = Vec::new();
    for host in &state.hosts {
        for service in &host.services {
            let is_waiting = service.kind.starts_with(WAITS);
            if !is_waiting && !service.kind.starts_with(MATTER) {
                continue;
            }
            // Its time only goes up when it registers again.
            let (left, fresh) = times.entry(service.name.clone()).or_default();
            if host.expires_in > *left {
                *fresh += 1;
            }
            *left = host.expires_in;
            let address = way_to(host, state).filter(|_| !host.is_gone);
            let address = address.map(|address| SocketAddrV6::new(address, service.port, 0, 0).into());
            found.push(Registered::new(&service.name, is_waiting, entries(&service.details), address, *fresh));
        }
    }
    found
}

/// The address of a device that this node can reach. It may have others, from a border router that is gone.
fn way_to(host: &Host, state: &ThreadState) -> Option<Ipv6Addr> {
    host.addresses.iter().find(|ip| is_near(**ip, state)).or(host.addresses.first()).copied()
}

/// Notes where devices have registered.
fn remember(before: &mut Vec<Registered>, there: &[Registered]) {
    for one in there.iter().filter(|one| one.place.is_some() && !one.is_waiting) {
        match before.iter_mut().find(|known| known.name.eq_ignore_ascii_case(&one.name)) {
            Some(known) => known.clone_from(one),
            None => before.push(one.clone()),
        }
    }
}

/// Adds the devices that were in this network before and aren't registered now. When this node starts, it knows of nobody,
/// and some only register again after minutes. Others can't for hours, because they come with another key than the last
/// time, see `serve_names` in `hub-thread`. But they are where they were.
fn add_still_there(there: &mut Vec<Registered>, before: &[Registered], state: &ThreadState) {
    let is_in = |place: Place| matches!(place.address.ip(), IpAddr::V6(ip) if is_near(ip, state));
    for one in before.iter().filter(|one| one.place.is_some_and(is_in)) {
        match there.iter_mut().find(|other| other.name.eq_ignore_ascii_case(&one.name)) {
            Some(other) if other.place.is_none() => other.clone_from(one),
            Some(_) => {}
            None => there.push(one.clone()),
        }
    }
}

/// The entries of a record in which a device registers, where each one has its length in front.
fn entries(mut record: &[u8]) -> Vec<String> {
    let mut entries = Vec::new();
    while let Some((length, rest)) = record.split_first() {
        let Some((entry, rest)) = rest.split_at_checked((*length).into()) else { break };
        entries.extend(str::from_utf8(entry).map(str::to_owned));
        record = rest;
    }
    entries
}

#[cfg(test)]
mod tests {
    use hub_matter::Pace;
    use hub_thread::{Address, Service};

    use super::*;

    const HOME: u64 = 0xAA;

    fn thread(expires_in: u32) -> ThreadState {
        let service = |name: &str, kind: &str, details: &[u8]| Service {
            name: name.into(),
            kind: format!("{kind}.default.service.arpa."),
            port: 5540,
            details: details.to_vec(),
        };
        let member = |name: &str| service(name, MATTER, b"\x08SII=5000\x07SAI=300\x03T=0");
        let host = |name: &str, services| Host {
            name: name.into(),
            addresses: ["fd00:9::1", "fd00:1::7"].map(|address| address.parse().unwrap()).to_vec(),
            services,
            is_gone: name == "gone",
            expires_in,
        };
        ThreadState {
            addresses: vec![Address { ip: "fd00:1::1".parse().unwrap(), is_mesh_local: true, is_place: false }],
            hosts: vec![
                host("plug", vec![member("00000000000000AA-000000000000000F")]),
                host("gone", vec![member("00000000000000AA-0000000000000010")]),
                host("of-others", vec![member("00000000000000BB-000000000000000F")]),
                host(
                    "new",
                    vec![
                        service("0123456789ABCDEF", WAITS, b"\x06D=3840\x04CM=2\x08VP=5+517"),
                        service("speaker", "_other._tcp", b""),
                    ],
                ),
            ],
            ..ThreadState::default()
        }
    }

    fn at(address: &str) -> Place {
        place_of(address.parse().unwrap(), &["SII=5000".into(), "SAI=300".into()])
    }

    #[test]
    fn finds_the_devices_of_this_home_and_new_ones() {
        let list = registered(&thread(7000), &mut BTreeMap::new());
        let places = places([&list, &[]], HOME);
        assert_eq!(news(&Places::new(), &places), [(15, vec![at("[fd00:1::7]:5540")]), (16, vec![])]);
        let new = waiting([&list, &[]]);
        assert_eq!((new.len(), new[0].mark, new[0].made), (1, 3840, Some((5, 517))));
    }

    #[test]
    fn the_shortest_way_counts() {
        let mut times = BTreeMap::new();
        let mut in_thread = |expires_in| registered(&thread(expires_in), &mut times);
        let name = "00000000000000AA-000000000000000F._matter._tcp.local.";
        let (far, near) = ("192.168.1.20:5540", "[fd00:1::7]:5540");
        let details = vec!["SII=5000".into(), "SAI=300".into()];
        let at_home = [Registered::new(name, false, details, Some(far.parse().unwrap()), 1)];

        let first = places([&[], &at_home], HOME);
        assert_eq!(news(&Places::new(), &first), [(15, vec![at(far)])]);
        let both = places([&in_thread(7000), &at_home], HOME);
        assert_eq!(news(&first, &both), [(15, vec![at(near), at(far)]), (16, vec![])]);
        let later = places([&in_thread(6990), &at_home], HOME);
        assert_eq!(news(&both, &later), [], "nothing is new");
        let again = places([&in_thread(7200), &at_home], HOME);
        assert_eq!(news(&later, &again), [(15, vec![at(near), at(far)])], "it has registered again, so it is there");
        assert_eq!(news(&again, &first), [(15, vec![at(far)])], "the antenna is gone");
        assert_eq!(news(&first, &Places::new()), [(15, vec![])]);
    }

    #[test]
    fn a_device_is_where_it_was_until_it_registers() {
        let mut state = thread(7000);
        let of = |node: &str, at: &str| Registered {
            name: format!("00000000000000AA-{node}"),
            is_waiting: false,
            details: vec![],
            place: Some(Place { address: at.parse().unwrap(), pace: Pace::default() }),
            fresh: 0,
        };
        let lamp = of("000000000000000F", "[fd00:1::7]:5540");
        let before = [lamp.clone(), of("0000000000000011", "192.168.1.20:5540")];
        let and_before = |mut there: Vec<_>, state: &_| {
            add_still_there(&mut there, &before, state);
            there
        };
        let there = registered(&state, &mut BTreeMap::new());
        assert_eq!(and_before(there.clone(), &state), there, "it has registered");
        state.hosts.clear();
        assert_eq!(and_before(vec![], &state), [lamp], "the other one isn't in this network");
        state.addresses.clear();
        assert_eq!(and_before(vec![], &state), [], "this node isn't in it itself");
    }

    #[test]
    fn a_device_is_where_it_was_when_it_cannot_register_any_more() {
        let (mut state, mut times, mut before) = (thread(7000), BTreeMap::new(), Vec::new());
        let mut there = |state: &ThreadState| {
            let mut there = registered(state, &mut times);
            remember(&mut before, &there);
            add_still_there(&mut there, &before, state);
            there
        };
        let first = there(&state);
        for host in &mut state.hosts {
            (host.is_gone, host.expires_in) = (true, 0);
            host.addresses.clear();
        }
        let later = there(&state);
        let both = [&first, &later].map(|list| places([list, &[]], HOME));
        assert_eq!(news(&both[0], &both[1]), [], "the lamp is still there");
        assert_eq!(waiting([&later, &[]]), [], "a new device that is gone isn't");
    }
}
