//! Who is at home, and who comes from the internet.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// Devices on the same network, or connected with a VPN such as WireGuard or Tailscale.
pub fn is_at_home(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(ip) => ip.is_loopback() || ip.is_private() || ip.is_link_local() || is_shared(ip),
        IpAddr::V6(ip) => ip.is_loopback() || ip.is_unique_local() || ip.is_unicast_link_local() || is_beside_us(ip),
    }
}

/// Whether others on the internet can get to this address, as far as the address itself tells.
pub fn is_public(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(ip) => {
            let is_special = ip.is_loopback() || ip.is_private() || ip.is_link_local() || is_shared(ip);
            !(is_special || ip.is_unspecified() || ip.is_broadcast() || ip.is_multicast() || ip.octets()[0] == 0)
        }
        IpAddr::V6(ip) => ip.segments()[0] & 0xe000 == 0x2000,
    }
}

/// Providers give these to homes that have no address of their own on the internet. Tailscale uses them as well.
fn is_shared(ip: Ipv4Addr) -> bool {
    let [first, second, ..] = ip.octets();
    first == 100 && second & 0b1100_0000 == 64
}

/// All devices at home have public addresses with IPv6, and those begin with the same 64 bits.
fn is_beside_us(ip: Ipv6Addr) -> bool {
    let network = |ip: Ipv6Addr| ip.to_bits() >> 64;
    all().iter().any(|own| matches!(own, IpAddr::V6(own) if network(*own) == network(ip)))
}

fn all() -> Vec<IpAddr> {
    if_addrs::get_if_addrs().unwrap_or_default().iter().map(|interface| interface.ip()).collect()
}

/// Where this computer is on the network at home, best guess first.
pub fn here() -> Vec<Ipv4Addr> {
    let mut all: Vec<_> = all()
        .into_iter()
        .filter_map(|ip| match ip {
            IpAddr::V4(ip) if ip.is_private() => Some(ip),
            _ => None,
        })
        .collect();
    // The way to the internet goes through the network at home. The others are mostly those of virtual computers.
    let main = towards_the_internet();
    all.sort_by_key(|ip| (Some(*ip) != main, ip.octets()[0] != 192));
    all.dedup();
    all
}

/// Nothing is sent for this.
fn towards_the_internet() -> Option<Ipv4Addr> {
    let socket = std::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    socket.connect((Ipv4Addr::new(1, 1, 1, 1), 443)).ok()?;
    match socket.local_addr().ok()?.ip() {
        IpAddr::V4(ip) => Some(ip),
        IpAddr::V6(_) => None,
    }
}

/// The router at home.
pub fn gateway() -> Option<IpAddr> {
    let gateway = netdev::get_default_gateway().ok()?;
    gateway.ipv4.first().map(|ip| IpAddr::V4(*ip))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_vpn_is_like_home_and_the_internet_is_not() {
        let of = |ip: &str| {
            let ip = ip.parse().unwrap();
            (is_at_home(ip), is_public(ip))
        };
        for home in [
            "192.168.1.7",
            "10.8.0.2",
            "172.20.1.1",
            "100.101.102.103",
            "127.0.0.1",
            "169.254.3.4",
            "fd7a::1",
            "fe80::1",
        ] {
            assert_eq!(of(home), (true, false), "{home}");
        }
        for elsewhere in ["203.0.113.9", "172.32.0.1", "100.128.0.1", "::ffff:8.8.8.8", "2001:db8::1"] {
            assert_eq!(of(elsewhere), (false, true), "{elsewhere}");
        }
        assert_eq!(of("0.0.0.0"), (false, false));
    }
}
