//! The hub as a node of a Thread network.
//!
//! Most programs leave Thread to a border router next to them and talk to it over the network of the computer. That
//! needs Linux, routes in the operating system, and a service of its own. Here, OpenThread runs inside the hub instead,
//! with an antenna on a USB port as its radio. So the hub is a router in the network like any lamp, it reaches each
//! device directly, and devices register with it. It works the same on Windows, Linux and a Mac.
//!
//! [`Network::join`] joins a network with its dataset, which holds the keys. [`new_network`] makes the dataset of a new one.
//! [`State`] says everything that this node knows of the network, so that people can see where a problem is. [`Mesh`] is the
//! whole network, also the parts that are too far away to be heard here: its members say whom they hear, when somebody
//! wants to know ([`Lookout`]). No key is ever in either of them.

// Without OpenThread, nobody uses what is there for it.
#![cfg_attr(target_env = "msvc", allow(dead_code))]

mod antenna;
mod dataset;
mod network;
#[cfg_attr(target_env = "msvc", path = "no_node.rs")]
mod node;
mod port;
#[cfg(not(target_env = "msvc"))]
mod raw;
mod saved;
#[cfg(not(target_env = "msvc"))]
mod survey;

use std::net::{Ipv6Addr, SocketAddrV6};

use serde::{Deserialize, Serialize};

pub use antenna::Antenna;
pub use dataset::new_network;
pub use network::{Join, Lookout, Network, Pinger, Socket};
pub use port::{Port, SPEED};
pub use saved::{Keep, Saved};

#[derive(Debug, thiserror::Error)]
pub enum ThreadError {
    #[error("The antenna can't be opened: {0}")]
    Port(#[from] std::io::Error),
    #[error("The antenna doesn't answer. It may have firmware for Zigbee and not for Thread")]
    Silent,
    #[error("These aren't the keys of a Thread network")]
    Dataset,
    #[error("OpenThread reports error {0}")]
    OpenThread(u32),
    #[error("The connection to the antenna is closed")]
    Closed,
    #[error("This build has no support for Thread. Build the smart home with GCC or Clang")]
    NotBuilt,
}

#[cfg(not(target_env = "msvc"))]
impl From<openthread::OtError> for ThreadError {
    fn from(error: openthread::OtError) -> Self {
        Self::OpenThread(error.into_inner())
    }
}

/// What came in from a device, or goes out to one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Datagram {
    pub address: SocketAddrV6,
    pub bytes: Vec<u8>,
}

/// What this node is in the network.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    #[default]
    Off,
    /// It looks for the network.
    Searching,
    /// It is in the network, but passes nothing on for others.
    Child,
    Router,
    /// The router that keeps the list of all routers. The network chooses it by itself.
    Leader,
}

/// Everything that this node knows of the network right now.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct State {
    pub role: Role,
    /// The name of the network.
    pub name: String,
    pub channel: u8,
    /// All that can reach each other have the same one. Two of them mean that the network has fallen apart.
    pub partition: u32,
    /// The short address of this node, which says where it is in the network.
    pub short_address: u16,
    /// The long address of its radio.
    pub radio_address: u64,
    pub addresses: Vec<Address>,
    /// Those that this node hears directly.
    pub neighbors: Vec<Neighbor>,
    pub routers: Vec<Router>,
    /// Devices that have registered here.
    pub hosts: Vec<Host>,
    pub traffic: Traffic,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Address {
    pub ip: Ipv6Addr,
    /// It only works inside of the Thread network.
    pub is_mesh_local: bool,
    /// It says where the node is, and changes when that does.
    pub is_place: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Neighbor {
    pub radio_address: u64,
    pub short_address: u16,
    /// Seconds since it was last heard.
    pub age: u32,
    /// How strong its signal is on average and was last, in dBm. −40 is strong, −90 is almost nothing.
    pub signal: Option<i8>,
    pub last_signal: Option<i8>,
    /// From 0 to 3.
    pub quality: u8,
    /// How many of a hundred transmissions, and of a hundred messages after all tries, don't arrive.
    pub lost_frames: u8,
    pub lost_messages: u8,
    /// It listens all the time. Those with a battery don't.
    pub is_awake: bool,
    /// It depends on this node, which keeps messages for it while it sleeps.
    pub is_child: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Router {
    pub radio_address: u64,
    pub short_address: u16,
    /// The router that messages to it go through first, as its number. It is its own number if they go straight there.
    pub number: u8,
    pub through: u8,
    /// How far away it is. Lower is better.
    pub cost: u8,
    pub quality_in: u8,
    pub quality_out: u8,
    pub is_direct: bool,
}

/// A device that has registered here, with where to reach it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Host {
    pub name: String,
    pub addresses: Vec<Ipv6Addr>,
    pub services: Vec<Service>,
    /// It has not been heard of in time, or has said goodbye.
    pub is_gone: bool,
    /// Seconds until it has to register again.
    pub expires_in: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Service {
    pub name: String,
    /// Such as `_matter._tcp.default.service.arpa.`.
    pub kind: String,
    pub port: u16,
    pub details: Vec<u8>,
}

/// How often the radio of this node has sent and heard something since it started.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Traffic {
    pub sent: u32,
    pub heard: u32,
    /// It sent something again, because nobody confirmed it.
    pub retries: u32,
    /// The channel was busy.
    pub busy: u32,
    /// What it heard was damaged.
    pub damaged: u32,
}

/// The whole network, as its members describe it. Empty until somebody has wanted to know.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Mesh {
    pub members: Vec<Member>,
    /// How often all of them have been asked.
    pub rounds: u32,
}

/// Somebody in the network.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    pub short_address: u16,
    /// None until it has answered. This one stays the same for good.
    pub radio_address: Option<u64>,
    pub kind: MemberKind,
    /// It connects the network with another one.
    pub leads_out: bool,
    /// Who made it and what it is, if it says so. Most devices don't.
    pub maker: Option<String>,
    pub product: Option<String>,
    /// A router has one to each router that it hears, and everyone else only the one to their parent.
    pub links: Vec<Link>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemberKind {
    /// It passes messages on for others.
    Router,
    /// It only has its parent, and listens all the time.
    Awake,
    /// The same, but it only listens now and then, because it has a battery.
    Sleeping,
}

/// How well two members hear each other.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Link {
    /// The short address of the other one.
    pub to: u16,
    /// In the direction that is worse: 1 is weak, 2 is medium, 3 is strong. None if nobody has said it yet.
    pub quality: Option<u8>,
    /// In dBm, and how many of a hundred transmissions and of a hundred messages after all tries don't arrive. Only newer
    /// devices can say that.
    pub signal: Option<i8>,
    pub lost_frames: Option<u8>,
    pub lost_messages: Option<u8>,
}
