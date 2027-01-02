//! The smart home. It is a program of its own next to the hub, so that lamps and the heating go on working while the hub is
//! updated, restarted or broken. They talk over a line (`hub-house-line`).
//!
//! - [`SmartHome`] knows all devices, writes down what they say and tells them what to do. It has a history of every value
//!   (`hub-history`).
//! - [`House`] is the way to the devices: the network at home (`lan`), the place in the Thread network (`hub-thread`), and
//!   the controller of the Matter devices (`hub-matter`). It keeps in touch with every device that belongs to this home.
//! - `adding` brings new devices in and removes them. The app next to a new device lends the hub its Bluetooth (`air`).
//! - `network` shows the Thread network to people: who is in it, and how well they hear each other.
//! - `firmware` gives them new software, which the hub has found. The smart home has nothing to do with the internet.
//! - `matter` makes something for people out of what a Matter device says, and orders for the device out of what people
//!   want.
//! - `automations` runs the rules that people and the assistant have written (`hub-automations`), also while the hub is gone.
//! - `appliances` has lamps and other things that aren't smart themselves, and the plugs and bulbs that control them.
//! - `players` has the TVs and speakers in the network at home (`hub-tv`).
//! - [`Backup`] is what the hub takes over from Home Assistant, so that nobody has to add their devices again, and
//!   `recorded` adds what it knows about the past.
//! - `examples/pretend.rs` is a smart home with devices that only exist in memory, to try things with.
//! - [`Secrets`] keeps the keys of the networks, and [`run`] is the program.

mod adding;
mod air;
mod appliances;
mod automations;
mod backup;
mod bridge;
mod electricity;
mod firmware;
mod foreign;
mod guests;
mod happened;
mod home;
mod house;
mod importing;
mod lamps;
mod lan;
mod learning;
mod matter;
mod network;
mod past;
mod plans;
mod players;
mod program;
mod recorded;
mod secrets;
mod store;
mod unsaid;
mod weather;

pub use backup::{Backup, BackupError};
pub use home::{Matter, SmartHome, SmartHomeError};
pub use house::{Around, House, HouseError, Node, Waiting};
pub use network::{InThread, Messages};
pub use program::{run, serve, take_restored};
pub use recorded::{Entity, RecordedError};
pub use secrets::Secrets;
pub use store::{Moves, Room};
