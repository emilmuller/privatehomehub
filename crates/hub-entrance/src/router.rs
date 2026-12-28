//! The router at home. It lets nobody in from the internet by itself. Many can be asked to (UPnP), and in the others
//! somebody has to set it up once.

use std::{
    net::{IpAddr, Ipv4Addr, SocketAddr},
    time::Duration,
};

use igd_next::{
    AddPortError,
    PortMappingProtocol::TCP,
    SearchOptions,
    aio::{Gateway, tokio::Tokio},
};
use tokio::net::UdpSocket;

/// Where browsers go by themselves, and whoever makes certificates.
pub const WEB: u16 = 443;

const NAME: &str = "Private Home Hub";
/// Ask again before this is over. A router forgets the hub if it is gone for good.
const LASTS: u32 = 60 * 60;
const PATIENCE: Duration = Duration::from_secs(4);

/// What the router says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Router {
    pub ip: IpAddr,
    /// What it takes for its address on the internet. That is wrong if there is another router behind it.
    pub public: Option<IpAddr>,
    /// Where this computer is for it.
    pub here: IpAddr,
    pub forwards: Result<(), Refusal>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    #[error("Your router already forwards port 443 to another device.")]
    Taken,
    #[error("{0}")]
    Other(String),
}

/// Asks the router to send everybody who comes to port [`WEB`] to this port of the hub. None if it can't be asked.
pub async fn forward(port: u16) -> Option<Router> {
    let (gateway, here) = find().await?;
    let public = gateway.get_external_ip().await;
    let public = public.inspect_err(|error| tracing::debug!(%error, "the router doesn't know its own address")).ok();
    Some(Router { ip: gateway.addr.ip(), public, here, forwards: ask(&gateway, SocketAddr::new(here, port)).await })
}

/// Nobody comes from the internet anymore. Only takes back what leads to the hub.
pub async fn close(port: u16) {
    let Some((gateway, here)) = find().await else { return };
    let leads_here = async {
        for index in 0..200 {
            let entry = gateway.get_generic_port_mapping_entry(index).await.ok()?;
            if entry.external_port == WEB && entry.protocol == TCP {
                return Some(entry.internal_client == here.to_string() && entry.internal_port == port);
            }
        }
        None
    };
    if leads_here.await == Some(true)
        && let Err(error) = gateway.remove_port(TCP, WEB).await
    {
        tracing::debug!(%error, "the router still sends visitors to the hub");
    }
}

async fn ask(gateway: &Gateway<Tokio>, to: SocketAddr) -> Result<(), Refusal> {
    let add = async |lasts| gateway.add_port(TCP, WEB, to, lasts, NAME).await;
    let mut added = add(LASTS).await;
    if let Err(AddPortError::OnlyPermanentLeasesSupported) = added {
        added = add(0).await;
    }
    added.map_err(|error| match error {
        AddPortError::PortInUse => Refusal::Taken,
        error => Refusal::Other(error.to_string()),
    })
}

/// The first one that answers, and where this computer is for it. Computers can be on several networks, most of them
/// for virtual ones.
async fn find() -> Option<(Gateway<Tokio>, IpAddr)> {
    for ip in crate::here().into_iter().take(3) {
        let mut options = SearchOptions::default();
        (options.bind_addr, options.timeout) = (SocketAddr::new(ip.into(), 0), Some(PATIENCE));
        match igd_next::aio::tokio::search_gateway(options).await {
            Ok(gateway) => {
                let here = towards(gateway.addr).await.unwrap_or(ip.into());
                return Some((gateway, here));
            }
            Err(error) => tracing::debug!(%error, %ip, "no router answers"),
        }
    }
    None
}

async fn towards(router: SocketAddr) -> Option<IpAddr> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).await.ok()?;
    socket.connect(router).await.ok()?;
    Some(socket.local_addr().ok()?.ip())
}
