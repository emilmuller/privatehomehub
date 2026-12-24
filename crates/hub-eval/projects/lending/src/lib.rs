//! The library in our street: who has which book, and what is owed when it comes back late.

pub mod days;
pub mod fees;
pub mod shelf;

pub use days::Day;
pub use fees::fee;
pub use shelf::{Book, Shelf};
