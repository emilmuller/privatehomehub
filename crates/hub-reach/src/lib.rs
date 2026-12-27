//! An endpoint that can be found from anywhere.
//!
//! Most homes cannot be called from the internet: their router lets nobody in. So both ends go out, meet at a relay,
//! and from there find a direct way through their routers (iroh does that). If there is none, the relay goes on passing
//! packets on, and cannot open them.
//!
//! This crate only decides how such an endpoint is set up here. What goes over it is up to `hub-bridge`, for hubs of
//! different homes, and `hub-away`, for devices that are not at home. Both can carry a [`Flow`].

#[cfg_attr(target_family = "wasm", path = "bind_in_browser.rs")]
mod bind;
mod flow;
mod room;

use std::{
    fmt,
    net::{Ipv4Addr, SocketAddr},
    sync::Arc,
};

pub use bind::bind;
#[cfg(not(target_family = "wasm"))]
pub use bind::{is_relay, tell_moves};
pub use flow::{Flow, FlowSender, Flows, FlowsWith};
use hub_protocol::Place;
use iroh::{
    Endpoint, EndpointAddr, EndpointId, RelayMode, RelayUrl, SecretKey, TransportAddr,
    endpoint::{Builder, QuicTransportConfig, QuicTransportConfigBuilder, presets::Empty},
};
use noq_proto::congestion::CubicConfig;
use tokio::sync::watch;

/// How far an endpoint may go to be found. `port` is the UDP port to use if it is free: others look there first, and
/// people can open it in their router.
#[derive(Debug, Clone)]
pub enum Reach {
    /// Everywhere, with these relays.
    Internet { relays: Chosen, port: u16 },
    /// Only others on the same computer, to try things out. Nothing leaves it.
    ThisComputer { port: u16 },
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Relays {
    /// The ones of the makers of iroh. Everybody may use them, slowly and without a promise.
    #[default]
    Public,
    Own(Vec<String>),
}

/// The relays that somebody chose. All copies are the same choice, so an endpoint that is open follows when they choose
/// others.
#[derive(Debug, Clone)]
pub struct Chosen(watch::Sender<Relays>);

impl From<Relays> for Chosen {
    fn from(relays: Relays) -> Self {
        Self(watch::Sender::new(relays))
    }
}

impl Chosen {
    pub fn now(&self) -> Relays {
        self.0.borrow().clone()
    }

    pub fn choose(&self, relays: Relays) {
        self.0.send_if_modified(|now| {
            let is_new = *now != relays;
            *now = relays;
            is_new
        });
    }

    pub fn changes(&self) -> watch::Receiver<Relays> {
        self.0.subscribe()
    }
}

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct ReachError(String);

impl ReachError {
    fn new(error: impl fmt::Display) -> Self {
        Self(error.to_string())
    }
}

/// More would only be there to make somebody knock on many doors.
const MOST: usize = 24;

impl Reach {
    /// For a device that wants to get to this place, and nowhere else.
    pub fn to(place: &Place) -> Self {
        let is_here = place.relays.is_empty() && place.addresses.iter().all(|address| address.ip().is_loopback());
        if is_here {
            Self::ThisComputer { port: 0 }
        } else {
            Self::Internet { relays: Relays::Own(place.relays.clone()).into(), port: 0 }
        }
    }

    fn relays(&self) -> Result<RelayMode, ReachError> {
        match self {
            Self::ThisComputer { .. } => Ok(RelayMode::Disabled),
            Self::Internet { relays, .. } => mode(&relays.now()),
        }
    }

    /// Everything that `endpoint` can be found by. It is connected to one of the relays, and that can be another one
    /// tomorrow, so whoever looks for it asks at all of them.
    pub fn place(&self, endpoint: &Endpoint) -> Place {
        let address = endpoint.addr();
        let mut relays: Vec<_> = address.relay_urls().map(ToString::to_string).collect();
        for relay in self.relay_names() {
            if !relays.contains(&relay) {
                relays.push(relay);
            }
        }
        Place { endpoint: *address.id.as_bytes(), relays, addresses: address.ip_addrs().copied().collect() }
    }

    /// Where to look for an endpoint that has the same reach, if nothing is known of it but its name.
    pub fn place_of(&self, endpoint: [u8; 32]) -> Place {
        let addresses = match self {
            Self::ThisComputer { port } => vec![(Ipv4Addr::LOCALHOST, *port).into()],
            Self::Internet { .. } => vec![],
        };
        Place { endpoint, relays: self.relay_names(), addresses }
    }

    fn relay_names(&self) -> Vec<String> {
        let relays: Vec<RelayUrl> = self.relays().map(|mode| mode.relay_map().urls()).unwrap_or_default();
        relays.iter().map(ToString::to_string).collect()
    }
}

fn mode(relays: &Relays) -> Result<RelayMode, ReachError> {
    Ok(match relays {
        Relays::Public => RelayMode::Default,
        Relays::Own(relays) => {
            let relays = relays.iter().map(|url| url.parse::<RelayUrl>()).collect::<Result<Vec<_>, _>>();
            RelayMode::custom(relays.map_err(ReachError::new)?)
        }
    })
}

/// Lets connections carry calls, next to everything else and without waiting for it.
pub fn with_calls(transport: QuicTransportConfigBuilder) -> QuicTransportConfigBuilder {
    transport
        .congestion_controller_factory(Arc::new(room::Rooms(Arc::new(CubicConfig::default()))))
        // Hardly anything waits here. If it does nevertheless, the oldest is of no use any more.
        .datagram_send_buffer_size(128 * 1024)
}

/// What is the same wherever it runs.
fn builder(
    secret: &[u8; 32],
    reach: &Reach,
    protocol: &[u8],
    transport: QuicTransportConfig,
) -> Result<Builder, ReachError> {
    Ok(Endpoint::builder(Empty)
        // Prefers what is safe from quantum computers. The other kind is there for relays, which pass on nothing but
        // what both ends have sealed.
        .crypto_provider(hub_primitives::tls())
        .secret_key(SecretKey::from_bytes(secret))
        .alpns(vec![protocol.to_vec()])
        .transport_config(transport)
        .relay_mode(reach.relays()?))
}

/// The relays that everybody may use, for whoever knows nothing else of a hub.
pub fn public_relays() -> Vec<String> {
    Reach::Internet { relays: Relays::Public.into(), port: 0 }.relay_names()
}

/// Where to call. Nothing if that is not a place on the internet.
pub fn address(place: &Place) -> Option<EndpointAddr> {
    let id = EndpointId::from_bytes(&place.endpoint).ok()?;
    let relays = place.relays.iter().filter_map(|url| url.parse::<RelayUrl>().ok()).map(TransportAddr::Relay);
    let addresses = place.addresses.iter().copied().map(TransportAddr::Ip);
    Some(EndpointAddr::from_parts(id, relays.take(MOST).chain(addresses.take(MOST))))
}

/// Says goodbye to everybody, also when nobody can wait for it.
pub fn close(endpoint: &Endpoint) {
    let endpoint = endpoint.clone();
    let closed = async move { endpoint.close().await };
    #[cfg(target_family = "wasm")]
    n0_future::task::spawn(closed);
    #[cfg(not(target_family = "wasm"))]
    if let Ok(runtime) = tokio::runtime::Handle::try_current() {
        runtime.spawn(closed);
    }
}

/// An address that stands for an endpoint, wherever it is, for what wants to tell callers apart by their address.
pub fn stand_in(endpoint: &[u8; 32]) -> SocketAddr {
    let mut ip = [0xfd; 16];
    ip[1..].copy_from_slice(&endpoint[..15]);
    (ip, 0).into()
}
