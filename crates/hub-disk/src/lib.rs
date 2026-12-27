//! The files of this computer, for everything that also runs in a browser.
//!
//! Everywhere else this is tokio and nothing more. A page only gets to files that somebody picks, and what it writes stays
//! in its memory or goes to the downloads. Here all of them have a path nevertheless, so that nobody who uses this has to
//! know where they are.

#[cfg(target_family = "wasm")]
mod browser;
#[cfg(not(target_family = "wasm"))]
mod elsewhere;

#[cfg(target_family = "wasm")]
pub use browser::{Passing, create_dir_all, for_now, forget, pick, read, size, to_downloads, write};
#[cfg(not(target_family = "wasm"))]
pub use elsewhere::{Passing, forget, size};
#[cfg(not(target_family = "wasm"))]
pub use std::env::temp_dir as for_now;
#[cfg(not(target_family = "wasm"))]
pub use tokio::fs::{create_dir_all, read, write};
