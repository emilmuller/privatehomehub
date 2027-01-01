use std::{
    net::{Ipv6Addr, SocketAddrV6},
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use tokio::{
    runtime,
    sync::{
        mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel},
        oneshot, watch,
    },
};

use crate::{
    Datagram, Mesh, Port, State, ThreadError,
    node::run,
    saved::{Keep, Saved},
};

/// The network to join, and what this node remembers of it.
pub struct Join {
    /// The active operational dataset, as other programs export it. It counts only until something is remembered,
    /// because the network can change it.
    pub dataset: Vec<u8>,
    pub saved: Saved,
    pub keep: Keep,
}

/// A running node. It is no longer in the network when this is gone.
pub struct Network {
    asks: UnboundedSender<Ask>,
    state: watch::Receiver<State>,
    mesh: watch::Receiver<Mesh>,
    wanted: Arc<watch::Sender<Option<Instant>>>,
}

/// Looks at the whole network for somebody. Each question goes through the same air as what people want from their lamps,
/// so nobody is asked anything unless somebody wants to know it right now.
#[derive(Clone)]
pub struct Lookout {
    mesh: watch::Receiver<Mesh>,
    wanted: Arc<watch::Sender<Option<Instant>>>,
}

impl Lookout {
    /// Asks the members one after the other, again and again for this long from now.
    pub fn look(&self, time: Duration) {
        let _ = self.wanted.send(Instant::now().checked_add(time));
    }

    /// What they have said so far.
    pub fn mesh(&self) -> watch::Receiver<Mesh> {
        self.mesh.clone()
    }
}

/// Where the node says what it knows, and hears until when somebody wants to know more.
pub(crate) struct Says {
    pub state: watch::Sender<State>,
    pub mesh: watch::Sender<Mesh>,
    pub wanted: watch::Receiver<Option<Instant>>,
}

pub(crate) enum Ask {
    Open { port: u16, hears: UnboundedSender<Datagram>, answer: oneshot::Sender<Result<u16, ThreadError>> },
    Send { port: u16, datagram: Datagram },
    Close { port: u16 },
    Ping(Ping),
    Stop { done: oneshot::Sender<()> },
}

pub(crate) struct Ping {
    pub to: Ipv6Addr,
    /// How long an answer may take.
    pub wait: Duration,
    pub answer: oneshot::Sender<Option<bool>>,
}

/// Asks whether somebody is there at all.
#[derive(Clone)]
pub struct Pinger {
    asks: UnboundedSender<Ask>,
}

impl Pinger {
    /// Whether one of a few pings is answered in this time. `None` if none can be sent.
    pub async fn ping(&self, to: Ipv6Addr, wait: Duration) -> Option<bool> {
        let (answer, answered) = oneshot::channel();
        self.asks.send(Ask::Ping(Ping { to, wait, answer })).ok()?;
        answered.await.ok()?
    }
}

impl Network {
    /// Joins the network. This returns as soon as the antenna answers. When the node is in the network, `state` says so.
    pub async fn join(port: Port, join: Join) -> Result<Self, ThreadError> {
        let (asks, asked) = unbounded_channel();
        let ((says, state), (says_mesh, mesh)) = (watch::channel(State::default()), watch::channel(Mesh::default()));
        let (wanted, is_wanted) = watch::channel(None);
        let says = Says { state: says, mesh: says_mesh, wanted: is_wanted };
        let (starts, started) = oneshot::channel();
        // OpenThread is a single one for the whole process and stays on the thread that began it.
        thread::Builder::new().name("thread network".into()).stack_size(4 * 1024 * 1024).spawn(move || {
            let run = async {
                if let Err(error) = run(port, join, asked, &says, starts).await {
                    tracing::warn!("The Thread network has ended: {error}");
                }
                says.state.send_replace(State::default());
                says.mesh.send_replace(Mesh::default());
            };
            match runtime::Builder::new_current_thread().enable_time().build() {
                Ok(runtime) => runtime.block_on(run),
                Err(error) => tracing::error!("There is no runtime for the Thread network: {error}"),
            }
        })?;
        started.await.map_err(|_| ThreadError::Closed)??;
        Ok(Self { asks, state, mesh, wanted: wanted.into() })
    }

    /// What this node knows of the network. It closes when the antenna is gone.
    pub fn state(&self) -> watch::Receiver<State> {
        self.state.clone()
    }

    /// For whoever wants to see the whole network.
    pub fn lookout(&self) -> Lookout {
        Lookout { mesh: self.mesh.clone(), wanted: self.wanted.clone() }
    }

    /// Asks others in the network whether they are there.
    pub fn pinger(&self) -> Pinger {
        Pinger { asks: self.asks.clone() }
    }

    /// Opens a UDP port in the network. With 0, any free one.
    pub async fn open(&self, port: u16) -> Result<Socket, ThreadError> {
        let (hears, heard) = unbounded_channel();
        let (answer, answered) = oneshot::channel();
        self.asks.send(Ask::Open { port, hears, answer }).map_err(|_| ThreadError::Closed)?;
        let port = answered.await.map_err(|_| ThreadError::Closed)??;
        Ok(Socket { port, heard, asks: self.asks.clone() })
    }

    /// Turns the radio off. The antenna would otherwise go on answering for a node that isn't there, and the devices that
    /// reach the network through it would notice nothing.
    ///
    /// It doesn't sign off. The others keep its place for about a minute and a half, so it has it back at once when it
    /// starts again in this time. As a new member it would need a quarter of a minute, and the devices would have to look
    /// for it.
    pub async fn stop(self) {
        let (done, is_done) = oneshot::channel();
        if self.asks.send(Ask::Stop { done }).is_ok() {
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
