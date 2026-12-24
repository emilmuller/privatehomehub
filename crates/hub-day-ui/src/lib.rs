//! The day at a glance.
//!
//! [`Today`] knows everything about it and does what a press asks for. The rest only draws: [`words`] are the one or two
//! sentences under the greeting, [`matters`] is what needs somebody, [`ribbon`] the light of the day with what is on in
//! it, and [`board`] everybody's day hour by hour. [`Whole`] puts them together, on Home and in a window of its own.

mod board;
mod hours;
mod matters;
mod open;
mod page;
mod ribbon;
mod today;
mod whole;
mod words;

pub use board::faces;
use hub_app::Section;
use hub_ui::Icon;
pub use matters::{notice, notice_choices, private_tile};
pub use open::open;
pub use ribbon::day_line;
pub use today::Today;
pub use whole::{Folded, Whole};
pub use words::in_words;

/// Home has a way there, so it is not among the things to open.
pub const DAY: Section =
    Section::new("day", "Family schedule", Icon::Named("sunrise"), |window, cx| page::DayPage::of(window, cx).into())
        .size(1120., 760.)
        .unlisted();
