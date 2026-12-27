//! What is known about a thing, whatever it is: a person, a car, an event. The hub says which fields it has, what each of
//! them holds and who can see it, so no page has to know them, and a field that the assistant adds is there right away.
//!
//! A page that shows a thing puts [`Details`] on it. The parts of it are also for tables: which [`values`] can stand in a
//! column, and where they are from ([`origins`], [`source`]).

mod details;
mod form;
pub mod origins;
pub mod source;
pub mod values;

pub use details::{Details, add_to};
pub use form::{edit, fill};
