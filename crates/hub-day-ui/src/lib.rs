//! The day at a glance.
//!
//! [`Today`] knows everything about it and does what a press asks for. The rest only draws: [`words`] are the one or two
//! sentences under the greeting, [`matters`] is what needs somebody, and [`ribbon`] the light of the day with what is on
//! in it. [`Whole`] is everything that needs somebody, in full.

mod matters;
mod open;
mod ribbon;
mod tell;
mod today;
mod whole;
mod words;

pub use matters::{notice, notice_choices, noticed_by, private_tile, weight_of};
pub use open::{open, open_paper};
pub use ribbon::{my_day, schedule};
pub use tell::tell_what_cannot_wait;
pub use today::Today;
pub use whole::{Closed, Whole};
pub use words::in_words;
