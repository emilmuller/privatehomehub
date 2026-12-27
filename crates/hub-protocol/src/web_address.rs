//! The address that leads to the hub from the internet, for everything that is not one of our own apps: a browser, a guest
//! of a meeting, an app that somebody else made.

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

/// Where the address comes from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AddressFrom {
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
    /// Where the hub listens on its own computer, which is what an address of somebody's own has to lead to.
    #[serde(default)]
    pub listens_at: String,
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
    /// The hub cannot use Tailscale at the moment.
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
