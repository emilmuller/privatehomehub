//! The day at a glance.
//!
//! [`Today`] knows everything about it and does what a press asks for. The rest only draws: [`words`] are the one or two
//! sentences under the greeting, [`matters`] is what needs somebody, and [`schedule`](fn@schedule) when everybody is
//! busy. [`Whole`] is everything that needs somebody, in full. [`locate`](fn@locate) asks where the home is.

mod front;
mod locate;
mod matters;
mod open;
mod schedule;
mod tell;
mod today;
mod whole;
mod words;

pub use front::{Front, opened};
pub use locate::locate;
pub use matters::{
    Columns, danger, danger_alone, notice_alone, notice_choices, notice_row, noticed_by, offered, offered_about,
};
pub use open::{open, open_from_afar, open_paper};
pub use schedule::schedule;
pub use tell::tell_what_cannot_wait;
pub use today::Today;
pub use whole::{ATTENTION, Closed, Whole};
pub use words::in_words;
