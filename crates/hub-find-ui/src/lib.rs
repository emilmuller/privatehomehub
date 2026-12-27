//! What the search found, and anything that the hub keeps, wherever that is.
//!
//! - [`hit`] makes a line for a list of something that was found, and [`line`] draws it. Photos can stand next to each
//!   other instead, see [`picture_line`].
//! - [`choose`] asks for one of them, or for a page on the web, and [`choose_source`] for a source for the wiki.
//! - [`show_entry`] shows what has no page of its own in the app, such as a row of a table that the assistant made.
//!   [`show_on_page`] opens a list or a task on the page that shows it.

mod choose;
mod entry;
mod line;

pub use choose::{Choice, Chosen, choose, choose_source, init};
pub use entry::{show_entry, show_on_page};
pub use line::{PICTURE_GAP, about_picture, hit, line, picture, picture_line};
