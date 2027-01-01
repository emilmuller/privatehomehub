//! The Thread network for people: everyone in it, which of them are devices of this home, and how well they hear each
//! other. What its members say comes from `hub-thread`. Here is what connects that with the devices.

use std::{
    collections::{BTreeMap, VecDeque},
    fmt,
    net::{IpAddr, Ipv6Addr},
    sync::Arc,
    time::{Duration, Instant},
};

use hub_house_line::News;
use hub_matter::{State as Reached, Value};
use hub_protocol::house::{
    ThreadAir, ThreadDevice, ThreadKind, ThreadLink, ThreadMember, ThreadNetwork, ThreadState as Joined,
};
use hub_thread::{MemberKind, Mesh, Role, State, Traffic};
use jiff::{SignedDuration, Timestamp};
use parking_lot::Mutex;
use tokio::sync::watch;

use crate::{
    home::{Device, SmartHome},
    house::{MATTER, is_inside},
    matter::{
        Values,
        cluster::{DIAGNOSTICS, THREAD},
    },
};

/// Whoever looks is told at the latest after that, and asks again. So the members are asked for as long as somebody looks.
const TELL_AFTER: Duration = Duration::from_secs(30);
const LOOKS_FOR: Duration = Duration::from_secs(75);
/// What the antenna does is written down every minute, and counts for so many of them.
const AIR_FOR: usize = 60;
/// Out of fewer transmissions, nobody can say how busy the channel is.
const ENOUGH: u32 = 200;
/// A device that the hub has lost longer ago is fine again.
const LOST_FOR: SignedDuration = SignedDuration::from_hours(24);

/// What there is to know about the Thread network, for as long as the hub is in it.
#[derive(Clone)]
pub struct InThread {
    /// The number of the home in the Matter network, which is in the names that its devices register with.
    pub home: u64,
    pub state: watch::Receiver<State>,
    pub mesh: watch::Receiver<Mesh>,
    /// Has the members asked for so long.
    pub look: Arc<dyn Fn(Duration) + Send + Sync>,
    pub messages: Arc<Messages>,
}

impl fmt::Debug for InThread {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("InThread").finish_non_exhaustive()
    }
}

/// How many messages went to each address in the network, and came from there.
#[derive(Debug, Default)]
pub struct Messages(Mutex<BTreeMap<Ipv6Addr, [u64; 2]>>);

impl Messages {
    pub fn sent(&self, to: Ipv6Addr) {
        self.0.lock().entry(to).or_default()[0] += 1;
    }

    pub fn heard(&self, from: Ipv6Addr) {
        self.0.lock().entry(from).or_default()[1] += 1;
    }

    fn with(&self, addresses: impl Iterator<Item = Ipv6Addr>) -> [u64; 2] {
        let all = self.0.lock();
        addresses.filter_map(|address| all.get(&address)).fold([0; 2], |sum, one| [sum[0] + one[0], sum[1] + one[1]])
    }
}

/// Who looks at the network, and what the antenna has had to do.
#[derive(Debug, Default)]
pub(crate) struct Looks {
    /// What they saw last, and when.
    seen: Option<(ThreadNetwork, Instant)>,
    air: VecDeque<Traffic>,
}

impl Looks {
    fn minute(&mut self, traffic: Traffic) {
        // Otherwise it has started again.
        self.air.retain(|before| before.sent <= traffic.sent);
        self.air.push_back(traffic);
        if self.air.len() > AIR_FOR {
            self.air.pop_front();
        }
    }

    fn air(&self, traffic: Traffic) -> Option<ThreadAir> {
        let first = self.air.front().filter(|first| first.sent <= traffic.sent)?;
        let sent = traffic.sent - first.sent;
        let share = |part: u32, before: u32| {
            let share = u64::from(part.saturating_sub(before)) * 100 / u64::from(sent.max(1));
            share.min(100) as u8
        };
        (sent >= ENOUGH)
            .then(|| ThreadAir { busy: share(traffic.busy, first.busy), again: share(traffic.retries, first.retries) })
    }
}

/// When the hub has lost a device, as far as it counts.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Drops(pub VecDeque<Timestamp>);

impl Drops {
    pub fn lost(&mut self, at: Timestamp) {
        self.0.retain(|before| at.duration_since(*before) < LOST_FOR);
        self.0.push_back(at);
    }

    fn count(&self, now: Timestamp) -> u32 {
        self.0.iter().filter(|at| now.duration_since(**at) < LOST_FOR).count() as u32
    }
}

impl SmartHome {
    fn in_thread(&self) -> Option<InThread> {
        self.0.matter.read().as_ref().and_then(|matter| matter.thread.borrow().clone())
    }

