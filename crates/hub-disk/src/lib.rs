//! The files of this computer, for everything that also runs in a browser.
//!
//! Everywhere else this is tokio and nothing more. A page only gets to files that somebody picks, and what it writes stays
//! in its memory or goes to the downloads. Here all of them have a path nevertheless, so that nobody who uses this has to
//! know where they are.

#[cfg(target_family = "wasm")]
mod browser;

#[cfg(target_family = "wasm")]
pub use browser::{for_now, pick, read, size, to_downloads, write};
#[cfg(not(target_family = "wasm"))]
pub use elsewhere::{for_now, size};
#[cfg(not(target_family = "wasm"))]
pub use tokio::fs::{read, write};

#[cfg(not(target_family = "wasm"))]
mod elsewhere {
    use std::{io, path::Path};

    /// Where files are that nobody needs for long.
    pub use std::env::temp_dir as for_now;

    pub async fn size(path: impl AsRef<Path>) -> io::Result<u64> {
        Ok(tokio::fs::metadata(path).await?.len())
    }
}
