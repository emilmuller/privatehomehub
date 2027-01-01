//! The node itself: OpenThread, with the antenna as its radio.

use std::{convert::Infallible, future::pending, pin::pin, time::Duration};

use openthread::{
    DeviceRole, OpenThread, OtResources, PingConfig, Radio,
    spinel::{SpinelRadio, SpinelRadioResources, UartSpinelTransport, UartTransportResources},
};
use rand_core::{TryCryptoRng, TryRng};
use tokio::{
    sync::{
        mpsc::{UnboundedReceiver, unbounded_channel},
        oneshot,
    },
    time::timeout,
};

use crate::{
    Join, Neighbor, Port, Role, Router, SPEED, State, ThreadError, Traffic,
    network::{Ask, Ping, Says},
    raw::{self, Socket as Raw},
    saved::Memory,
    survey::survey,
};

/// How long the antenna may take to say what it is.
const ANSWER: Duration = Duration::from_secs(10);
/// How often the state is read again when nothing important has changed.
const LOOK: Duration = Duration::from_secs(2);
/// How long the antenna needs to finish what it is sending and to turn its radio off.
const QUIET: Duration = Duration::from_millis(300);

/// How many pings are sent, because a single one gets lost easily.
const PINGS: u16 = 3;

struct Random;

impl TryRng for Random {
    type Error = Infallible;

    fn try_next_u32(&mut self) -> Result<u32, Infallible> {
        let mut bytes = [0; 4];
        hub_primitives::random(&mut bytes);
        Ok(u32::from_le_bytes(bytes))
    }

    fn try_next_u64(&mut self) -> Result<u64, Infallible> {
        let mut bytes = [0; 8];
        hub_primitives::random(&mut bytes);
        Ok(u64::from_le_bytes(bytes))
    }

    fn try_fill_bytes(&mut self, bytes: &mut [u8]) -> Result<(), Infallible> {
        hub_primitives::random(bytes);
        Ok(())
    }
}

impl TryCryptoRng for Random {}

/// How strongly the antenna sends, in dBm. Otherwise it's whatever its firmware says: 5 for a ZBT-2, 0 for many others. Home
/// Assistant uses 6 as well.
const POWER: i8 = 6;

pub async fn run(
    port: Port,
    join: Join,
    mut asked: UnboundedReceiver<Ask>,
    says: &Says,
    starts: oneshot::Sender<Result<(), ThreadError>>,
) -> Result<(), ThreadError> {
    let mut is_over = port.is_over();
    let mut line = Box::new(UartTransportResources::new());
    let mut frames = Box::new(SpinelRadioResources::<32>::new());
    let transport = UartSpinelTransport::new(port, &mut line);
    // USB asks the antenna for news every millisecond. Eight of ten bits on the line are content.
    let mut radio = SpinelRadio::new(transport, &mut frames)
        .with_bus_speed(SPEED / 10 * 8)
        .with_bus_latency(1000)
        .with_tx_power(POWER);
    let Ok(Ok(can)) = timeout(ANSWER, radio.init()).await else {
        let _ = starts.send(Err(ThreadError::Silent));
        return Err(ThreadError::Silent);
    };

    let (mut random, mut memory) = (Random, Memory { saved: join.saved, keep: join.keep });
    let mut room = Box::new(OtResources::new());
    let mut factory = [0; 8];
    hub_primitives::random(&mut factory);
    let begin = |ot: OpenThread<'_>| -> Result<(), ThreadError> {
        if !ot.is_commissioned() {
            ot.set_active_dataset_tlv(&join.dataset).map_err(|_| ThreadError::Dataset)?;
        }
        ot.enable_ipv6(true)?;
        ot.enable_thread(true)?;
        raw::serve_names(&ot)?;
        Ok(())
    };
    let ot = match OpenThread::new(factory, &can, &mut random, &mut memory, &mut room) {
        Ok(ot) => ot,
        Err(error) => {
            let _ = starts.send(Err(error.into()));
            return Ok(());
        }
    };
    let begun = begin(ot.clone());
    let has_begun = begun.is_ok();
    let _ = starts.send(begun);
    if !has_begun {
        return Ok(());
    }

    let mut sockets: Vec<Raw> = Vec::new();
    let mut runs = pin!(ot.run(radio));
    let (pings, to_ping) = unbounded_channel();
    let mut pinging = pin!(ping(&ot, to_ping));
    let mut looking = pin!(survey(&ot, says));
    loop {
        tokio::select! {
            never = &mut runs => never,
            never = &mut pinging => never,
            never = &mut looking => never,
            _ = is_over.wait_for(|is_over| *is_over) => return Err(ThreadError::Closed),
            ask = asked.recv() => match ask {
                None => return Ok(()),
                Some(Ask::Open { port, hears, answer }) => {
                    let opened = Raw::open(&ot, port, hears).map(|socket| {
                        let port = socket.port();
                        sockets.push(socket);
                        port
                    });
                    let _ = answer.send(opened.map_err(ThreadError::from));
                }
                Some(Ask::Send { port, datagram }) => {
                    let Some(socket) = sockets.iter_mut().find(|socket| socket.port() == port) else { continue };
                    if let Err(error) = socket.send(datagram.address, &datagram.bytes) {
                        tracing::debug!("A message to {} was not sent: {error}", datagram.address.ip());
                    }
                }
                Some(Ask::Close { port }) => sockets.retain(|socket| socket.port() != port),
                Some(Ask::Ping(ping)) => drop(pings.send(ping)),
                Some(Ask::Stop { done }) => {
                    let _ = ot.enable_thread(false).and_then(|()| ot.enable_ipv6(false));
                    tokio::select! {
                        never = &mut runs => never,
                        () = tokio::time::sleep(QUIET) => {}
                    }
                    drop(sockets);
                    let _ = done.send(());
                    return Ok(());
                }
            },
            () = ot.wait_changed() => { says.state.send_replace(look(&ot)); }
            () = tokio::time::sleep(LOOK) => { says.state.send_replace(look(&ot)); }
        }
    }
}

