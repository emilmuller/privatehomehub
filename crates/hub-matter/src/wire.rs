//! How messages get to devices and back.

use std::{fmt, net::SocketAddr, rc::Rc, sync::Arc, time::Duration};

use futures::future::BoxFuture;
use rs_matter::{
    error::{Error, ErrorCode},
    transport::{
        network::{Address, NetworkReceive, NetworkSend, btp::Btp},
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
pub struct Wire {
    pub to_devices: UnboundedSender<Datagram>,
    pub from_devices: UnboundedReceiver<Datagram>,
    pub reaches: Option<Reaches>,
}

/// Says whether anything answers at an address, such as to a ping, when the device there wakes up at least this often.
/// `None` if nobody can say. That tells a device that has stopped working from one without power.
pub type Reaches = Arc<dyn Fn(SocketAddr, Duration) -> BoxFuture<'static, Option<bool>> + Send + Sync>;

impl fmt::Debug for Wire {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Wire").finish_non_exhaustive()
    }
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

    /// Reads it from the record in which a device registers, where each entry has its length in front.
    pub fn of_record(mut record: &[u8]) -> Self {
        let mut entries = Vec::new();
        while let Some((length, rest)) = record.split_first() {
            let Some((entry, rest)) = rest.split_at_checked((*length).into()) else { break };
            entries.extend(str::from_utf8(entry));
            record = rest;
        }
        Self::read(entries)
    }

    /// It has a battery, or saves power for another reason.
    pub fn sleeps(&self) -> bool {
        /// What a device with Thread says that always listens, because messages take long there. One that sleeps adds its
        /// own time to that.
        const AWAKE: u32 = 2000;
        self.idle.is_some_and(|idle| idle > AWAKE)
    }
}

/// The number of a device, from the name under which it registers in this [home](crate::Keys::home). None if it belongs
/// to another one: a device can be in several homes at once and registers for each.
pub fn node_of(name: &str, home: u64) -> Option<u64> {
    let (of, node) = name.split_once('-')?;
    let number = |text: &str| u64::from_str_radix(text, 16).ok();
    number(node).filter(|_| number(of) == Some(home))
}

/// The name under which a device registers in a [home](crate::Keys::home), see [`node_of`].
pub fn name_of(node: u64, home: u64) -> String {
    format!("{home:016X}-{node:016X}")
}

impl From<Pace> for PeerMrpParams {
    fn from(pace: Pace) -> Self {
        Self { sii: pace.idle, sai: pace.active, sat: pace.awake }
    }
}

pub(crate) struct Out {
    pub to_devices: UnboundedSender<Datagram>,
    pub to_radio: UnboundedSender<Vec<u8>>,
}

impl NetworkSend for Out {
    async fn send_to(&mut self, data: &[u8], to: Address) -> Result<(), Error> {
        let bytes = data.to_vec();
        let is_sent = match to {
            Address::Btp(_) => self.to_radio.send(bytes).is_ok(),
            Address::Udp(address) => self.to_devices.send(Datagram { address, bytes }).is_ok(),
            _ => false,
        };
        is_sent.then_some(()).ok_or(ErrorCode::NoNetworkInterface.into())
    }
}

pub(crate) struct In {
    from: UnboundedReceiver<Datagram>,
    /// It has come, but nobody has taken it yet.
    waiting: Option<Datagram>,
    /// What comes over Bluetooth.
    radio: Rc<Btp>,
}

impl In {
    pub fn new(from: UnboundedReceiver<Datagram>, radio: Rc<Btp>) -> Self {
        Self { from, waiting: None, radio }
    }
}

impl NetworkReceive for In {
    async fn wait_available(&mut self) -> Result<(), Error> {
        if self.waiting.is_none() {
            tokio::select! {
                datagram = self.from.recv() => self.waiting = Some(datagram.ok_or(ErrorCode::NoNetworkInterface)?),
                ready = self.radio.wait_available() => ready?,
            }
        }
        Ok(())
    }

    async fn recv_from(&mut self, buffer: &mut [u8]) -> Result<(usize, Address), Error> {
        loop {
            self.wait_available().await?;
            let Some(Datagram { address, bytes }) = self.waiting.take() else {
                match self.radio.recv(buffer).await {
                    Ok((length, from)) => return Ok((length, Address::Btp(from))),
                    // Something is wrong with this one, and not with the others.
                    Err(error) => {
                        tracing::debug!(%error, "A message over Bluetooth can't be read");
                        self.radio.reset();
                        continue;
                    }
                }
            };
            // Longer ones are no messages of Matter.
            if let Some(space) = buffer.get_mut(..bytes.len()) {
                space.copy_from_slice(&bytes);
                return Ok((bytes.len(), Address::Udp(address)));
            }
        }
    }
}
