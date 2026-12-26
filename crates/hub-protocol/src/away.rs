use std::net::SocketAddr;

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use crate::{Bytes, known::all_known};

/// Said when devices find their way to the hub another way than before, or not any more.
pub const AWAY: &str = "away";

/// Where to find a hub from anywhere. Nothing here has to be true: only the hub with the right key is let in.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Place {
    /// What the network layer calls the hub.
    #[serde(rename = "e", with = "bytes32")]
    pub endpoint: [u8; 32],
    /// Relays it stays connected to. They pass on sealed packets until both ends have found a direct way.
    #[serde(rename = "r", default)]
    pub relays: Vec<String>,
    /// Its own addresses, at home and as the internet sees them.
    #[serde(rename = "a", default, deserialize_with = "all_known")]
    pub addresses: Vec<SocketAddr>,
}

/// A device says what the network layer will call it when it is not at home.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewWay {
    pub device: Bytes,
}

/// How a device finds the hub when it is not at home. Nothing if the owner does not want that.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WayHome {
    pub place: Option<Place>,
}

/// Who gets to the hub from everywhere. Only administrators decide that.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FromAnywhere {
    /// Devices that were at home before, and people with an invitation.
    pub on: bool,
    /// People of the home with any browser. The hub serves a page for them, and that is another way in.
    #[serde(default)]
    pub browsers: bool,
}

/// What everybody in the home hears about it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteAccess {
    #[serde(flatten)]
    pub who: FromAnywhere,
    /// Whether the hub has the app for browsers. One that somebody built may be without.
    #[serde(default)]
    pub has_page: bool,
    /// Where the hub serves the app for browsers. None if nothing leads there from the internet yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<String>,
    #[serde(default)]
    pub relay: RelayInUse,
}

/// Where devices and homes find each other that are behind different routers. If there is no direct way between them, it
/// also passes on what they say, which it cannot open.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RelayInUse {
    /// The address of the one that the owner runs. None for the public ones. Whoever knows it can use it.
    pub address: Option<String>,
    /// Since when the own one does not respond.
    #[serde(default)]
    pub silent_since: Option<Timestamp>,
    /// Somebody chose it with an option of the server, and it can only be changed there.
    #[serde(default)]
    pub is_fixed: bool,
}

impl RelayInUse {
    /// The computer that it runs on, without the secret at the end of the address.
    pub fn host(&self) -> Option<&str> {
        let address = self.address.as_deref()?;
        address.split_once("://").map_or(address, |(_, rest)| rest).split('/').next()
    }
}

/// Which relay to use from now on.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChooseRelay {
    /// None for the public ones. For one that was made with [`NewRelay`], the address of its server is enough.
    pub address: Option<String>,
}

/// How to set up a relay for this home.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewRelay {
    /// What an administrator runs on a Linux server.
    pub command: String,
    /// Whether the command also downloads the relay. Otherwise somebody has to build it and copy it to the server.
    pub downloads: bool,
}

impl RemoteAccess {
    /// Where people sign in with a browser now, the way they type it.
    pub fn page_to_type(&self) -> Option<&str> {
        let page = self.page.as_deref().filter(|_| self.who.browsers)?;
        Some(page.trim_start_matches("https://").trim_end_matches('/'))
    }
}

mod bytes32 {
    use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error};

    use crate::Bytes;

    pub fn serialize<S: Serializer>(bytes: &[u8; 32], to: S) -> Result<S::Ok, S::Error> {
        Bytes(bytes.to_vec()).serialize(to)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<[u8; 32], D::Error> {
        Bytes::deserialize(from)?.0.try_into().map_err(|_| D::Error::custom("this has to be 32 bytes"))
    }
}
