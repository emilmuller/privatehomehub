use std::net::{IpAddr, Ipv4Addr, SocketAddr};

/// Where apps can try to reach this hub, best first. Wrong guesses do no harm: apps try all of them and only accept
/// the one that proves to be this hub.
pub fn addresses(configured: &[String], listen: SocketAddr) -> Vec<String> {
    let port = listen.port();
    let mut addresses = configured.to_vec();
    if listen.ip().is_unspecified() {
        let mut networks: Vec<Ipv4Addr> = if_addrs::get_if_addrs()
            .unwrap_or_default()
            .iter()
            .filter_map(|interface| match interface.ip() {
                IpAddr::V4(ip) if !ip.is_loopback() && !ip.is_link_local() => Some(ip),
                _ => None,
            })
            .collect();
        // Home networks are nearly always 192.168. The other private ranges are mostly virtual networks.
        networks.sort_by_key(|ip| ip.octets()[0] != 192);
        addresses.extend(networks.iter().map(|ip| format!("{ip}:{port}")));
        if let Ok(name) = gethostname::gethostname().into_string() {
            addresses.push(format!("{name}:{port}"));
        }
        addresses.push(format!("127.0.0.1:{port}"));
    } else {
        addresses.push(listen.to_string());
    }
    addresses.dedup();
    addresses
}
