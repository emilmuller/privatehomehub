use std::sync::Arc;

use hub_protocol::Place;
use hub_reach::Flow;

#[cfg(not(target_family = "wasm"))]
use crate::local::Local;
use crate::{PROTOCOL, Result, SIGN_IN, line::Line};

/// The device's end. Other programs get to the hub through an address on this device. A page has none, and asks for a
/// stream.
pub struct Way {
    line: Arc<Line>,
    #[cfg(not(target_family = "wasm"))]
    local: Local,
}

impl Way {
    /// Goes to the hub. `secret` is the one of this device, and the hub has to know the public half.
    pub async fn open(secret: &[u8; 32], place: Place) -> Result<Self> {
        Self::with(secret, place, PROTOCOL).await
    }

    /// Goes to a hub that does not know this device, to sign in there. That is all it can do on this way.
    pub async fn to_sign_in(secret: &[u8; 32], place: Place) -> Result<Self> {
        Self::with(secret, place, SIGN_IN).await
    }

    async fn with(secret: &[u8; 32], place: Place, protocol: &'static [u8]) -> Result<Self> {
        let line = Arc::new(Line::open(secret, place, protocol).await?);
        Ok(Self {
            #[cfg(not(target_family = "wasm"))]
            local: Local::open(line.clone()).await?,
            line,
        })
    }

    /// Where to call instead of the hub.
    #[cfg(not(target_family = "wasm"))]
    pub fn address(&self) -> std::net::SocketAddr {
        self.local.address
    }

    /// Bytes to the hub and back.
    #[cfg(target_family = "wasm")]
    pub async fn stream(&self) -> Result<crate::Stream> {
        self.line.stream().await.map(|(_, stream)| stream)
    }

    /// The hub did not say a word, so it is not at the other end any more. The next stream looks for it again.
    #[cfg(target_family = "wasm")]
    pub fn hang_up(&self) {
        self.line.now().as_ref().map(crate::line::hang_up);
    }

    /// The hub can be found here from now on.
    pub fn leads_to(&self, place: Place) {
        self.line.leads_to(place);
    }

    /// Packets that may get lost, to the hub and back. The hub opens the same number, see [`crate::Visit`]. The way
    /// stays open for as long as somebody has the flow.
    pub fn flow(self: &Arc<Self>, number: u64) -> Flow {
        let way = self.clone();
        // While the connection is made anew, packets get lost.
        self.line.flow(number, move || way.line.now())
    }

    /// Makes sure that the hub is still at the other end.
    pub async fn check(&self) -> Result<()> {
        self.line.connection().await.map(drop)
    }
}
