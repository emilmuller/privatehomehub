use std::{net::SocketAddrV6, thread};

use tokio::{
    runtime,
    sync::{
        mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel},
        oneshot, watch,
    },
};

use crate::{
    Datagram, Port, State, ThreadError,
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

/// A running node. It leaves the network when this is gone.
pub struct Network {
    asks: UnboundedSender<Ask>,
    state: watch::Receiver<State>,
}

pub(crate) enum Ask {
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
