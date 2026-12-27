//! `PrivateHomeHubSetup.exe`, the file that people download. It holds the packed app, which makes it less than half as
//! large as the app. It only unpacks the app and lets it install itself, see `installing.rs` in `hub-desktop`.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::{env, io, process::Command};

const NAME: &str = "Private Home Hub";
const APP: &str = if cfg!(windows) { "homehub.exe" } else { "homehub" };
/// Empty if this was built without `HOMEHUB_APP_PACKAGE`.
static PACKAGE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/app.tar.zst"));

fn main() {
    if let Err(error) = install(PACKAGE) {
        hub_setup::tell(NAME, &format!("Couldn't install {NAME}.\n\n{error}"));
        std::process::exit(1);
    }
}

fn install(package: &[u8]) -> io::Result<()> {
    if package.is_empty() {
        return Err(io::Error::other("This installer was built without the app."));
    }
    // It goes away with everything in it as soon as the app is in its place.
    let folder = tempfile::tempdir()?;
    let unpacked = folder.path().join("app");
    hub_release::unpack_from(package, &unpacked).map_err(io::Error::other)?;
    let mut app = Command::new(unpacked.join(APP));
    app.arg("--install");
    // A memory stick may have the hub on it as well.
    if let Some(here) = env::current_exe()?.parent() {
        app.arg("--from").arg(here);
    }
    let_app_come_to_front();
    // The app says itself what goes wrong from here on, unless it crashes.
    let status = app.status()?;
    if status.success() { Ok(()) } else { Err(io::Error::other(format!("The app stopped unexpectedly ({status})."))) }
}

/// Windows only lets the program that somebody has opened put a window in front of all others, and that is this one.
fn let_app_come_to_front() {
    #[cfg(windows)]
    {
        use windows::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};
        // SAFETY: takes a number only. If Windows refuses, the window opens behind the others.
        #[allow(unsafe_code)]
        let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::{fs, os::unix::fs::PermissionsExt};

    use super::*;

    #[test]
    fn the_app_is_unpacked_and_installs_itself() {
        let folder = tempfile::tempdir().unwrap();
        let (app, package, heard) =
            (folder.path().join(APP), folder.path().join("package"), folder.path().join("heard"));
        fs::write(&app, format!("#!/bin/sh\necho \"$@\" > '{}'\n", heard.display())).unwrap();
        fs::set_permissions(&app, fs::Permissions::from_mode(0o755)).unwrap();
        hub_release::pack(&[&app], &package).unwrap();

        install(&fs::read(&package).unwrap()).unwrap();
        let here = env::current_exe().unwrap().parent().unwrap().display().to_string();
        assert_eq!(fs::read_to_string(&heard).unwrap().trim(), format!("--install --from {here}"));

        fs::write(&app, "#!/bin/sh\nexit 3\n").unwrap();
        hub_release::pack(&[&app], &package).unwrap();
        let crashed = install(&fs::read(&package).unwrap()).unwrap_err().to_string();
        assert!(crashed.starts_with("The app stopped unexpectedly"), "{crashed}");

        assert!(install(&[]).is_err());
        assert!(install(b"something else").is_err());
    }
}