    /// Whether the hub is in the network. Otherwise nobody can say anything about the connection of a device there.
    pub(crate) fn is_in_thread(&self) -> bool {
        self.in_thread().is_some_and(|thread| is_joined(&thread.state.borrow()))
    }

    /// The network with everyone in it. Its members are asked for a while, unless somebody only wants to `peek`.
    pub fn network(&self, peek: bool) -> ThreadNetwork {
        let network = self.network_now();
        if !peek {
            if let Some(thread) = self.in_thread() {
                (thread.look)(LOOKS_FOR);
            }
            self.0.network.lock().seen = Some((network.clone(), Instant::now()));
        }
        network
    }

    /// Tells whoever has looked at the network when it is different, and writes down what there is to remember.
    pub(crate) fn watch_network(&self) {
        let Some(seen) = self.0.network.lock().seen.clone() else { return };
        let (network, at) = seen;
        if at.elapsed() > TELL_AFTER || self.network_now() != network {
            self.0.network.lock().seen = None;
            self.tell(News::Network);
        }
    }

    /// For whoever looks later.
    pub(crate) fn remember_network(&self) {
        let Some(thread) = self.in_thread() else { return };
        let traffic = {
            let state = thread.state.borrow();
            self.learn_radios(&registered(&state, thread.home));
            state.traffic
        };
        self.0.network.lock().minute(traffic);
    }

    /// A device registers with the address of its radio. After a restart of the hub, that can take hours.
    fn learn_radios(&self, registered: &BTreeMap<u64, Registered>) {
        for device in self.0.devices.lock().values_mut() {
            let radio = registered.get(&device.known.node).and_then(|there| there.radio);
            if radio.is_some() && device.radio != radio {
                device.radio = radio;
                device.is_new = true;
            }
        }
    }

    fn network_now(&self) -> ThreadNetwork {
        let Some(thread) = self.in_thread() else {
            let has_network = self.secrets().thread().is_ok_and(|dataset| dataset.is_some());
            let state = if has_network { Joined::NoAntenna } else { Joined::None };
            // No device is in it as long as the hub isn't, as far as the hub knows.
            return ThreadNetwork { state, ..ThreadNetwork::default() };
        };
        let (state, mesh) = (thread.state.borrow().clone(), thread.mesh.borrow().clone());
        let registered = registered(&state, thread.home);
        self.learn_radios(&registered);
        let members = members(&mesh, state.radio_address);
        let now = Timestamp::now();
        let devices = self.0.devices.lock();
        let devices = devices.values().filter_map(|device| {
            let radio = device.radio.or_else(|| radio_of(&device.values));
            let member = mesh.members.iter().find(|one| radio.is_some() && one.radio_address == radio);
            let is_connected = device.contact.state == Reached::Connected;
            let place = device.contact.place.and_then(|place| match place.address.ip() {
                IpAddr::V6(ip) => Some(ip).filter(|ip| is_inside(*ip, &state)),
                IpAddr::V4(_) => None,
            });
            // One that has Wi-Fi as well and uses that isn't missing in this network.
            let belongs_here = place.is_some() || uses_thread(device) && (member.is_some() || !is_connected);
            if !belongs_here {
                return None;
            }
            let there = registered.get(&device.known.node).map(|there| there.addresses.as_slice()).unwrap_or_default();
            let others = place.filter(|ip| !there.contains(ip));
            let [sent, heard] = thread.messages.with(there.iter().copied().chain(others));
            Some(ThreadDevice {
                device: device.known.id,
                name: device.known.name.clone(),
                address: member.map(|one| one.short_address),
                is_connected,
                drops: device.lost.count(now),
                sent,
                heard,
            })
        });
        ThreadNetwork {
            state: if is_joined(&state) { Joined::Joined } else { Joined::Searching },
            name: state.name.clone(),
            channel: state.channel,
            is_complete: mesh.rounds > 0,
            members,
            devices: devices.collect(),
            air: self.0.network.lock().air(state.traffic),
        }
    }
}

fn is_joined(state: &State) -> bool {
    !matches!(state.role, Role::Off | Role::Searching)
}

fn members(mesh: &Mesh, own: u64) -> Vec<ThreadMember> {
    let members = mesh.members.iter().map(|one| ThreadMember {
        address: one.short_address,
        radio_address: one.radio_address.map(|address| format!("{address:016x}")),
        is_hub: one.radio_address == Some(own),
        kind: match one.kind {
            MemberKind::Router => ThreadKind::Router,
            MemberKind::Awake => ThreadKind::Awake,
            MemberKind::Sleeping => ThreadKind::Sleeping,
        },
        is_border_router: one.leads_out,
        maker: one.maker.clone(),
        product: one.product.clone(),
        links: one
            .links
            .iter()
            .map(|link| ThreadLink {
                to: link.to,
                quality: link.quality,
                signal: link.signal,
                lost: link.lost_messages,
            })
            .collect(),
    });
    members.collect()
}

