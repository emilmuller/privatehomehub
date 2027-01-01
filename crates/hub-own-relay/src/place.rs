//! Where on the internet this server is.

use std::net::{IpAddr, Ipv4Addr};

use anyhow::Context;
use tokio::net::UdpSocket;

/// Something far away. Nobody there hears about it, the system only says which way it would go.
const FAR: &str = "1.1.1.1:443";
/// Tells whoever asks where they come from, in a line of its own.
const MIRROR: &str = "https://1.1.1.1/cdn-cgi/trace";

/// The address that others reach this server by.
pub async fn public_address() -> anyhow::Result<String> {
    let socket = UdpSocket::bind("0.0.0.0:0").await?;
    socket.connect(FAR).await.context("This server isn't connected to the internet")?;
    if let IpAddr::V4(own) = socket.local_addr()?.ip()
        && is_public(own)
    {
        return Ok(own.to_string());
    }
    // Some providers give a server an address of their own network, and lead the public one to it.
    let seen = async { reqwest::get(MIRROR).await?.error_for_status()?.text().await };
    let seen = seen.await.context("Couldn't find the public IP address of this server. Specify it with --host")?;
    read(&seen).context("Couldn't find the public IP address of this server. Specify it with --host")
}

fn read(seen: &str) -> Option<String> {
    let address = seen.lines().find_map(|line| line.strip_prefix("ip="))?.trim();
    address.parse().ok().filter(|address| is_public(*address)).map(|address| address.to_string())
}

fn is_public(address: Ipv4Addr) -> bool {
    // Many homes share one address of their provider, and this is how that looks from inside.
    let is_shared = matches!(address.octets(), [100, 64..=127, ..]);
    !(address.is_private() || address.is_loopback() || address.is_link_local() || address.is_unspecified() || is_shared)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_address_that_others_can_reach_is_public() {
        let public = |address: &str| is_public(address.parse().unwrap());
        assert!(public("198.51.100.7") && public("100.128.0.1"));
        for own in ["10.0.0.4", "172.16.3.1", "192.168.1.2", "100.64.0.9", "169.254.1.1", "127.0.0.1", "0.0.0.0"] {
            assert!(!public(own), "{own}");
        }
        assert_eq!(read("fl=1\nip=198.51.100.7\nts=2\n").as_deref(), Some("198.51.100.7"));
        assert_eq!(read("ip=2001:db8::1\n"), None);
        assert_eq!(read("<html>"), None);
    }
}
