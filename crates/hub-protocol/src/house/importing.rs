//! Moving a home from another system to the hub, with a backup of that one.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{DeviceKind, SetRoomHeating};

/// The topic that says when an old automation was added, set up or dismissed.
pub const OLD_AUTOMATIONS: &str = "house_old_automations";

/// What there is in a backup. Everything new here has to be optional, because the smart home can be of another version.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct InBackup {
    /// The names of the Matter devices, without those that are here already.
    pub devices: Vec<String>,
    /// How many of them are here already, because somebody has imported them before.
    #[serde(skip_serializing_if = "is_zero")]
    pub here: usize,
    /// The names of the rooms that they are in.
    pub rooms: Vec<String>,
    /// The Thread network that some of them are in.
    pub has_network: bool,
    /// What the devices said in the past.
    pub has_history: bool,
    pub automations: Vec<OldAutomation>,
    /// Without those that are here already.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub appliances: Vec<OldAppliance>,
    pub others: Vec<OtherSystem>,
    /// Why the devices can't be imported here, in words for people. The rest still can.
    pub problem: Option<String>,
}

fn is_zero(count: &usize) -> bool {
    *count == 0
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OldKind {
    #[default]
    Automation,
    Script,
    Scene,
    /// A thermostat that isn't a device: it turns a heater on and off.
    Thermostat,
    #[serde(other)]
    Other,
}

/// Something that the other system did automatically. The assistant writes it anew.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OldAutomation {
    /// What it has in the backup, so that a second import finds it again.
    pub key: String,
    pub name: String,
    pub kind: OldKind,
    pub is_on: bool,
    /// In the language of the other system.
    pub code: String,
    /// What the names in the code are.
    pub means: Vec<Meaning>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Meaning {
    /// Such as `light.sofa`.
    pub name: String,
    pub what: String,
    /// The part of a device that it is here, by the key that it has in the smart home.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub part: Option<String>,
    /// The same for something that is made of several, such as a lamp with three bulbs.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub parts: Vec<String>,
}

/// A lamp or something else that isn't smart itself, which the other system showed instead of its plug or its bulbs. It
/// becomes an appliance here, see [`NewAppliance`](super::NewAppliance).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OldAppliance {
    /// What it has in the backup, so that a second import finds it again.
    pub key: String,
    pub name: String,
    pub kind: DeviceKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub what: Option<String>,
    /// The name of its room, if it isn't simply where its parts are.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub room: Option<String>,
    /// What controls it. `what` is what people call each.
    pub parts: Vec<Meaning>,
    /// Whether it surely is one thing. Otherwise it can also be all the lamps of a room, which only people know.
    pub is_sure: bool,
}

impl OldAppliance {
    /// Whether something controls both of them, so that only one can be taken over.
    pub fn shares_with(&self, other: &Self) -> bool {
        self.parts.iter().any(|part| other.parts.iter().any(|one| one.name == part.name))
    }
}

/// What the other system was connected with besides Matter.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OtherSystem {
    /// What the other system calls it, such as `melcloud`.
    pub key: String,
    pub name: String,
    pub devices: usize,
    pub link: Link,
}

/// How the hub connects with something that the other system was connected with.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "is", rename_all = "snake_case")]
pub enum Link {
    /// Not at all yet.
    #[default]
    Unknown,
    /// With a plugin that somebody adds, and then they sign in.
    Plugin,
    /// With a plugin that comes along, because the backup has what it needs to be signed in.
    SignIn,
    Connected,
    /// The plugin came along but can't connect, for this reason in words for people.
    Failed {
        why: String,
    },
}

/// Begins an import. The file follows in pieces.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewImport {
    pub size: u64,
}

/// What somebody has chosen before the import. Without it, everything comes that the hub is sure about.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FinishImport {
    /// The keys of the [`OldAppliance`]s that they want here.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub appliances: Option<Vec<String>>,
}

/// How much of the file has arrived.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImportState {
    pub id: Uuid,
    pub offset: u64,
}

/// One that waits until somebody sets it up here.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WaitingAutomation {
    pub id: Uuid,
    pub name: String,
    pub kind: OldKind,
    /// Whether it was turned on there.
    pub is_on: bool,
    /// What a thermostat was made of, if all of that is here as well. Then nobody has to write anything.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heating: Option<SetRoomHeating>,
    /// What the hub can make of it without the assistant, in words for people.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub does: Option<String>,
    /// Why the assistant has to do it, in words for people without a full stop.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unknown: Option<String>,
    /// The names of its devices that moved here and haven't answered since. Nobody knows yet what they can do.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub waits_for: Vec<String>,
}
