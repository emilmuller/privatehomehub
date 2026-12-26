//! Devices in other homes.
//!
//! A call has one hub in the middle, the one that keeps the chat. A device in another home cannot reach it, and only
//! talks to its own hub anyway. So its hub passes the packets on, as they are: it is not one end of the line, and does
//! not even learn who speaks when. What one end measures is the whole way, so it never sends more than fits through the
//! line between the homes.
//!
//! In front of each packet is the number of the way on which it came from the device. Devices try all their addresses at
//! once, and an answer has to go back exactly where the question came from.

use std::{
    net::{IpAddr, Ipv4Addr, SocketAddr},
    sync::{Arc, Mutex, OnceLock, PoisonError},
};

use hub_line::line::Terms;
use hub_sockets::Sockets;

use crate::RelayError;

/// Brings a packet to the other hub, or loses it. Must not wait.
pub type Way = Arc<dyn Fn(&[u8]) + Send + Sync>;

/// More than this many pairs of addresses do not make it likelier to find a way.
const MOST_PAIRS: usize = 64;

/// What this hub calls itself towards devices in other homes. It is an address that nobody has (RFC 2544), like those of
/// the devices: packets between the hubs do not need any, but a line wants to know from where to where they go.
pub(crate) const HERE: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(198, 18, 0, 1)), 1);

/// The address of a device in another home on one of its ways.
pub(crate) fn address(device: u16, pair: u8) -> SocketAddr {
    let [high, low] = device.to_be_bytes();
    SocketAddr::new(Ipv4Addr::new(198, 19, high, low).into(), 1 + u16::from(pair))
}

/// The other way round, if it is one.
pub(crate) fn device_at(address: SocketAddr) -> Option<(u16, u8)> {
    match address.ip() {
        IpAddr::V4(ip) if ip.octets()[..2] == [198, 19] => {
            let [.., high, low] = ip.octets();
            Some((u16::from_be_bytes([high, low]), u8::try_from(address.port().checked_sub(1)?).ok()?))
        }
        _ => None,
    }
}

#[derive(Default)]
struct Pairs {
    all: Mutex<Vec<(SocketAddr, SocketAddr)>>,
    /// What the first packet on each way contains, because only the device and the hubs know it.
    sign: OnceLock<Vec<u8>>,
}

impl Pairs {
    fn number(&self, from: SocketAddr, to: SocketAddr, data: &[u8]) -> Option<u8> {
        let mut all = self.all.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(known) = all.iter().position(|pair| *pair == (from, to)) {
            return Some(known as u8);
        }
        let sign = self.sign.get()?;
        if all.len() >= MOST_PAIRS || !data.windows(sign.len()).any(|part| part == sign) {
            return None;
        }
        all.push((from, to));
        Some(all.len() as u8 - 1)
    }
}

fn read(terms: serde_json::Value) -> Result<Terms, RelayError> {
    serde_json::from_value(terms).map_err(|error| RelayError::Terms(error.to_string()))
}

/// Passes on what a device of this home sends and gets in a call that another hub keeps. It goes on until this is
/// dropped.
pub struct Passing {
    sockets: Sockets,
    pairs: Arc<Pairs>,
}

impl Passing {
    /// `places` limits the addresses, for tests.
    pub fn open(places: Option<&[IpAddr]>, way: Way) -> Self {
        let pairs = Arc::<Pairs>::default();
        let known = pairs.clone();
        let sockets = Sockets::open(places, move |from, to, data| {
            if let Some(pair) = known.number(from, to, &data) {
                way(&[&[pair], &*data].concat());
            }
            true
        });
        Self { sockets, pairs }
    }

    /// What the other hub gets to know of how to reach the device, which is that it is reached through this one. The
    /// addresses in this home are nobody else's business.
    pub fn hide(device: &serde_json::Value) -> Result<serde_json::Value, RelayError> {
        Ok(serde_json::to_value(read(device.clone())?.through(&[])).expect("plain data"))
    }

    /// What the device gets to hear instead of what the other hub answered: that it is reached through this one.
    pub fn agree(&self, device: &serde_json::Value, hub: serde_json::Value) -> Result<serde_json::Value, RelayError> {
        let (device, hub) = (read(device.clone())?, read(hub)?);
        _ = self.pairs.sign.set(hub.greeting_from(&device));
        Ok(serde_json::to_value(hub.through(&self.sockets.places())).expect("plain data"))
    }

    /// Something came from the other hub.
    pub fn arrived(&self, packet: &[u8]) {
        let Some((pair, data)) = packet.split_first() else { return };
        let pair = self.pairs.all.lock().unwrap_or_else(PoisonError::into_inner).get(usize::from(*pair)).copied();
        if let Some((device, here)) = pair {
            self.sockets.send(here, device, data);
        }
    }
}
