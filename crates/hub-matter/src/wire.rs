//! How messages get to devices and back.

use std::net::SocketAddr;

use rs_matter::{
    error::{Error, ErrorCode},
    transport::{
        network::{Address, NetworkReceive, NetworkSend},
        session::PeerMrpParams,
    },
};
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};

/// A message with whom it is for, or whom it is from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Datagram {
    pub address: SocketAddr,
    pub bytes: Vec<u8>,
}

/// What carries messages. Losing some is no problem, because Matter sends them again.
#[derive(Debug)]
pub struct Wire {
    pub to_devices: UnboundedSender<Datagram>,
    pub from_devices: UnboundedReceiver<Datagram>,
}

/// Where a device is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Place {
    pub address: SocketAddr,
    pub pace: Pace,
}

/// How fast a device answers, as it says itself where it registers. One with a battery sleeps in between.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pace {
    /// How often it listens while nothing is going on, in milliseconds (`SII`).
    pub idle: Option<u32>,
    /// How often it listens while somebody talks with it, in milliseconds (`SAI`).
    pub active: Option<u32>,
    /// How long it stays awake after the last message, in milliseconds (`SAT`).
    pub awake: Option<u16>,
}

impl Pace {
    /// Reads it from what a device registers under its name, such as `SII=5000`.
    pub fn read<'a>(entries: impl IntoIterator<Item = &'a str>) -> Self {
        let mut pace = Self::default();
        for (name, value) in entries.into_iter().filter_map(|entry| entry.split_once('=')) {
            match name.to_ascii_uppercase().as_str() {
                "SII" => pace.idle = value.parse().ok(),
                "SAI" => pace.active = value.parse().ok(),
                "SAT" => pace.awake = value.parse().ok(),
                _ => {}
            }
        }
        pace
    }

    /// It has a battery, or saves power for another reason.
    pub fn sleeps(&self) -> bool {
        self.idle.is_some_and(|idle| idle > 1500)
    }
}

impl From<Pace> for PeerMrpParams {
    fn from(pace: Pace) -> Self {
        Self { sii: pace.idle, sai: pace.active, sat: pace.awake }
    }
}

pub(crate) struct Out(pub UnboundedSender<Datagram>);

impl NetworkSend for Out {
    async fn send_to(&mut self, data: &[u8], to: Address) -> Result<(), Error> {
        let address = to.udp().ok_or(ErrorCode::NoNetworkInterface)?;
        self.0.send(Datagram { address, bytes: data.to_vec() }).map_err(|_| ErrorCode::NoNetworkInterface.into())
    }
}

pub(crate) struct In {
    from: UnboundedReceiver<Datagram>,
    /// It has come, but nobody has taken it yet.
    waiting: Option<Datagram>,
}

impl In {
    pub fn new(from: UnboundedReceiver<Datagram>) -> Self {
        Self { from, waiting: None }
    }
}

impl NetworkReceive for In {
    async fn wait_available(&mut self) -> Result<(), Error> {
        if self.waiting.is_none() {
            self.waiting = Some(self.from.recv().await.ok_or(ErrorCode::NoNetworkInterface)?);
        }
        Ok(())
    }

    async fn recv_from(&mut self, buffer: &mut [u8]) -> Result<(usize, Address), Error> {
        loop {
            self.wait_available().await?;
            let Some(Datagram { address, bytes }) = self.waiting.take() else { continue };
            // Longer ones are no messages of Matter.
            if let Some(space) = buffer.get_mut(..bytes.len()) {
                space.copy_from_slice(&bytes);
                return Ok((bytes.len(), Address::Udp(address)));
            }
        }
    }
}
