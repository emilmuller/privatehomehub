//! The network at home, for devices with Wi-Fi or a cable. They say by themselves that they are there (DNS-SD over
//! multicast DNS), the way printers do. A border router of somebody else, such as a speaker, does it for the devices of a
//! Thread network.

use std::{
    collections::HashMap,
    future::pending,
    io,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, SocketAddrV6},
};

use hub_matter::{Datagram, Pace, Place};
use mdns_sd::{ResolvedService, ScopedIp, ServiceDaemon, ServiceEvent};
use tokio::{net::UdpSocket, sync::watch};

use crate::house::{MATTER, Registered, WAITS};

/// More than any message of Matter.
const LONGEST: usize = 2048;

/// Where devices reach this home. After a restart, they go on sending there. If another program has it, any port does, and
/// then they learn the new one with the first message.
pub(crate) const OWN_PORT: u16 = 25540;

/// Messages to devices and from them.
pub(crate) struct Lan {
    six: Option<UdpSocket>,
    four: Option<UdpSocket>,
}

impl Lan {
    /// A computer may have only one of the two kinds of addresses.
    pub async fn open() -> io::Result<Self> {
        let open = async |address: IpAddr| match UdpSocket::bind((address, OWN_PORT)).await {
            Ok(socket) => Ok(socket),
            Err(_) => UdpSocket::bind((address, 0)).await,
        };
        let six = open(Ipv6Addr::UNSPECIFIED.into()).await;
        let four = open(Ipv4Addr::UNSPECIFIED.into()).await;
        match (six, four) {
            (Err(error), Err(_)) => Err(error),
            (six, four) => Ok(Self { six: six.ok(), four: four.ok() }),
        }
    }

    pub async fn send(&self, datagram: &Datagram) -> io::Result<()> {
        let socket = if datagram.address.is_ipv6() { &self.six } else { &self.four };
        let Some(socket) = socket else { return Err(io::ErrorKind::AddrNotAvailable.into()) };
        socket.send_to(&datagram.bytes, datagram.address).await.map(drop)
    }

    /// The next message from anybody. Never fails, because one device that is gone says nothing about the others.
    pub async fn receive(&self) -> Datagram {
        let hear = async |socket: &Option<UdpSocket>| {
            let Some(socket) = socket else { return pending().await };
            let mut bytes = vec![0; LONGEST];
            loop {
                // Windows says here that nobody has listened to an earlier message.
                if let Ok((length, address)) = socket.recv_from(&mut bytes).await {
                    bytes.truncate(length);
                    return Datagram { address, bytes };
                }
                tokio::task::yield_now().await;
            }
        };
        tokio::select! {
            datagram = hear(&self.six) => datagram,
            datagram = hear(&self.four) => datagram,
        }
    }
}

/// All Matter devices that say that they are there, for as long as somebody wants to know.
pub(crate) fn look_around() -> Result<watch::Receiver<Vec<Registered>>, mdns_sd::Error> {
    let daemon = ServiceDaemon::new()?;
    let browse = |kind: &str| daemon.browse(&format!("{kind}.local."));
    let (home, waiting) = (browse(MATTER)?, browse(WAITS)?);
    let (says, there) = watch::channel(Vec::new());
    tokio::spawn(async move {
        let mut found: HashMap<String, Registered> = HashMap::new();
        loop {
            let event = tokio::select! {
                event = home.recv_async() => event,
                event = waiting.recv_async() => event,
                () = says.closed() => break,
            };
            match event {
                Ok(ServiceEvent::ServiceResolved(service)) => {
                    let fresh = found.get(&service.fullname).map_or(0, |known| known.fresh) + 1;
                    let Some(one) = registered(&service, fresh) else { continue };
                    found.insert(service.fullname.clone(), one);
                }
                Ok(ServiceEvent::ServiceRemoved(_, name)) => match found.get_mut(&name) {
                    Some(known) => known.place = None,
                    None => continue,
                },
                Ok(_) => continue,
                Err(_) => break,
            }
            says.send_replace(found.values().cloned().collect());
        }
        let _ = daemon.shutdown();
    });
    Ok(there)
}

fn registered(service: &ResolvedService, fresh: u32) -> Option<Registered> {
    let address = service.addresses.iter().filter_map(|address| address_of(address, service.port)).min_by_key(worth)?;
    let details = service.txt_properties.iter().map(|one| format!("{}={}", one.key(), one.val_str())).collect();
    let is_waiting = service.ty_domain.starts_with(WAITS);
    Some(Registered::new(&service.fullname, is_waiting, details, Some(address), fresh))
}

fn address_of(address: &ScopedIp, port: u16) -> Option<SocketAddr> {
    match address {
        ScopedIp::V6(six) => {
            let ip = *six.addr();
            // An address that only works on one connection of this computer has to say on which.
            let scope = if ip.is_unicast_link_local() { six.scope_id().index } else { 0 };
            Some(SocketAddrV6::new(ip, port, 0, scope).into())
        }
        ScopedIp::V4(four) => Some((IpAddr::V4(*four.addr()), port).into()),
        _ => None,
    }
}

/// Every Matter device has IPv6. The address on the same connection never changes, and works without a router.
fn worth(address: &SocketAddr) -> u8 {
    match address.ip() {
        IpAddr::V6(ip) if ip.is_unicast_link_local() => 0,
        IpAddr::V6(ip) if ip.is_unique_local() => 1,
        IpAddr::V6(_) => 2,
        IpAddr::V4(_) => 3,
    }
}

/// Reads the pace of a device from its details.
pub(crate) fn place_of(address: SocketAddr, details: &[String]) -> Place {
    Place { address, pace: Pace::read(details.iter().map(String::as_str)) }
}
