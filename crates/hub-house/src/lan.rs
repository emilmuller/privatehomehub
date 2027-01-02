//! The network at home, for devices with Wi-Fi or a cable. They say by themselves that they are there (DNS-SD over
//! multicast DNS), the way printers do. A border router of somebody else, such as a speaker, does it for the devices of a
//! Thread network.

use std::{
    collections::{BTreeMap, HashMap},
    future::pending,
    io,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, SocketAddrV6},
};

use hub_matter::{Datagram, Pace, Place, bridge::Service};
use mdns_sd::{ResolvedService, ScopedIp, ServiceDaemon, ServiceEvent, ServiceInfo};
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
    /// At this port, or at any other one if another program has it. A computer may have only one of the two kinds of
    /// addresses.
    pub async fn open(port: u16) -> io::Result<Self> {
        let open = async |address: IpAddr| match UdpSocket::bind((address, port)).await {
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

    /// Where it hears.
    pub fn port(&self) -> Option<u16> {
        Some(self.six.as_ref().or(self.four.as_ref())?.local_addr().ok()?.port())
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

/// Says in the network that the hub is there as a device, for as long as this exists.
pub(crate) struct Announcer {
    daemon: ServiceDaemon,
    port: u16,
    /// By their full names.
    said: BTreeMap<String, Service>,
}

impl Announcer {
    pub fn new(port: u16) -> Result<Self, mdns_sd::Error> {
        Ok(Self { daemon: ServiceDaemon::new()?, port, said: BTreeMap::new() })
    }

    /// From now on, this is everything.
    pub fn say(&mut self, services: &[Service]) {
        let mut before = std::mem::take(&mut self.said);
        for service in services {
            for (name, info) in self.infos(service) {
                if before.remove(&name).as_ref() != Some(service)
                    && let Err(error) = self.daemon.register(info)
                {
                    tracing::warn!(%error, "Other apps may not find the hub");
                }
                self.said.insert(name, service.clone());
            }
        }
        for name in before.keys() {
            let _ = self.daemon.unregister(name);
        }
    }

    /// Who looks for a device looks for what its code says of it, and each such way is a registration of its own here. They
    /// need names of their own for that, and a name only has to be one that nobody else has.
    fn infos(&self, service: &Service) -> Vec<(String, ServiceInfo)> {
        let host = format!("{}.local.", service.name.get(..16).unwrap_or(&service.name));
        let details: Vec<_> = service.details.iter().map(|(name, value)| (name.as_str(), value.as_str())).collect();
        let info = |number: usize, subtype: &str| {
            let kind = match subtype {
                "" => format!("{}.local.", service.kind),
                subtype => format!("{subtype}._sub.{}.local.", service.kind),
            };
            let name = match (number, service.name.split_at_checked(service.name.len().saturating_sub(1))) {
                (1.., Some((start, _))) if service.kind == WAITS => format!("{start}{number:X}"),
                _ => service.name.clone(),
            };
            let info = ServiceInfo::new(&kind, &name, &host, "", self.port, details.as_slice()).ok()?;
            Some((info.get_fullname().to_owned(), info.enable_addr_auto()))
        };
        // One with a home has only one of them, and there its name says everything.
        let subtypes = service.subtypes.iter().map(String::as_str);
        let all = subtypes.enumerate().filter_map(|(number, subtype)| info(number, subtype));
        let all: Vec<_> = all.take(15).collect();
        if all.is_empty() { info(0, "").into_iter().collect() } else { all }
    }
}

impl Drop for Announcer {
    fn drop(&mut self) {
        // Each goodbye goes out before it ends.
        for name in self.said.keys() {
            let _ = self.daemon.unregister(name);
        }
        let _ = self.daemon.shutdown();
    }
}

/// Reads the pace of a device from its details.
pub(crate) fn place_of(address: SocketAddr, details: &[String]) -> Place {
    Place { address, pace: Pace::read(details.iter().map(String::as_str)) }
}
