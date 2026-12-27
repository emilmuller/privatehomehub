use std::{
    fs, io,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use hub_keeper::{KEEPER, SERVER, file_name};
use hub_release::Version;

use crate::{Opens, Result, hub::remove_hub, programs_folder};

const APP: &str = "homehub";

/// The app that is installed on this computer, if it is newer than this one.
pub fn newer_app() -> Option<PathBuf> {
    let app = programs_folder().ok()?.join(file_name(APP));
    let installed: Version = installed_version()?.parse().ok()?;
    (app.exists() && installed > hub_release::version()).then_some(app)
}

#[cfg(windows)]
use crate::windows::installed_version;

#[cfg(not(windows))]
fn installed_version() -> Option<String> {
    None
}

/// Whether a folder has a release in it, such as one on a memory stick.
pub fn has_packages(folder: &Path) -> bool {
    folder.join(hub_release::RELEASE_FILE).exists()
}

/// Whether this is the installed app, and not one that somebody has downloaded or built.
pub fn is_installed() -> bool {
    let place = || fs::canonicalize(std::env::current_exe().ok()?.parent()?).ok();
    place().is_some_and(|place| programs_folder().and_then(fs::canonicalize).is_ok_and(|programs| programs == place))
}

/// Whether the hub is on this computer too.
pub fn has_hub() -> bool {
    hub_service::state().is_some() || programs_folder().is_ok_and(|programs| programs.join(file_name(SERVER)).exists())
}

/// Puts this app in its place for whoever uses this computer, and into the Start menu. Nobody may be using it there.
/// `id` is how the system knows the app: a pinned app and its windows are one thing on the taskbar then. Returns where
/// it is. `opens` is what people can choose it for.
#[cfg_attr(not(windows), expect(unused_variables, reason = "only Windows wants to know"))]
pub fn install_app(id: &str, opens: &[Opens]) -> io::Result<PathBuf> {
    let programs = programs_folder()?;
    fs::create_dir_all(&programs)?;
    let (this, there) = (std::env::current_exe()?, programs.join(file_name(APP)));
    if this != there {
        // Complete before it takes the place of the one before.
        let new = programs.join(format!("{APP}.new"));
        fs::copy(&this, &new)?;
        #[cfg(windows)]
        crate::windows::forget_origin(&new);
        hub_keeper::rename(&new, &there)?;
    }
    #[cfg(windows)]
    crate::windows::enter(&programs, &there, id, opens)?;
    Ok(there)
}

/// Windows shows the version of the app in its settings, and what it can open. Both change with an update.
#[cfg_attr(not(windows), expect(unused_variables, reason = "only Windows wants to know"))]
pub fn keep_entry(id: &str, opens: &[Opens]) {
    #[cfg(windows)]
    if let Err(error) = crate::windows::keep_entry(id, opens) {
        tracing::warn!(%error, "Windows may show an old version in its settings");
    }
}

/// Takes the app away from this computer, and the hub before that if somebody wants that too. What people keep in the app
/// and in the hub stays. Only for the installed app, and nobody may be using it any more.
pub fn take_away(with_hub: bool) -> Result<()> {
    if with_hub && hub_service::state().is_some() {
        remove_hub()?;
    }
    let programs = programs_folder()?;
    // One that belongs to the same user goes with the app, because it is in the same folder.
    if programs.join(file_name(KEEPER)).exists() {
        let mut stop = Command::new(programs.join(file_name(SERVER)));
        stop.arg("stop").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut stop, crate::NO_WINDOW);
        let stopped = stop.output()?;
        if !stopped.status.success() {
            let words = String::from_utf8_lossy(&stopped.stderr).trim().to_owned();
            return Err(io::Error::other(format!("The hub can't be stopped: {words}")).into());
        }
    }
    #[cfg(windows)]
    crate::windows::take_away(&programs)?;
    #[cfg(not(windows))]
    {
        crate::parts::remove_parts(&programs)?;
        hub_keeper::remove(&programs)?;
    }
    Ok(())
}
