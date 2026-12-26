use std::{
    net::{Ipv4Addr, Ipv6Addr},
    time::Duration,
};

use iroh::{
    Endpoint,
    endpoint::{BindOpts, PortmapperConfig, QuicTransportConfig},
    tls::CaTlsConfig,
};

use crate::{Reach, ReachError, builder};

/// An endpoint that was closed a moment ago lets go of its port only when everything that used it is done.
const TRIES: usize = 6;
const BETWEEN_TRIES: Duration = Duration::from_millis(50);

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
    let builder = builder(secret, reach, protocol, transport)?.clear_ip_transports();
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
