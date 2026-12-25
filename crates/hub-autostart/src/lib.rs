//! Starts a program without a window whenever its user signs in to the computer: the hub, and the helper that lets the AI
//! work on a computer without the app. It belongs to that user, so nobody has to be an administrator, and the program
//! may replace itself.

#[cfg_attr(windows, path = "windows.rs")]
#[cfg_attr(target_os = "macos", path = "launchd.rs")]
#[cfg_attr(all(unix, not(target_os = "macos")), path = "systemd.rs")]
mod system;

use std::path::Path;

pub use system::Entry;

/// What starts, and what people see about it in the settings of their computer.
pub struct Program<'a> {
    /// In small letters with dashes, such as `private-home-hub`. No other program of this user has the same.
    pub name: &'a str,
    pub title: &'a str,
    pub path: &'a Path,
    pub arguments: &'a [String],
}
