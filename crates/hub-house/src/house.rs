//! The networks in which the devices are: the one of the home, and a Thread network if there is an antenna.
//!
//! A device can say in both that it is there, such as one with Thread when a speaker in the home is a border router. Then
//! the shorter way counts, and the other one is there for when the antenna is gone.

use std::{
    collections::{BTreeMap, BTreeSet},
    future::pending,
    net::{Ipv6Addr, SocketAddr, SocketAddrV6},
};

use hub_matter::{Controller, Datagram, Heard, Keys, KeysError, Place, Wire};
use hub_thread::{Host, Join, Network, Port, Socket, State as ThreadState, ThreadError};
use tokio::sync::{mpsc, watch};

use crate::lan::{Lan, look_around, place_of};

/// What devices register as that belong to a home, and those that wait to be added to one.
pub(crate) const MATTER: &str = "_matter._tcp";
pub(crate) const WAITS: &str = "_matterc._udp";

/// Numbers of devices from here on are given by the hub, which knows its own devices. Home Assistant counts from 1 in the
/// same home, and whatever it adds later belongs here as well.
pub(crate) const OWN_NUMBERS: u64 = 1 << 32;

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

/// All devices of the home that can be reached.
pub struct House {
    pub devices: Controller,
    pub around: watch::Receiver<Around>,
    says_around: watch::Sender<Around>,
    threads: mpsc::UnboundedSender<Thread>,
    in_thread: watch::Sender<Vec<Registered>>,
}

impl House {
    /// Keeps in touch with every device in the network at home that belongs to this home. What the devices say goes to
    /// `heard`. Of those that are `known`, it comes with the number of the last thing that happened there. Those that are
    /// `gone` were removed, even if they don't know it.
    pub async fn open(
        keys: &Keys,
        known: &[(u64, Option<u64>)],
        gone: BTreeSet<u64>,
        heard: mpsc::UnboundedSender<Heard>,
    ) -> Result<Self, HouseError> {
        let (to_devices, goes) = mpsc::unbounded_channel();
        let (came, from_devices) = mpsc::unbounded_channel();
        let devices = Controller::start(keys, Wire { to_devices, from_devices }, heard)?;
        for (node, last) in known {
            devices.follow(*node, *last);
        }
        let lan =
            Lan::open().await.inspect_err(|error| tracing::warn!(%error, "Only devices with Thread can be reached"));
        let at_home =
            look_around().inspect_err(|error| tracing::warn!(%error, "No device is found in the network at home"));
        let (threads, joins) = mpsc::unbounded_channel();
        tokio::spawn(carry(goes, came, lan.ok(), joins));
        let ((in_thread, threads_say), (says_around, around)) =
            (watch::channel(vec![]), watch::channel(Around::default()));
        let at_home = at_home.unwrap_or_else(|_| watch::channel(vec![]).1);
        tokio::spawn(find([threads_say, at_home], devices.clone(), keys.home()?, gone, says_around.clone()));
        Ok(Self { devices, around, says_around, threads, in_thread })
    }

    /// Joins the Thread network as well. The devices in there are found until it ends.
    pub async fn join(&self, antenna: Port, join: Join) -> Result<Network, HouseError> {
        let network = Network::join(antenna, join).await?;
        let _ = self.threads.send(Thread { socket: network.open(0).await?, state: network.state() });
        let (mut state, found, around) = (network.state(), self.in_thread.clone(), self.says_around.clone());
        let is_in = move |is_in: bool| {
            around.send_if_modified(|around| std::mem::replace(&mut around.has_thread, is_in) != is_in);
        };
        tokio::spawn(async move {
            let mut times = BTreeMap::new();
            while state.changed().await.is_ok() {
                let state = state.borrow_and_update();
                found.send_replace(registered(&state, &mut times));
                is_in(!matches!(state.role, hub_thread::Role::Off | hub_thread::Role::Searching));
            }
            found.send_replace(Vec::new());
            is_in(false);
        });
        Ok(network)
    }
}

/// A Thread network with a port in it.
struct Thread {
    socket: Socket,
    state: watch::Receiver<ThreadState>,
}

impl Thread {
    /// Whether an address is in the network. All others are somewhere at home.
    fn has(&self, ip: Ipv6Addr) -> bool {
        self.state.borrow().addresses.iter().any(|own| network_of(own.ip) == network_of(ip))
    }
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
                    let _ = came.send(Datagram { address: datagram.address.into(), bytes: datagram.bytes });
                }
                None => thread = None,
            },
            datagram = from_home => drop(came.send(datagram)),
        }
    }
}

/// Where the devices of this home are, by what they say in both networks. Thread comes first, because there the hub talks
/// with them itself.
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
                devices.follow(node, None);
            }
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
fn news(before: &Places, now: &Places) -> Vec<(u64, Option<Place>)> {
    let best = |places: &Places, node: &u64| places.get(node).and_then(|ways| ways[0].or(ways[1]));
    let nodes: BTreeSet<_> = before.keys().chain(now.keys()).collect();
    let changed = nodes.into_iter().filter_map(|node| {
        let (was, is) = (best(before, node), best(now, node));
        let is_new = is.is_some_and(|(_, fresh)| was.is_none_or(|(_, before)| fresh > before));
        let has_moved = was.map(|(place, _)| place) != is.map(|(place, _)| place);
        (is_new || has_moved || !before.contains_key(node)).then(|| (*node, is.map(|(place, _)| place)))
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
    let is_near = |address: &&Ipv6Addr| state.addresses.iter().any(|own| network_of(own.ip) == network_of(**address));
    host.addresses.iter().find(is_near).or(host.addresses.first()).copied()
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
        assert_eq!(news(&Places::new(), &places), [(15, Some(at("[fd00:1::7]:5540"))), (16, None)]);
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
        assert_eq!(news(&Places::new(), &first), [(15, Some(at(far)))]);
        let both = places([&in_thread(7000), &at_home], HOME);
        assert_eq!(news(&first, &both), [(15, Some(at(near))), (16, None)]);
        let later = places([&in_thread(6990), &at_home], HOME);
        assert_eq!(news(&both, &later), [], "nothing is new");
        let again = places([&in_thread(7200), &at_home], HOME);
        assert_eq!(news(&later, &again), [(15, Some(at(near)))], "it has registered again, so it is there");
        assert_eq!(news(&again, &first), [(15, Some(at(far)))], "the antenna is gone");
        assert_eq!(news(&first, &Places::new()), [(15, None)]);
    }
}
