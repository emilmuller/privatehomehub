//! Starting with the computer, without a window. The folder with the files needs it, because nobody could open anything
//! in it otherwise.

use auto_launch::{AutoLaunch, AutoLaunchBuilder, LinuxLaunchMode, MacOSLaunchMode, WindowsEnableMode};
use hub_app::test_account;

/// What the system says to the app then.
pub const BY_ITSELF: &str = "--by-itself";

/// Does nothing for an app that somebody tries things out with.
pub fn with_the_computer(on: bool) {
    if test_account().is_some() || std::env::var_os("HOMEHUB_APP_DATA").is_some() {
        return;
    }
    // Also when it is on, because the program may be somewhere else now.
    let set = |entry: AutoLaunch| if on { entry.enable() } else { entry.disable() };
    if let Err(error) = entry().and_then(|entry| Ok(set(entry)?)) {
        tracing::warn!(%error, on, "whether the app starts with the computer could not be changed");
    }
}

fn entry() -> Result<AutoLaunch, Box<dyn std::error::Error>> {
    let program = std::env::current_exe()?;
    Ok(AutoLaunchBuilder::new()
        .set_app_name("PrivateHomeHubApp")
        .set_app_path(program.to_str().ok_or("this program is in a folder with an unusual name")?)
        .set_args(&[BY_ITSELF])
        .set_windows_enable_mode(WindowsEnableMode::CurrentUser)
        .set_macos_launch_mode(MacOSLaunchMode::LaunchAgent)
        .set_linux_launch_mode(LinuxLaunchMode::XdgAutostart)
        .build()?)
}
