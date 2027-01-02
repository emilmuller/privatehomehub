//! Adding a new device to the hub's own smart home, with the code that is printed on it.
//!
//! The device isn't in any network yet, so somebody near it has to talk with it over Bluetooth. That is the app of whoever
//! adds it: it only carries packets there and back ([`Air`]), and can't read them.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// The topic that says that something about [`Adding`] is new.
pub const ADDING: &str = "house_adding";

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct AddDevice {
    /// What the QR code says, or the digits that are printed next to it.
    pub code: String,
    /// For a device that uses Wi-Fi. The smart home remembers it for the next ones.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wifi: Option<Wifi>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Wifi {
    pub name: String,
    pub password: String,
}

impl std::fmt::Debug for AddDevice {
    /// Without what is secret, so that it doesn't end up in a log.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AddDevice").finish_non_exhaustive()
    }
}

impl std::fmt::Debug for Wifi {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Wifi").field("name", &self.name).finish_non_exhaustive()
    }
}

/// A device that is being added, or that was the last one.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Adding {
    pub id: Uuid,
    pub stage: Stage,
    /// Who made it and what it calls itself, as soon as it has said so.
    pub maker: Option<String>,
    pub name: Option<String>,
    /// The network that it is brought into.
    pub network: Option<String>,
    /// Why it wasn't added, in words for people.
    pub problem: Option<String>,
    /// It goes on when somebody has given the name and the password of the Wi-Fi network.
    pub needs_wifi: bool,
    /// The new device, once it is added: the same as [`inside`](super::DeviceDetails::inside) in its details.
    pub device: Option<Uuid>,
    /// It was here before, for example before somebody reset it. So it has its name, its room, its history and its
    /// automations again.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub was_here: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    /// Nobody has found it yet, over Bluetooth or in the network.
    #[default]
    Looks,
    /// The device and the home prove to each other that they know the code.
    Greets,
    /// It gets the keys of the home.
    Joins,
    /// It is on its way into the network.
    Connects,
    /// It is in there, and has to answer.
    Appears,
    Added,
    Failed,
    #[serde(other)]
    Other,
}

impl Stage {
    pub fn is_over(self) -> bool {
        matches!(self, Self::Added | Self::Failed)
    }
}

/// What the app hears over Bluetooth, for the smart home. In the order in which it was.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "heard", rename_all = "snake_case")]
pub enum AirHeard {
    /// A device says that it waits to be added. Its address only means something to this app.
    Found {
        address: String,
        /// What it says about itself in the name of Matter, in Base64.
        about: String,
        /// How strong it is heard, in dBm.
        #[serde(default)]
        strength: Option<i16>,
    },
    /// It is connected.
    Connected {
        /// How long a packet can be at most, if that is known.
        #[serde(default)]
        most: Option<u16>,
    },
    /// The last packet has arrived there.
    Sent,
    /// A packet from the device, in Base64.
    Packet { packet: String },
    /// The connection is lost, or didn't come about.
    Lost {
        #[serde(default)]
        problem: String,
    },
    /// This app has no Bluetooth, or it's off.
    Deaf {
        #[serde(default)]
        problem: String,
    },
    #[serde(other)]
    Other,
}

/// What the smart home wants the app to do over Bluetooth.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum AirTask {
    /// Listen for devices that wait to be added.
    Listen,
    Connect {
        address: String,
    },
    /// Send a packet to the device, in Base64.
    Send {
        packet: String,
    },
    /// Nothing more to do.
    End,
    #[serde(other)]
    Other,
}

/// Its tasks with numbers, so that none gets lost when an answer does.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AirTasks {
    /// The number of the first one.
    pub first: u64,
    pub tasks: Vec<AirTask>,
}

/// What was heard, with numbers, so that nothing counts twice when it has to be sent again.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AirReport {
    /// The number of the first one. The very first has 0.
    pub first: u64,
    pub heard: Vec<AirHeard>,
}

/// Which tasks an app wants: those from this number on. The ones before are done.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AskAir {
    #[serde(default)]
    pub from: u64,
}

/// A code with which another app, such as that of a phone, can add a device as well.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Invitation {
    /// What the QR code says.
    pub qr: String,
    /// For whoever can't scan it.
    pub digits: String,
    pub until: jiff::Timestamp,
}

impl std::fmt::Debug for Invitation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Invitation").field("until", &self.until).finish_non_exhaustive()
    }
}

/// How a device was removed.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Removed {
    /// It couldn't be told, so it still thinks that it belongs here. Somebody has to reset it before it can be added again.
    pub needs_reset: bool,
}
