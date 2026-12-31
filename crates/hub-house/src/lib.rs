//! The devices of the house.
//!
//! [`House`] brings together what the hub needs to talk with devices: its place in the Thread network
//! (`hub-thread`) and the controller of the Matter devices (`hub-matter`). It keeps in touch with every device that
//! shows up and belongs to this home.
//!
//! [`Backup`] is what the hub takes over from Home Assistant, so that nobody has to add their devices again.

mod backup;
mod house;

pub use backup::{Backup, BackupError};
pub use house::{House, HouseError};
