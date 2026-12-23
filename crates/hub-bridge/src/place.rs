use std::net::SocketAddr;

use iroh::{EndpointAddr, EndpointId, RelayUrl, TransportAddr};
use serde::{Deserialize, Serialize};

use crate::{BridgeError, Result};

/// Where to find a hub from anywhere. Nothing here has to be true: only the hub with the right key is let in.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Place {
    /// What the network layer calls the hub.
    #[serde(rename = "e", with = "bytes32")]
    pub endpoint: [u8; 32],
    /// Relays it stays connected to. They pass on sealed packets until both hubs have found a direct way.
    #[serde(rename = "r", default)]
    pub relays: Vec<String>,
    /// Its own addresses, at home and as the internet sees them.
    #[serde(rename = "a", default)]
    pub addresses: Vec<SocketAddr>,
}

/// More would only be there to make this hub knock on many doors.
const MOST: usize = 24;

impl Place {
    pub(crate) fn of(address: &EndpointAddr) -> Self {
        Self {
            endpoint: *address.id.as_bytes(),
            relays: address.relay_urls().map(ToString::to_string).collect(),
            addresses: address.ip_addrs().copied().collect(),
        }
    }

    pub(crate) fn address(&self) -> Result<EndpointAddr> {
        let id = EndpointId::from_bytes(&self.endpoint).map_err(|_| BridgeError::Place)?;
        let relays = self.relays.iter().filter_map(|url| url.parse::<RelayUrl>().ok()).map(TransportAddr::Relay);
        let addresses = self.addresses.iter().copied().map(TransportAddr::Ip);
        Ok(EndpointAddr::from_parts(id, relays.take(MOST).chain(addresses.take(MOST))))
    }
}

mod bytes32 {
    use hub_protocol::Bytes;
    use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error};

    pub fn serialize<S: Serializer>(bytes: &[u8; 32], to: S) -> Result<S::Ok, S::Error> {
        Bytes(bytes.to_vec()).serialize(to)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<[u8; 32], D::Error> {
        Bytes::deserialize(from)?.0.try_into().map_err(|_| D::Error::custom("this has to be 32 bytes"))
    }
}
