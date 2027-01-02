//! What a Matter device is for people and for the hub, made of what it says.
//!
//! Everything here is worked out from what the device says it has, and not from a list of products. So a device that is
//! made next year works as well, and one of a type that nobody has thought of still shows all that it says.

mod bridged;
mod button;
mod color;
mod face;
mod known;
mod orders;
mod values;

pub use bridged::{bridged, wanted};
pub use button::press;
pub use face::{row_of_meter, rows};
pub use known::{Identity, RUNS_FOR, Values};
pub use orders::{Order, orders, stays_on};
pub use values::{Foreign, about, happened, happened_then, is_told, readings, recorded, unread, values};

/// The numbers of the clusters that the hub does something with. All others are only shown.
pub(crate) mod cluster {
    pub const ON_OFF: u32 = 0x6;
    pub const LEVEL: u32 = 0x8;
    pub const DESCRIPTOR: u32 = 0x1D;
    pub const ACCESS: u32 = 0x1F;
    pub const INFORMATION: u32 = 0x28;
    pub const POWER_SOURCE: u32 = 0x2F;
    pub const DIAGNOSTICS: u32 = 0x33;
    pub const SOFTWARE: u32 = 0x34;
    pub const THREAD: u32 = 0x35;
    pub const WIFI: u32 = 0x36;
    pub const ETHERNET: u32 = 0x37;
    pub const BRIDGED: u32 = 0x39;
    pub const BUTTON: u32 = 0x3B;
    pub const CREDENTIALS: u32 = 0x3E;
    pub const GROUP_KEYS: u32 = 0x3F;
    pub const FIXED_LABEL: u32 = 0x40;
    pub const USER_LABEL: u32 = 0x41;
    pub const YES_OR_NO: u32 = 0x45;
    pub const MODE_SELECT: u32 = 0x50;
    pub const VACUUM_MODE: u32 = 0x54;
    pub const AIR_QUALITY: u32 = 0x5B;
    pub const SMOKE: u32 = 0x5C;
    pub const OPERATION: u32 = 0x60;
    pub const VACUUM: u32 = 0x61;
    pub const VALVE: u32 = 0x81;
    pub const POWER: u32 = 0x90;
    pub const LOCK: u32 = 0x101;
    pub const COVER: u32 = 0x102;
    pub const CLOSURE: u32 = 0x104;
    pub const THERMOSTAT: u32 = 0x201;
    pub const FAN: u32 = 0x202;
    pub const COLOR: u32 = 0x300;
    pub const OCCUPANCY: u32 = 0x406;
    pub const SOIL: u32 = 0x430;
    pub const PLAYBACK: u32 = 0x506;
}

/// What every cluster says about itself: which features, commands and values it has.
pub(crate) const FEATURES: u32 = 0xFFFC;
pub(crate) const COMMANDS: u32 = 0xFFF9;
/// From here on, attributes only describe the cluster.
pub(crate) const FIRST_GLOBAL: u32 = 0xF000;
