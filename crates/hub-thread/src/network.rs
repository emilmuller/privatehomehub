use std::{convert::Infallible, net::SocketAddrV6, pin::pin, thread, time::Duration};

use openthread::{
    DeviceRole, OpenThread, OtResources, Radio,
    spinel::{SpinelRadio, SpinelRadioResources, UartSpinelTransport, UartTransportResources},
};
use rand_core::{TryCryptoRng, TryRng};
use tokio::{
    runtime,
    sync::{
        mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel},
        oneshot, watch,
    },
    time::timeout,
};

use crate::{
    Datagram, Neighbor, Port, Role, Router, SPEED, State, ThreadError, Traffic,
    raw::{self, Socket as Raw},
    saved::{Keep, Memory, Saved},
};

/// How long the antenna may take to say what it is.
const ANSWER: Duration = Duration::from_secs(10);
/// How often the state is read again when nothing important has changed.
const LOOK: Duration = Duration::from_secs(2);
/// How long the goodbye to the others may take.
const GOODBYE: Duration = Duration::from_secs(3);

/// The network to join, and what this node remembers of it.
pub struct Join {
    /// The active operational dataset, as other programs export it. It counts only until something is remembered,
    /// because the network can change it.
    pub dataset: Vec<u8>,
    pub saved: Saved,
    pub keep: Keep,
}

/// A running node. It leaves the network when this is gone.
pub struct Network {
    asks: UnboundedSender<Ask>,
    state: watch::Receiver<State>,
}

enum Ask {
    Open { port: u16, hears: UnboundedSender<Datagram>, answer: oneshot::Sender<Result<u16, ThreadError>> },
    Send { port: u16, datagram: Datagram },
    Close { port: u16 },
    Leave { done: oneshot::Sender<()> },
}

impl Network {
    /// Joins the network. This returns as soon as the antenna answers. When the node is in the network, `state` says so.
    pub async fn join(port: Port, join: Join) -> Result<Self, ThreadError> {
        let (asks, asked) = unbounded_channel();
        let (says, state) = watch::channel(State::default());
        let (starts, started) = oneshot::channel();
        // OpenThread is a single one for the whole process and stays on the thread that began it.
        thread::Builder::new().name("thread network".into()).stack_size(4 * 1024 * 1024).spawn(move || {
            let run = async {
                if let Err(error) = run(port, join, asked, &says, starts).await {
                    tracing::warn!("The Thread network has ended: {error}");
                }
                says.send_replace(State::default());
            };
            match runtime::Builder::new_current_thread().enable_time().build() {
                Ok(runtime) => runtime.block_on(run),
                Err(error) => tracing::error!("There is no runtime for the Thread network: {error}"),
            }
        })?;
        started.await.map_err(|_| ThreadError::Closed)??;
        Ok(Self { asks, state })
    }

    /// What this node knows of the network. It closes when the antenna is gone.
    pub fn state(&self) -> watch::Receiver<State> {
        self.state.clone()
    }

    /// Opens a UDP port in the network. With 0, any free one.
    pub async fn open(&self, port: u16) -> Result<Socket, ThreadError> {
        let (hears, heard) = unbounded_channel();
        let (answer, answered) = oneshot::channel();
        self.asks.send(Ask::Open { port, hears, answer }).map_err(|_| ThreadError::Closed)?;
        let port = answered.await.map_err(|_| ThreadError::Closed)??;
        Ok(Socket { port, heard, asks: self.asks.clone() })
    }

    /// Says goodbye, so that the others don't look for this node for minutes.
    pub async fn leave(self) {
        let (done, is_done) = oneshot::channel();
        if self.asks.send(Ask::Leave { done }).is_ok() {
            let _ = is_done.await;
        }
    }
}

/// A UDP port in the Thread network.
pub struct Socket {
    port: u16,
    heard: UnboundedReceiver<Datagram>,
    asks: UnboundedSender<Ask>,
}

impl Socket {
    pub fn port(&self) -> u16 {
        self.port
    }

    /// The next message. None when the network has ended.
    pub async fn receive(&mut self) -> Option<Datagram> {
        self.heard.recv().await
    }

    pub fn send(&self, address: SocketAddrV6, bytes: Vec<u8>) -> Result<(), ThreadError> {
        let ask = Ask::Send { port: self.port, datagram: Datagram { address, bytes } };
        self.asks.send(ask).map_err(|_| ThreadError::Closed)
    }
}

impl Drop for Socket {
    fn drop(&mut self) {
        let _ = self.asks.send(Ask::Close { port: self.port });
    }
}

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

async fn run(
    port: Port,
    join: Join,
    mut asked: UnboundedReceiver<Ask>,
    says: &watch::Sender<State>,
    starts: oneshot::Sender<Result<(), ThreadError>>,
) -> Result<(), ThreadError> {
    let mut is_over = port.is_over();
    let mut line = Box::new(UartTransportResources::new());
    let mut frames = Box::new(SpinelRadioResources::<32>::new());
    let transport = UartSpinelTransport::new(port, &mut line);
    // USB asks the antenna for news every millisecond. Eight of ten bits on the line are content.
    let mut radio = SpinelRadio::new(transport, &mut frames).with_bus_speed(SPEED / 10 * 8).with_bus_latency(1000);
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
    loop {
        tokio::select! {
            never = &mut runs => never,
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
                Some(Ask::Leave { done }) => {
                    tokio::select! {
                        never = &mut runs => never,
                        _ = timeout(GOODBYE, ot.detach_gracefully()) => {}
                    }
                    drop(sockets);
                    let _ = done.send(());
                    return Ok(());
                }
            },
            () = ot.wait_changed() => { says.send_replace(look(&ot)); }
            () = tokio::time::sleep(LOOK) => { says.send_replace(look(&ot)); }
        }
    }
}

fn look(ot: &OpenThread) -> State {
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