/// Answers one after the other, because OpenThread has only one that pings.
async fn ping(ot: &OpenThread<'_>, mut pings: UnboundedReceiver<Ping>) -> Infallible {
    while let Some(Ping { to, wait, answer }) = pings.recv().await {
        let timeout_millis = u16::try_from(wait.as_millis()).unwrap_or(u16::MAX);
        let config = PingConfig { count: PINGS, interval_millis: 1000, timeout_millis, ..PingConfig::new(to) };
        let done = ot.ping(&config, |_| {}).await;
        if let Err(error) = &done {
            tracing::debug!("No ping was sent: {error}");
        }
        let _ = answer.send(done.ok().map(|counted| counted.received_count > 0));
    }
    pending().await
}

pub fn look(ot: &OpenThread) -> State {
    let mut neighbors = Vec::new();
    ot.neighbor_table(|one| {
        neighbors.push(Neighbor {
            radio_address: one.ext_address,
            short_address: one.rloc16,
            age: one.age,
            signal: one.average_rssi,
            last_signal: one.last_rssi,
            quality: one.link_quality_in,
            lost_frames: one.frame_error_rate,
            lost_messages: one.message_error_rate,
            is_awake: one.rx_on_when_idle,
            is_child: one.is_child,
        });
    });
    let mut routers = Vec::new();
    ot.route_table(|one| {
        if one.allocated {
            routers.push(Router {
                radio_address: one.ext_address,
                short_address: one.rloc16,
                number: one.router_id,
                through: one.next_hop,
                cost: one.path_cost,
                quality_in: one.lqi_in,
                quality_out: one.lqi_out,
                is_direct: one.link_established,
            });
        }
    });
    let counted = ot.mac_counters();
    State {
        role: match ot.device_role() {
            DeviceRole::Disabled => Role::Off,
            DeviceRole::Detached => Role::Searching,
            DeviceRole::Child => Role::Child,
            DeviceRole::Router => Role::Router,
            DeviceRole::Leader => Role::Leader,
            _ => Role::Off,
        },
        name: ot.network_name(str::to_owned),
        channel: ot.channel(),
        partition: ot.partition_id(),
        short_address: ot.rloc16(),
        radio_address: ot.ext_address(),
        addresses: raw::addresses(ot),
        neighbors,
        routers,
        hosts: raw::hosts(ot),
        traffic: Traffic {
            sent: counted.tx_total,
            heard: counted.rx_total,
            retries: counted.tx_retry,
            busy: counted.tx_err_busy_channel + counted.tx_err_cca,
            damaged: counted.rx_err_fcs + counted.rx_err_sec,
        },
    }
}
