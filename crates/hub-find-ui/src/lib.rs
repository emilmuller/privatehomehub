//! What the search found, and anything that the hub keeps, wherever that is.
//!
//! - [`hit`] makes a line for a list of something that was found, and [`line`] draws it.
//! - [`choose_source`] asks for one of them, or for a page on the web.
//! - [`show_entry`] shows what has no page of its own in the app, such as a row of a table that the assistant made.

mod choose;
mod entry;
mod line;

pub use choose::{Chosen, choose_source, init};
pub use entry::show_entry;
pub use line::{hit, line};
