//! Moving a home from another system to the hub, with a backup of that one.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// The topic that says when an old automation was added, set up or dismissed.
pub const OLD_AUTOMATIONS: &str = "house_old_automations";

/// What there is in a backup. Everything new here has to be optional, because the smart home can be of another version.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct InBackup {
    /// The names of the Matter devices.
    pub devices: Vec<String>,
    /// The names of the rooms that they are in.
    pub rooms: Vec<String>,
    /// The Thread network that some of them are in.
    pub has_network: bool,
    /// What the devices said in the past.
    pub has_history: bool,
    pub automations: Vec<OldAutomation>,
    pub others: Vec<OtherSystem>,
    /// Why the devices can't be imported here, in words for people. The rest still can.
    pub problem: Option<String>,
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
}

/// What the other system was connected with besides Matter.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OtherSystem {
    /// What the other system calls it, such as `melcloud`.
    pub key: String,
    pub name: String,
    pub devices: usize,
    /// The plugin of the hub that connects with the same.
    pub plugin: Option<String>,
}

/// Begins an import. The file follows in pieces.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewImport {
    pub size: u64,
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
}