/// Whoever has registered at the node of the hub.
#[derive(Default)]
struct Registered {
    radio: Option<u64>,
    addresses: Vec<Ipv6Addr>,
}

/// The devices of this home that have registered, by their numbers. The name of each host is the address of its radio, as
/// Matter wants it.
fn registered(state: &State, home: u64) -> BTreeMap<u64, Registered> {
    let mut all = BTreeMap::new();
    for host in &state.hosts {
        let radio = host.name.split('.').next().filter(|name| name.len() == 16);
        let radio = radio.and_then(|name| u64::from_str_radix(name, 16).ok());
        for service in host.services.iter().filter(|service| service.kind.starts_with(MATTER)) {
            let name = service.name.split('.').next().unwrap_or_default();
            if let Some(node) = hub_matter::node_of(name, home) {
                all.insert(node, Registered { radio, addresses: host.addresses.clone() });
            }
        }
    }
    all
}

/// Whether a device has said that it connects with Thread.
fn uses_thread(device: &Device) -> bool {
    device.radio.is_some() || device.values.has(0, THREAD)
}

/// The address of its radio as the device itself says it.
fn radio_of(values: &Values) -> Option<u64> {
    const OWN_ADDRESS: u32 = 0x3F;
    const INTERFACES: u32 = 0;
    const HARDWARE_ADDRESS: u8 = 4;
    const TYPE: u8 = 7;
    const IS_THREAD: i64 = 4;
    let number = |value: &Value| value.as_int().map(|number| number as u64).filter(|number| *number != 0);
    let own = values.get(0, THREAD, OWN_ADDRESS).and_then(number);
    own.or_else(|| {
        let mut interfaces = values.list(0, DIAGNOSTICS, INTERFACES).iter();
        interfaces.find_map(|one| {
            let is_thread = one.field(TYPE).and_then(Value::as_int) == Some(IS_THREAD);
            let Some(Value::Bytes(address)) = one.field(HARDWARE_ADDRESS).filter(|_| is_thread) else { return None };
            Some(u64::from_be_bytes(address.as_slice().try_into().ok()?))
        })
    })
}

#[cfg(test)]
mod tests {
    use hub_thread::{Host, Service};

    use super::*;

    #[test]
    fn a_device_is_known_by_how_it_registered() {
        let host = |name: &str, service: &str, kind: &str| Host {
            name: name.into(),
            addresses: vec!["fd00::1".parse().unwrap()],
            services: vec![Service { name: service.into(), kind: kind.into(), port: 5540, details: Vec::new() }],
            is_gone: false,
            expires_in: 100,
        };
        let (own, other) = (hub_matter::name_of(5, 77), hub_matter::name_of(6, 78));
        let state = State {
            hosts: vec![
                host("02BCFEED00100035.default.service.arpa.", &own, MATTER),
                host("02BCFEED00100036", &other, MATTER),
                host("02BCFEED00100037", &own, "_hap._udp"),
            ],
            ..State::default()
        };
        let all = registered(&state, 77);
        assert_eq!(all.keys().collect::<Vec<_>>(), [&5], "the other one belongs to another home");
        assert_eq!((all[&5].radio, all[&5].addresses.len()), (Some(0x02BC_FEED_0010_0035), 1));
    }

    #[test]
    fn says_how_busy_the_air_is() {
        let traffic = |sent, busy, retries| Traffic { sent, busy, retries, ..Traffic::default() };
        let mut looks = Looks::default();
        assert_eq!(looks.air(traffic(5000, 0, 0)), None);
        looks.minute(traffic(1000, 100, 50));
        assert_eq!(looks.air(traffic(1100, 200, 50)), None, "that is too little to say anything");
        assert_eq!(looks.air(traffic(1400, 180, 90)), Some(ThreadAir { busy: 20, again: 10 }));
        looks.minute(traffic(10, 0, 0));
        assert_eq!(looks.air(traffic(410, 4, 0)), Some(ThreadAir { busy: 1, again: 0 }), "it has started again");
    }

    #[test]
    fn a_lost_connection_counts_for_a_day() {
        let now: Timestamp = "2027-01-02T10:00:00Z".parse().unwrap();
        let mut drops = Drops::default();
        drops.lost(now - SignedDuration::from_hours(30));
        drops.lost(now - SignedDuration::from_hours(23));
        drops.lost(now);
        assert_eq!((drops.0.len(), drops.count(now)), (2, 2));
        assert_eq!(drops.count(now + SignedDuration::from_hours(2)), 1);
    }
}
