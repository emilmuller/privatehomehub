//! A made-up Thread network for the devices, with a speaker of somebody else in it. What the hub does with it is real.

use std::{
    net::Ipv6Addr,
    sync::Arc,
    time::{Duration, Instant},
};

use hub_house::{InThread, Messages};
use hub_thread::{Host, Link, Member, MemberKind, Mesh, Role, Service, State, Traffic};
use tokio::{sync::watch, time::sleep};

const HUB: u16 = 0x5400;
const HEATER: u16 = 0x1000;
const LAMP: u16 = 0x8800;
const BATHROOM: u16 = 0xB400;
const SPEAKER: u16 = 0xE000;
/// Until the next router has answered.
const ANSWERS: Duration = Duration::from_millis(600);
const ROUND: Duration = Duration::from_secs(6);

/// Where each device is, by its number.
const DEVICES: [(u64, u16); 8] = [
    (1, HEATER),
    (2, LAMP),
    (3, LAMP | 1),
    (4, HEATER | 1),
    (5, HEATER | 2),
    (6, LAMP | 2),
    (7, BATHROOM),
    (8, BATHROOM | 1),
];
/// This one is offline.
const GONE: u64 = 9;

/// Whom each router hears, with how well and how strong, and how much gets lost.
const ROUTERS: [(u16, u16, u8, i8, u8); 6] = [
    (HUB, HEATER, 3, -48, 0),
    (HUB, LAMP, 3, -57, 0),
    (HUB, SPEAKER, 2, -74, 1),
    (HEATER, LAMP, 2, -76, 2),
    (LAMP, BATHROOM, 2, -79, 1),
    (HEATER, SPEAKER, 3, -61, 0),
];
/// The same for everyone else and their router.
const CHILDREN: [(u16, u16, u8, i8, u8); 5] = [
    (LAMP | 1, LAMP, 2, -73, 0),
    (HEATER | 1, HEATER, 1, -92, 14),
    (HEATER | 2, HEATER, 3, -55, 0),
    (LAMP | 2, LAMP, 3, -60, 0),
    (BATHROOM | 1, BATHROOM, 3, -52, 0),
];

fn radio(address: u16) -> u64 {
    0x02BC_FEED_0000_0000 | u64::from(address) << 8 | 0x35
}

/// The address of a device in the network, which only counts messages.
pub(crate) fn address(number: u64) -> Ipv6Addr {
    Ipv6Addr::from(0xFD00 << 112 | u128::from(number))
}

fn host(home: u64, number: u64, radio: u64) -> Host {
    let service = Service {
        name: hub_matter::name_of(number, home),
        kind: "_matter._tcp.default.service.arpa.".into(),
        port: 5540,
        details: Vec::new(),
    };
    Host {
        name: format!("{radio:016X}"),
        addresses: vec![address(number)],
        services: vec![service],
        is_gone: number == GONE,
        expires_in: 7000,
    }
}

/// What is known of the network after so many routers have answered. `step` lets the signals go up and down a little.
fn mesh(answered: usize, rounds: u32, step: i8) -> Mesh {
    let link = |to, quality, signal: i8, lost| Link {
        to,
        quality: Some(quality),
        signal: Some(signal + step),
        lost_frames: Some(lost),
        lost_messages: Some(lost),
    };
    let routers = [HUB, HEATER, LAMP, SPEAKER, BATHROOM];
    let mut members = Vec::new();
    for (index, router) in routers.into_iter().enumerate() {
        let hears = ROUTERS.iter().filter_map(|(one, other, quality, signal, lost)| match (*one, *other) {
            (one, other) if one == router => Some(link(other, *quality, *signal, *lost)),
            (one, other) if other == router => Some(link(one, *quality, *signal, *lost)),
            _ => None,
        });
        let has_answered = index <= answered;
        members.push(Member {
            short_address: router,
            radio_address: Some(radio(router)),
            kind: MemberKind::Router,
            leads_out: router == SPEAKER,
            maker: (router == SPEAKER && has_answered).then(|| "Apple".into()),
            product: (router == SPEAKER && has_answered).then(|| "HomePod mini".into()),
            links: if has_answered { hears.collect() } else { Vec::new() },
        });
        let children = CHILDREN.iter().filter(|(_, parent, ..)| *parent == router && has_answered);
        members.extend(children.map(|(child, parent, quality, signal, lost)| Member {
            short_address: *child,
            radio_address: Some(radio(*child)),
            kind: MemberKind::Sleeping,
            leads_out: false,
            maker: None,
            product: None,
            links: vec![link(*parent, *quality, *signal, *lost)],
        }));
    }
    Mesh { members, rounds }
}

/// The network for a home with this number. It answers like a real one for as long as the smart home is there.
pub(crate) fn begin(home: u64, messages: Arc<Messages>) -> watch::Receiver<Option<InThread>> {
    let hosts = DEVICES.iter().map(|(number, at)| host(home, *number, radio(*at)));
    let state = State {
        role: Role::Router,
        name: "PretendHome".into(),
        channel: 15,
        short_address: HUB,
        radio_address: radio(HUB),
        hosts: hosts.chain([host(home, GONE, 0x02BC_FEED_0000_FF35)]).collect(),
        traffic: Traffic { sent: 12_000, heard: 31_000, retries: 800, busy: 210, damaged: 12 },
        ..State::default()
    };
    let (says_state, state) = watch::channel(state);
    let (says_mesh, mesh_now) = watch::channel(Mesh::default());
    let (wants, mut wanted) = watch::channel(Instant::now());
    let look = move |time: Duration| {
        wants.send_replace(Instant::now() + time);
    };
    let network = InThread { home, state, mesh: mesh_now, look: Arc::new(look), messages };
    tokio::spawn(async move {
        let mut rounds = 0;
        loop {
            let until = *wanted.borrow_and_update();
            if until <= Instant::now() {
                if wanted.changed().await.is_err() {
                    return;
                }
                continue;
            }
            if rounds == 0 {
                for answered in 0..5 {
                    says_mesh.send_replace(mesh(answered, 0, 0));
                    sleep(ANSWERS).await;
                }
            }
            rounds += 1;
            says_mesh.send_replace(mesh(5, rounds, (rounds % 3) as i8));
            says_state.send_modify(|state| state.traffic.sent += 40);
            sleep(ROUND).await;
        }
    });
    watch::channel(Some(network)).1
}
