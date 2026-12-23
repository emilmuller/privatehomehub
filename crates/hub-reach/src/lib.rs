//! An endpoint that can be found from anywhere.
//!
//! Most homes cannot be called from the internet: their router lets nobody in. So both ends go out, meet at a relay,
//! and from there find a direct way through their routers (iroh does that). If there is none, the relay goes on passing
//! packets on, and cannot open them.
//!
//! This crate only decides how such an endpoint is set up here. What goes over it is up to `hub-bridge`, for hubs of
//! different homes, and `hub-away`, for devices that are not at home. Both can carry a [`Flow`].

mod flow;
mod room;

use std::{
    fmt,
    net::{Ipv4Addr, Ipv6Addr, SocketAddr},
    sync::Arc,
    time::Duration,
};

pub use flow::{Flow, FlowSender, Flows, FlowsWith};
use hub_protocol::Place;
use iroh::{
    Endpoint, EndpointAddr, EndpointId, RelayMode, RelayUrl, SecretKey, TransportAddr,
    endpoint::{BindOpts, PortmapperConfig, QuicTransportConfig, QuicTransportConfigBuilder, presets::Empty},
    tls::CaTlsConfig,
};
use noq_proto::congestion::CubicConfig;
use rustls::crypto::{CryptoProvider, aws_lc_rs};

/// How far an endpoint may go to be found. `port` is the UDP port to use if it is free: others look there first, and
/// people can open it in their router.
#[derive(Debug, Clone)]
pub enum Reach {
    /// Everywhere, with these relays.
    Internet { relays: Relays, port: u16 },
    /// Only others on the same computer, to try things out. Nothing leaves it.
    ThisComputer { port: u16 },
}

#[derive(Debug, Clone, Default)]
pub enum Relays {
    /// The ones of the makers of iroh. Everybody may use them, slowly and without a promise.
    #[default]
    Public,
    Own(Vec<String>),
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

/// An endpoint that was closed a moment ago lets go of its port only when everything that used it is done.
const TRIES: usize = 6;
const BETWEEN_TRIES: Duration = Duration::from_millis(50);

impl Reach {
    /// For a device that wants to get to this place, and nowhere else.
    pub fn to(place: &Place) -> Self {
        let is_here = place.relays.is_empty() && place.addresses.iter().all(|address| address.ip().is_loopback());
        if is_here {
            Self::ThisComputer { port: 0 }
        } else {
            Self::Internet { relays: Relays::Own(place.relays.clone()), port: 0 }
        }
    }

    fn relays(&self) -> Result<RelayMode, ReachError> {
        Ok(match self {
            Self::ThisComputer { .. } => RelayMode::Disabled,
            Self::Internet { relays: Relays::Public, .. } => RelayMode::Default,
            Self::Internet { relays: Relays::Own(relays), .. } => {
                let relays = relays.iter().map(|url| url.parse::<RelayUrl>()).collect::<Result<Vec<_>, _>>();
                RelayMode::custom(relays.map_err(ReachError::new)?)
            }
        })
    }

    /// Everything that `endpoint` can be found by. It is connected to one of the relays, and that can be another one
    /// tomorrow, so whoever looks for it asks at all of them.
    pub fn place(&self, endpoint: &Endpoint) -> Place {
        let address = endpoint.addr();
        let mut relays: Vec<_> = address.relay_urls().map(ToString::to_string).collect();
        let others: Vec<RelayUrl> = self.relays().map(|mode| mode.relay_map().urls()).unwrap_or_default();
        for relay in others.iter().map(ToString::to_string) {
            if !relays.contains(&relay) {
                relays.push(relay);
            }
        }
        Place { endpoint: *address.id.as_bytes(), relays, addresses: address.ip_addrs().copied().collect() }
    }
}

/// Lets connections carry calls, next to everything else and without waiting for it.
pub fn with_calls(transport: QuicTransportConfigBuilder) -> QuicTransportConfigBuilder {
    transport
        .congestion_controller_factory(Arc::new(room::Rooms(Arc::new(CubicConfig::default()))))
        // Hardly anything waits here. If it does nevertheless, the oldest is of no use any more.
        .datagram_send_buffer_size(128 * 1024)
}

/// Opens an endpoint. `secret` is what others know it by, so it has to stay the same for them to find it again.
pub async fn bind(
    secret: &[u8; 32],
    reach: &Reach,
    protocol: &[u8],
    transport: QuicTransportConfig,
) -> Result<Endpoint, ReachError> {
    let (Reach::Internet { port, .. } | Reach::ThisComputer { port }) = *reach;
    for _ in 0..if port == 0 { 0 } else { TRIES } {
        match bind_to(port, secret, reach, protocol, transport.clone()).await {
            Ok(endpoint) => return Ok(endpoint),
            Err(error) => tracing::debug!(%error, port, "the port is not free"),
        }
        tokio::time::sleep(BETWEEN_TRIES).await;
    }
    // Something else uses the port. Any other works as well.
    bind_to(0, secret, reach, protocol, transport).await
}

async fn bind_to(
    port: u16,
    secret: &[u8; 32],
    reach: &Reach,
    protocol: &[u8],
    transport: QuicTransportConfig,
) -> Result<Endpoint, ReachError> {
    let builder = Endpoint::builder(Empty)
        .crypto_provider(cryptography())
        .secret_key(SecretKey::from_bytes(secret))
        .alpns(vec![protocol.to_vec()])
        .transport_config(transport)
        .clear_ip_transports()
        .relay_mode(reach.relays()?);
    let builder = match reach {
        Reach::ThisComputer { .. } => {
            builder.portmapper_config(PortmapperConfig::Disabled).bind_addr((Ipv4Addr::LOCALHOST, port))
        }
        Reach::Internet { .. } => {
            // Whoever runs a relay with a certificate of their own makes the computer trust that.
            let builder = builder.ca_tls_config(CaTlsConfig::system()).bind_addr((Ipv4Addr::UNSPECIFIED, port));
            // Not every home has IPv6.
            let if_possible = BindOpts::default().set_is_required(false);
            builder.and_then(|builder| builder.bind_addr_with_opts((Ipv6Addr::UNSPECIFIED, port), if_possible))
        }
    };
    builder.map_err(ReachError::new)?.bind().await.map_err(ReachError::new)
}

/// Prefers what is safe from quantum computers. The other kind is there for relays, which pass on nothing but what both
/// ends have sealed.
fn cryptography() -> Arc<CryptoProvider> {
    let kinds = vec![aws_lc_rs::kx_group::X25519MLKEM768, aws_lc_rs::kx_group::X25519];
    Arc::new(CryptoProvider { kx_groups: kinds, ..aws_lc_rs::default_provider() })
}

/// Where to call. Nothing if that is not a place on the internet.
pub fn address(place: &Place) -> Option<EndpointAddr> {
    let id = EndpointId::from_bytes(&place.endpoint).ok()?;
    let relays = place.relays.iter().filter_map(|url| url.parse::<RelayUrl>().ok()).map(TransportAddr::Relay);
    let addresses = place.addresses.iter().copied().map(TransportAddr::Ip);
    Some(EndpointAddr::from_parts(id, relays.take(MOST).chain(addresses.take(MOST))))
}

/// An address that stands for an endpoint, wherever it is, for what wants to tell callers apart by their address.
pub fn stand_in(endpoint: &[u8; 32]) -> SocketAddr {
    let mut ip = [0xfd; 16];
    ip[1..].copy_from_slice(&endpoint[..15]);
    (ip, 0).into()
}
