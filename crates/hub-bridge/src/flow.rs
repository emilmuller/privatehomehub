//! Packets that may get lost, for calls. Nothing is sent twice, because a voice that comes too late is worth nothing.

use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex, PoisonError},
};

use bytes::{Bytes, BytesMut};
use hub_protocol::HubKey;
use tokio::sync::mpsc;

use crate::Bridge;

/// Packets of one flow that wait here. Whoever is further behind than this loses some.
const MOST_WAITING: usize = 512;
/// Halves whose other half has not come yet.
const MOST_HALVES: usize = 32;

const NUMBER: usize = 8;
const HEAD: usize = NUMBER + 1;
const HALF_HEAD: usize = HEAD + 2;

const WHOLE: u8 = 0;
const FIRST: u8 = 1;
const SECOND: u8 = 2;

type Key = (HubKey, u64);

/// Where packets go when they arrive.
#[derive(Default)]
pub(crate) struct Flows(Mutex<HashMap<Key, Receiving>>);

struct Receiving {
    packets: mpsc::Sender<Bytes>,
    halves: VecDeque<(u16, u8, Bytes)>,
}

impl Receiving {
    /// The whole packet, once both halves are there.
    fn join(&mut self, number: u16, half: u8, data: Bytes) -> Option<Bytes> {
        let other = self.halves.iter().position(|(other, kind, _)| *other == number && *kind != half);
        let Some((_, _, other)) = other.and_then(|index| self.halves.remove(index)) else {
            if self.halves.len() == MOST_HALVES {
                self.halves.pop_front();
            }
            self.halves.push_back((number, half, data));
            return None;
        };
        let (first, second) = if half == FIRST { (data, other) } else { (other, data) };
        let mut whole = BytesMut::with_capacity(first.len() + second.len());
        whole.extend_from_slice(&first);
        whole.extend_from_slice(&second);
        Some(whole.freeze())
    }
}

impl Flows {
    pub fn arrived(&self, from: HubKey, mut packet: Bytes) {
        if packet.len() < HEAD {
            return;
        }
        let head = packet.split_to(HEAD);
        let flow = u64::from_be_bytes(head[..NUMBER].try_into().expect("eight bytes"));
        let mut flows = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        // Nobody listens to what nobody agreed on.
        let Some(receiving) = flows.get_mut(&(from, flow)) else { return };
        let packet = match head[NUMBER] {
            WHOLE => Some(packet),
            half @ (FIRST | SECOND) if packet.len() >= 2 => {
                let number = packet.split_to(2);
                receiving.join(u16::from_be_bytes([number[0], number[1]]), half, packet)
            }
            _ => None,
        };
        if let Some(packet) = packet {
            _ = receiving.packets.try_send(packet);
        }
    }
}

/// Packets between two hubs that belong together, such as those of one call. It lives on when the connection breaks and
/// comes back. Both hubs open it with the same number, which one of them made up and told the other in a request.
pub struct Flow {
    sender: FlowSender,
    packets: mpsc::Receiver<Bytes>,
}

/// The half that sends. Cheap to clone.
#[derive(Clone)]
pub struct FlowSender {
    bridge: Bridge,
    key: Key,
    halves: Arc<Mutex<u16>>,
}

impl Flow {
    pub(crate) fn open(bridge: Bridge, home: HubKey, number: u64) -> Self {
        let (sender, packets) = mpsc::channel(MOST_WAITING);
        let key = (home, number);
        let receiving = Receiving { packets: sender, halves: VecDeque::new() };
        bridge.flows().0.lock().unwrap_or_else(PoisonError::into_inner).insert(key, receiving);
        Self { sender: FlowSender { bridge, key, halves: Arc::default() }, packets }
    }

    pub fn send(&self, packet: &[u8]) -> bool {
        self.sender.send(packet)
    }

    pub fn sender(&self) -> FlowSender {
        self.sender.clone()
    }

    /// The next packet. `None` if somebody opened the same flow again and gets them now.
    pub async fn receive(&mut self) -> Option<Bytes> {
        self.packets.recv().await
    }
}

impl Drop for Flow {
    fn drop(&mut self) {
        self.packets.close();
        let mut flows = self.sender.bridge.flows().0.lock().unwrap_or_else(PoisonError::into_inner);
        if flows.get(&self.sender.key).is_some_and(|receiving| receiving.packets.is_closed()) {
            flows.remove(&self.sender.key);
        }
    }
}

impl FlowSender {
    /// Never waits. `false` if there is no connection at the moment or the packet is far too large.
    pub fn send(&self, packet: &[u8]) -> bool {
        let Some(connection) = self.bridge.connection(self.key.0) else { return false };
        let Some(most) = connection.max_datagram_size() else { return false };
        let number = self.key.1.to_be_bytes();
        if HEAD + packet.len() <= most {
            return connection.send_datagram([&number[..], &[WHOLE], packet].concat().into()).is_ok();
        }
        let (first, second) = packet.split_at(packet.len().div_ceil(2));
        if HALF_HEAD + first.len() > most {
            return false;
        }
        let count = {
            let mut halves = self.halves.lock().unwrap_or_else(PoisonError::into_inner);
            *halves = halves.wrapping_add(1);
            halves.to_be_bytes()
        };
        [(FIRST, first), (SECOND, second)]
            .into_iter()
            .all(|(kind, half)| connection.send_datagram([&number[..], &[kind], &count, half].concat().into()).is_ok())
    }
}
