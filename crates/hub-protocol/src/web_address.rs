//! The address that leads to the hub from the internet, for everything that is not one of our own apps: a browser, a guest
//! of a meeting, an app that somebody else made.

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

/// Where the address comes from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AddressFrom {
    /// Visitors come straight to the hub, with nobody in between. `host` is a domain that leads to the home, such as
    /// `home.example.com`, or an address that somebody typed. None for the one that the home has on the internet at the
    /// moment, such as `203.0.113.5`.
    Direct {
        #[serde(default)]
        host: Option<String>,
    },
    /// Tailscale Funnel leads it to the hub. `name` is what the hub is called there, the first part of the address.
    Tailscale { name: String },
    /// Somebody leads an address of their own to the hub, such as `https://home.example.com`.
    Own { address: String },
}

/// What an administrator sees who sets it up.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebAddressSetup {
    /// None if nobody has set one up, or if the hub was started with one.
    #[serde(default)]
    pub from: Option<AddressFrom>,
    #[serde(default)]
    pub address: Option<String>,
    #[serde(default)]
    pub state: AddressState,
    /// When somebody has to sign in to Tailscale again.
    #[serde(default)]
    pub expires: Option<Timestamp>,
    /// Whether this hub can use Tailscale without anybody installing it.
    #[serde(default)]
    pub has_tailscale: bool,
    /// Where the hub listens on its own computer, for something there that leads an address to it.
    #[serde(default)]
    pub listens_at: String,
    /// Where it listens for something on another device at home, with a certificate that it made itself, best guess
    /// first. The hub doesn't always do that, but as soon as there is an address of somebody's own.
    #[serde(default)]
    pub listens_at_home: Vec<String>,
    /// Which address the home has on the internet, as far as the hub knows.
    #[serde(default)]
    pub public: Option<String>,
}

/// How far it is.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum AddressState {
    #[default]
    Off,
    Starting,
    /// Somebody has to sign in to Tailscale on this page.
    SignIn {
        url: String,
    },
    /// Somebody has to approve the hub as a device of their Tailscale network.
    Approve {
        url: String,
    },
    /// Somebody has to turn Funnel on for their Tailscale network.
    Allow {
        url: String,
    },
    /// There is an address, and nobody gets to the hub with it yet.
    Checking,
    Works,
    /// Nobody gets to the hub with the address. `leads_elsewhere` if another server answers there.
    Fails {
        leads_elsewhere: bool,
    },
    /// The router at home doesn't let visitors through. It has to forward TCP port 443 to this port and address. `said`
    /// is what whoever looked from the internet saw, or why the router doesn't do it by itself.
    Forward {
        to: String,
        port: u16,
        #[serde(default)]
        said: Option<String>,
    },
    /// The router lets visitors through, and the firewall of the hub's computer keeps them out. Somebody has to allow them
    /// there, which only an administrator of that computer can.
    Firewall,
    /// The domain has to lead to this address, and doesn't yet.
    Point {
        #[serde(default)]
        to: Option<String>,
    },
    /// The hub can't find out which address the home has on the internet.
    NoPublicAddress,
    /// The router has no address of its own on the internet, so nobody can come straight to the home. The provider shares
    /// one between several homes, or there is another router behind it.
    SharedAddress,
    /// The hub can't use Tailscale at the moment, or can't answer browsers itself.
    Broken {
        error: String,
    },
    /// Something that only newer hubs know.
    #[serde(other)]
    Unknown,
}

/// Uses another address from now on, or none.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChooseAddress {
    pub from: Option<AddressFrom>,
}
