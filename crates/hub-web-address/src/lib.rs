//! The address that leads to the hub from the internet.
//!
//! Everything that is not one of our own apps needs one: a browser on a borrowed computer, somebody who joins a meeting
//! with a link, an app that somebody else made. Our apps find the hub without it (`hub-away`).
//!
//! - [`WebAddress`] is the address, for every part of the hub that wants to know it.
//! - [`Funnel`] makes one with Tailscale, without anything that a person has to install. Its other half is `helper/`, a
//!   small program in Go, because Tailscale is.
//! - Visitors can come straight to the hub as well (`hub-entrance`), and somebody with a domain can lead one of its names
//!   to the hub with whatever they like, such as a tunnel of Cloudflare or a reverse proxy.
//! - [`AtHome`] is where browsers on the same network find it, which needs none of this.

mod funnel;

use std::{
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
    sync::{
        Arc,
        atomic::{AtomicU16, Ordering::Relaxed},
    },
};

use tokio::sync::watch;

pub use funnel::{Funnel, FunnelState, name_for};

/// The address of this home on the internet, such as `https://home.example.ts.net`. Cheap to clone, and all clones are the
/// same one.
#[derive(Clone, Default)]
pub struct WebAddress(Arc<watch::Sender<Option<String>>>);

impl WebAddress {
    pub fn now(&self) -> Option<String> {
        self.0.borrow().clone()
    }

    pub fn set(&self, address: Option<String>) {
        self.0.send_if_modified(|now| {
            let is_new = *now != address;
            *now = address;
            is_new
        });
    }

    pub fn follow(&self) -> watch::Receiver<Option<String>> {
        self.0.subscribe()
    }

    /// The address of something that the hub offers there, such as `/meet/`.
    pub fn of(&self, path: &str) -> Option<String> {
        self.0.borrow().as_ref().map(|address| format!("{address}{path}"))
    }
}

/// Where browsers on the network at home find the hub, while it answers them. Cheap to clone, and all clones are the same
/// one.
#[derive(Clone, Default)]
pub struct AtHome(Arc<Here>);

#[derive(Default)]
struct Here {
    names: Vec<String>,
    /// 0 while it doesn't.
    port: AtomicU16,
}

impl AtHome {
    /// What the computer with the hub is called at home, such as `homehub-1a2b3c4d.local`.
    pub fn new(names: Vec<String>) -> Self {
        Self(Arc::new(Here { names, port: AtomicU16::new(0) }))
    }

    pub fn names(&self) -> &[String] {
        &self.0.names
    }

    pub fn port(&self) -> Option<u16> {
        Some(self.0.port.load(Relaxed)).filter(|port| *port != 0)
    }

    pub fn set(&self, port: Option<u16>) {
        self.0.port.store(port.unwrap_or_default(), Relaxed);
    }

    /// The address that a browser used to get to this host, such as `192.168.1.7:7447`. Nothing if it can't be the hub.
    /// Somebody could make a name of their own lead to a device at home, but none of these and no address.
    pub fn reached(&self, host: &str) -> Option<String> {
        let (name, port) = host.rsplit_once(':')?;
        if port.parse().ok() != self.port() || self.port().is_none() {
            return None;
        }
        let in_brackets = || name.strip_prefix('[')?.strip_suffix(']')?.parse::<Ipv6Addr>().ok().map(IpAddr::V6);
        let is_address = name.parse::<Ipv4Addr>().ok().map(IpAddr::V4).or_else(in_brackets).is_some();
        let is_ours = is_address || self.0.names.iter().any(|own| own.eq_ignore_ascii_case(name));
        is_ours.then(|| format!("https://{}", host.to_ascii_lowercase()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn at_home_only_its_own_names_lead_to_the_hub() {
        let at_home = AtHome::new(vec!["homehub-1a2b3c4d.local".into()]);
        assert_eq!(at_home.reached("192.168.1.7:7447"), None);
        at_home.set(Some(7447));
        assert_eq!(at_home.reached("192.168.1.7:7447").unwrap(), "https://192.168.1.7:7447");
        assert_eq!(at_home.reached("HomeHub-1a2b3c4d.local:7447").unwrap(), "https://homehub-1a2b3c4d.local:7447");
        assert!(at_home.reached("[fd7a::1]:7447").is_some());
        for wrong in ["192.168.1.7", "192.168.1.7:7443", "evil.example:7447", "192.168.1.7.evil.example:7447", ":7447"]
        {
            assert_eq!(at_home.reached(wrong), None, "{wrong}");
        }
    }
}
