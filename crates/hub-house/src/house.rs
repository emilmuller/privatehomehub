//! The hub among the devices.

use std::{
    collections::HashMap,
    net::{Ipv6Addr, SocketAddr, SocketAddrV6},
};

use hub_matter::{Controller, Heard, Keys, KeysError, Pace, Place, Wire};
use hub_thread::{Host, Join, Network, Port, State as ThreadState, ThreadError};
use tokio::sync::{mpsc, watch};

/// What Matter devices register as.
const MATTER: &str = "_matter._tcp";

#[derive(Debug, thiserror::Error)]
pub enum HouseError {
    #[error(transparent)]
    Thread(#[from] ThreadError),
    #[error(transparent)]
    Keys(#[from] KeysError),
}

/// All devices of the house that can be reached.
pub struct House {
    pub devices: Controller,
    network: Network,
}

impl House {
    /// Joins the Thread network and keeps in touch with every device in it that belongs to this home. What the devices
    /// say goes to `heard`.
    pub async fn open(
        antenna: Port,
        join: Join,
        keys: &Keys,
        heard: mpsc::UnboundedSender<Heard>,
    ) -> Result<Self, HouseError> {
        let network = Network::join(antenna, join).await?;
        let mut socket = network.open(0).await?;
        let (to_devices, mut goes) = mpsc::unbounded_channel::<hub_matter::Datagram>();
        let (came, from_devices) = mpsc::unbounded_channel();
        let devices = Controller::start(keys, Wire { to_devices, from_devices }, heard)?;
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    datagram = goes.recv() => {
                        let Some(datagram) = datagram else { return };
                        let SocketAddr::V6(address) = datagram.address else { continue };
                        if let Err(error) = socket.send(address, datagram.bytes) {
                            tracing::warn!(%error, "Nothing gets into the Thread network any more");
                            return;
                        }
                    }
                    datagram = socket.receive() => {
                        let Some(datagram) = datagram else { return };
                        let address = SocketAddr::V6(datagram.address);
                        if came.send(hub_matter::Datagram { address, bytes: datagram.bytes }).is_err() {
                            return;
                        }
                    }
                }
            }
        });
        tokio::spawn(find(network.state(), devices.clone(), keys.home()?));
        Ok(Self { devices, network })
    }

    /// What the hub knows of the Thread network.
    pub fn network(&self) -> watch::Receiver<ThreadState> {
        self.network.state()
    }

    /// Says goodbye to the network.
    pub async fn close(self) {
        self.network.leave().await;
    }
}

/// Tells the controller where each device of this home is, for as long as there is a network.
async fn find(mut state: watch::Receiver<ThreadState>, devices: Controller, home: u64) {
    let mut known: HashMap<u64, (Option<Place>, u32)> = HashMap::new();
    while state.changed().await.is_ok() {
        for (node, place, expires_in) in found(&state.borrow_and_update(), home) {
            let before = known.insert(node, (place, expires_in));
            if before.is_none() {
                devices.follow(node, None);
            }
            // Its time only goes up when it registers again, and then it's certainly there.
            if before.is_none_or(|(at, left)| at != place || expires_in > left) {
                devices.place(node, place);
            }
        }
    }
}

/// The devices of this home that have registered: which one, where, and for how much longer in seconds.
fn found(state: &ThreadState, home: u64) -> Vec<(u64, Option<Place>, u32)> {
    let mut found = Vec::new();
    for host in &state.hosts {
        for service in host.services.iter().filter(|service| service.kind.starts_with(MATTER)) {
            let Some(node) = hub_matter::node_of(&service.name, home) else { continue };
            let place = way_to(host, state).filter(|_| !host.is_gone).map(|address| Place {
                address: SocketAddrV6::new(address, service.port, 0, 0).into(),
                pace: Pace::of_record(&service.details),
            });
            found.push((node, place, host.expires_in));
        }
    }
    found
}

/// The address of a device that this node can reach. It may have others, from a border router that is gone.
fn way_to(host: &Host, state: &ThreadState) -> Option<Ipv6Addr> {
    let network = |address: &Ipv6Addr| address.octets()[..8].to_vec();
    let is_near = |address: &&Ipv6Addr| state.addresses.iter().any(|own| network(&own.ip) == network(address));
    host.addresses.iter().find(is_near).or(host.addresses.first()).copied()
}

#[cfg(test)]
mod tests {
    use hub_thread::{Address, Service};

    use super::*;

    #[test]
    fn finds_the_devices_of_this_home() {
        let service = |name: &str, kind: &str| Service {
            name: name.into(),
            kind: format!("{kind}.default.service.arpa."),
            port: 5540,
            details: b"\x08SII=5000\x07SAI=300\x03T=0".to_vec(),
        };
        let host = |name: &str, services| Host {
            name: name.into(),
            addresses: ["fd00:9::1", "fd00:1::7"].map(|address| address.parse().unwrap()).to_vec(),
            services,
            is_gone: name == "gone",
            expires_in: 7000,
        };
        let state = ThreadState {
            addresses: vec![Address { ip: "fd00:1::1".parse().unwrap(), is_mesh_local: true, is_place: false }],
            hosts: vec![
                host("plug", vec![service("00000000000000AA-000000000000000F", MATTER)]),
                host("gone", vec![service("00000000000000AA-0000000000000010", MATTER)]),
                host("of-others", vec![service("00000000000000BB-000000000000000F", MATTER)]),
                host("new", vec![service("0123456789ABCDEF", "_matterc._udp"), service("speaker", "_other._tcp")]),
            ],
            ..ThreadState::default()
        };
        let pace = Pace { idle: Some(5000), active: Some(300), awake: None };
        let place = Place { address: "[fd00:1::7]:5540".parse().unwrap(), pace };
        assert_eq!(found(&state, 0xAA), [(15, Some(place), 7000), (16, None, 7000)]);
    }
}
