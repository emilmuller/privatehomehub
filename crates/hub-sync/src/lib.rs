//! The files of the hub as a folder of the system. They are there like any other files, but come only when somebody
//! opens them, and what somebody changes here or there goes to the other side.
//!
//! - [`plan`] holds the rules: it compares the hub, the disk and what both had the last time, and says what to do.
//! - [`engine`] does it, one round after the other, and can stop at any point.
//! - [`drive`] listens to the hub and the disk, and lets the engine work whenever there is something new.
//! - [`books`] remember what both had the last time.
//! - [`disk`] is what a system has to be able to do. Each one has its own way to show files that are not there yet.
//! - [`place`] says how everything is called and where it goes.

pub mod books;
pub mod disk;
pub mod drive;
pub mod engine;
pub mod place;
pub mod plan;
#[cfg(feature = "pretend")]
pub mod pretend;
#[cfg(windows)]
pub mod windows;
