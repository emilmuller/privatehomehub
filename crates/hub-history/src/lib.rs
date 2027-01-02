//! Keeps every value of every device with its time, in very little space and without rounding.
//!
//! A [`Series`] is one value of a device, such as the temperature of a sensor. [`History::record`] takes what the
//! device has confirmed. [`History::graph`] shows any stretch of time in as many columns as a picture is wide.
//!
//! [`History::rises`] does the same for a counter, such as a meter for electricity.
//!
//! How it is kept:
//!
//! - New values are in memory at once, and in the file after a few seconds, all together in one small piece. A power cut
//!   loses at most those few seconds.
//! - Now and then they move into blocks of about two thousand values each. A block has the times of its values and the
//!   values themselves next to each other, and `pco` packs both into about two bytes for each value.
//! - Each block has a [`Summary`](pack::Summary) next to it. A graph over a year reads those, and opens only the blocks
//!   at the edges of its columns.
//!
//! A value holds until the next one comes. That is why a device that is gone has a value of its own,
//! [`Reading::Silence`]: nobody knows what happened then, so a graph has a gap there and an average leaves it out. The
//! same goes for the time in which the hub was off.

mod counter;
mod graph;
mod pack;
mod reading;
mod store;

pub use graph::{Column, Numbers};
pub use reading::{Kind, Moment, Reading, Series};
pub use store::{History, HistoryError};
