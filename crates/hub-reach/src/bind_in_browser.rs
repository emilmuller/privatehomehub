use iroh::{Endpoint, endpoint::QuicTransportConfig};

use crate::{Reach, ReachError, builder};

/// Opens an endpoint. A page can only talk to servers, so everything goes through a relay.
pub async fn bind(
    secret: &[u8; 32],
    reach: &Reach,
    protocol: &[u8],
    transport: QuicTransportConfig,
) -> Result<Endpoint, ReachError> {
    builder(secret, reach, protocol, transport)?.bind().await.map_err(ReachError::new)
}
