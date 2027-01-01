//! TypeScript for the rules of the smart home, see `packages/home`.
//!
//! - [`compile`] makes the JavaScript that `hub-automations` runs. It's fast, and only finds what isn't TypeScript at all
//!   or can't work in a rule.
//! - [`check`](Checker::check) has the compiler of TypeScript look at the types. That finds nearly all mistakes that people
//!   and AIs make, such as a device that doesn't exist or a temperature that is only a number.
//! - Both say what is wrong with its place in the code, in words for the person who wrote it.

mod check;
mod compile;
mod lines;

pub use check::{CheckError, Checker, OfHome, Rules};
pub use compile::{Compiled, compile};
pub use lines::Places;

use serde::{Deserialize, Serialize};

/// What the module `home` has in it, for the compiler and for AIs that write rules.
pub const HOME: &str = include_str!("made/home.d.ts");

/// Something in the code that is wrong. Lines and columns begin with 1.
#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(default)]
pub struct Problem {
    pub line: u32,
    pub column: u32,
    pub words: String,
}
