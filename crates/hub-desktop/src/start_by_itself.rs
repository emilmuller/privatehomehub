//! Starts the app whenever its user signs in to the computer, for whoever wants that. It has no window then and waits by
//! the clock, or in the Dock of a Mac, so that messages and reminders come before anybody opens it.

use std::io;

use auto_launch::{AutoLaunch, AutoLaunchBuilder, WindowsEnableMode};

/// How the computer starts the app.
pub const QUIET: &str = "--quiet";

/// Whether this app can do that. On Linux it needs a window, and an app to try things out is not one to keep.
pub fn is_possible() -> bool {
    cfg!(any(windows, target_os = "macos"))
        && !cfg!(debug_assertions)
        && std::env::var_os("HOMEHUB_APP_DATA").is_none_or(|folder| folder.is_empty())
}

pub fn is_on() -> bool {
    entry().and_then(|entry| entry.is_enabled().map_err(io::Error::other)).unwrap_or_else(|error| {
        tracing::warn!(%error, "this computer does not say what it starts by itself");
        false
    })
}

pub fn set(on: bool) -> io::Result<()> {
    let entry = entry()?;
    if on { entry.enable() } else { entry.disable() }.map_err(io::Error::other)
}

fn entry() -> io::Result<AutoLaunch> {
    let program = std::env::current_exe()?;
    let program =
        program.to_str().ok_or_else(|| io::Error::other("this program is in a folder with an unusual name"))?;
    AutoLaunchBuilder::new()
        // People see this name in the settings of the system.
        .set_app_name(crate::NAME)
        .set_app_path(program)
        .set_args(&[QUIET])
        .set_windows_enable_mode(WindowsEnableMode::CurrentUser)
        .build()
        .map_err(io::Error::other)
}
