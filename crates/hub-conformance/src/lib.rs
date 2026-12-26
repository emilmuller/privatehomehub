//! Checks whether a hub follows the rules between homes in `docs/between-homes.md`, so that homes with older, newer and
//! changed versions go on working with each other.
//!
//! - [`check`] connects with a hub like another home, asks it for everything there is, and says which rules it breaks. It
//!   only knows what goes over the wire, so it works with every hub, whatever that is made of. `homehub-conformance` is
//!   the same as a program.
//! - [`newer`] makes everything that two hubs say to each other sound like it comes from a newer version. The tests of the
//!   hub run with it, so whoever adds something that a newer version would break finds out right away.

mod check;
mod home;
mod newer;

pub use check::{Rule, check};
pub use newer::newer;
