//! What a page shows, worked out without drawing it, so that every app shows the same.
//!
//! Everything here is a function of what the hub says. No I/O, no clock of its own, no colors and no fonts: an app asks
//! where things go and draws them in its own way.
//!
//! - [`calendar`] puts events into the days of a week or a month, and [`hours`] into one line for a day.
//! - [`wall`] says where every photo goes, and [`collage`] fills a frame with a few of them.
//! - [`file_order`] knows what kind of thing a file is, and sorts files.
//! - [`pending`] holds what somebody did until the hub says it too, so that nothing flickers.

pub mod calendar;
pub mod collage;
pub mod file_order;
pub mod hours;
pub mod pending;
pub mod wall;
