//! Keeps requests to addresses that somebody else came up with on the public internet.
//!
//! The hub stands inside the home network. Without the checks here, it could be tricked into opening the pages of the
//! router or of other devices at home. A caller uses both: [`only_public_internet`] for names, and [`check_public`]
//! before every request, also after a redirect.

use std::{
    fmt,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    sync::Arc,
};

use reqwest::{
    ClientBuilder, Url,
    dns::{Addrs, Name, Resolve, Resolving},
};

/// Names that lead to a device at home are not found.
pub fn only_public_internet(client: ClientBuilder) -> ClientBuilder {
    // A proxy would look up names itself, and its answers could not be checked.
    client.dns_resolver(Arc::new(PublicOnly)).no_proxy()
}

/// Addresses that are numbers are never looked up, so the resolver does not see them.
pub fn check_public(url: &Url) -> Result<(), NotPublic> {
    let host = url.host_str().unwrap_or_default().trim_matches(['[', ']']);
    match host.parse::<IpAddr>() {
        Ok(ip) if !is_public(ip) => Err(NotPublic),
        _ => Ok(()),
    }
}

#[derive(Debug)]
pub struct NotPublic;

impl fmt::Display for NotPublic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Only pages on the public internet can be opened, not devices at home")
    }
}

impl std::error::Error for NotPublic {}

/// Looks up where a name leads, and leaves out everything at home. For whoever opens connections without `reqwest`.
pub async fn find_public(host: &str, port: u16) -> std::io::Result<Vec<SocketAddr>> {
    let found = tokio::net::lookup_host((host, port)).await?;
    let public: Vec<_> = found.filter(|address| is_public(address.ip())).collect();
    if public.is_empty() { Err(std::io::Error::other(NotPublic)) } else { Ok(public) }
}

struct PublicOnly;

impl Resolve for PublicOnly {
    fn resolve(&self, name: Name) -> Resolving {
        Box::pin(async move {
            let public = find_public(name.as_str(), 0).await?;
            Ok(Box::new(public.into_iter()) as Addrs)
        })
    }
}

fn is_public(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(ip) => is_public_v4(ip),
        IpAddr::V6(ip) => is_public_v6(ip),
    }
}

fn is_public_v4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    !(ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_multicast()
        || ip.is_documentation()
        || a == 0
        || a >= 240
        || (a == 100 && (64..128).contains(&b)) // Shared by providers, and by Tailscale.
        || (a == 192 && b == 0 && c == 0)
        || (a == 198 && (18..20).contains(&b)))
}

fn is_public_v6(ip: Ipv6Addr) -> bool {
    let [a, b, c, ..] = ip.segments();
    // Everything public starts with 2 or 3. Some of it only wraps an IPv4 address, which could be one at home.
    let wrapped = match (a, b) {
        (0x2002, _) => Some(Ipv4Addr::from((u32::from(b) << 16) | u32::from(c))),
        (0x2001, 0) => return false,
        _ => None,
    };
    (0x2000..0x4000).contains(&a) && !(a == 0x2001 && b == 0xdb8) && wrapped.is_none_or(is_public_v4)
}

#[cfg(test)]
mod tests {
    use super::is_public;

    #[test]
    fn addresses_at_home_are_not_public() {
        assert!(is_public("93.184.216.34".parse().unwrap()) && is_public("2606:4700::1111".parse().unwrap()));
        assert!(!is_public("fd7a:115c::1".parse().unwrap()) && !is_public("2002:c0a8:0101::1".parse().unwrap()));
    }
}
