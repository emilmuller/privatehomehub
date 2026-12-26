//! Starts the app whenever its user signs in to the computer. It has no window then and waits by the clock, or in the Dock
//! of a Mac, so that messages, reminders and questions from the AI come before anybody opens it. The installed app on
//! Windows does that unless somebody turns it off.

use std::io;

use auto_launch::{AutoLaunch, AutoLaunchBuilder, WindowsEnableMode};
use gpui_kit::App;

use crate::{look, remember};

/// How the computer starts the app.
pub const QUIET: &str = "--quiet";

/// Whether this app can do that. On Linux it needs a window, and an app to try things out is not one to keep.
pub fn is_possible() -> bool {
    cfg!(any(windows, target_os = "macos"))
        && (!cfg!(debug_assertions) || hub_setup::is_installed())
        && std::env::var_os("HOMEHUB_APP_DATA").is_none_or(|folder| folder.is_empty())
}

/// Turns it on once for whoever stays signed in, and only then: anybody else hears nothing before they come in anyway.
/// They hear about it when the app goes on without a window, where it is about the same.
pub fn begin(cx: &mut App) {
    if !remember::comes_in_quietly() || !is_possible() || !hub_setup::is_to_start_by_itself() {
        return;
    }
    match set(true) {
        Ok(()) => look::says_it_stays_again(cx),
        Err(error) => tracing::warn!(%error, "the app does not start with the computer"),
    }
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
        .set_app_name(hub_setup::name())
        .set_app_path(program)
        .set_args(&[QUIET])
        .set_windows_enable_mode(WindowsEnableMode::CurrentUser)
        .build()
        .map_err(io::Error::other)
}
