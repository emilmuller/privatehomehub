//! Reads what the AI designs, and says how it looks in any theme. Knows nothing of a window, so the hub and the apps share
//! it.
//!
//! - [`settle`] turns the HTML in what a program shows into designs, see [`hub_protocol::design`], and a [`Reader`] says what
//!   an app would leave out. The AI corrects itself with that.
//! - [`compare`] finds options of ready-made parts that do not exist.
//! - [`Scheme`] knows the colors of a theme, and what a color of a design is in it.
//! - [`svg`] writes a drawing the way whatever paints it reads it.

mod classes;
mod colors;
mod css;
mod doubts;
mod drawn;
mod look;
mod read;
mod rules;
mod shapes;
mod values;

pub use colors::{Rgba, Scheme, Surface, Use, after, is_backdrop};
pub use doubts::{compare, is_icon, no_icon};
pub use drawn::{Around, Drawn, between, svg};
pub use look::merge;
pub use read::{Reader, own_elements, plainly, settle};
pub use rules::{
    BODY, Measure, SMALLEST, has_even_digits, is_large, is_plain_icon, least, number, pieces, slopes, steps,
};
pub use shapes::is_shape;

/// Whether an address only opens something to read, or a call, a mail or a text message that somebody still has to send.
pub fn is_safe_link(address: &str) -> bool {
    let start = address.split_once(':').map_or("", |(start, _)| start);
    ["https", "http", "mailto", "tel", "sms"].iter().any(|safe| start.eq_ignore_ascii_case(safe))
}
