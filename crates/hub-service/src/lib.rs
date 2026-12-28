//! The hub as a service of the computer, with an account of its own.
//!
//! Whatever somebody starts on a computer can read everything that they can read: a game, a script from the internet,
//! and a command that the AI runs for them. If the hub ran in the account of a person, all of that could read the whole
//! home, with what is private to everybody else in it. So the hub that people install belongs to no person. The system
//! gives it an account that nobody can sign in with, and only that account, the system itself and its administrators get
//! to the data. Apps never notice, because they only know the hub over the network.
//!
//! There is one such hub on a computer. It also runs while nobody is signed in. Whoever installs it has to be an
//! administrator, once: the hub may replace its own programs, so updates ask nobody.
//!
//! A hub that somebody builds or starts by hand still runs in their own account, see `hub-autostart`.

#[cfg_attr(windows, path = "windows.rs")]
#[cfg_attr(target_os = "linux", path = "systemd.rs")]
#[cfg_attr(not(any(windows, target_os = "linux")), path = "nowhere.rs")]
mod system;

#[cfg_attr(not(target_os = "linux"), path = "no_disks.rs")]
mod disks;

use std::{
    io,
    path::{Path, PathBuf},
};

pub use disks::{connect_disks, take_disk};
#[cfg(unix)]
pub use system::become_the_hub;
#[cfg(windows)]
pub use system::{Elevated, WAS_REFUSED, own_what_it_creates, start_as_administrator};
pub use system::{
    IS_POSSIBLE, enter, give_data, give_programs, is_administrator, keeps_visitors_out, let_in, programs_folder,
    set_automatic, start, starts_automatically, state, stop, take_away,
};

/// What people read about it in the lists of their system.
const TITLE: &str = "Private Home Hub";
const ABOUT: &str = "Stores your home's data and connects its apps";

/// Lies next to the programs if the data is not where it usually is.
const DATA_FOLDER: &str = "data-folder.txt";

/// In the folder with the programs. What is in it is for everybody on this computer.
const FOR_ALL: &str = "public";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Stopped,
    Runs,
}

/// A disk that somebody else uses on the computer. The hub can take it once they don't.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Taken {
    pub name: String,
    /// Where it will be for the hub, see [`take_disk`].
    pub place: PathBuf,
    pub bytes: u64,
}

/// Whether this program is the installed hub, or one of the programs next to it.
pub fn is_this() -> bool {
    let here = || std::env::current_exe().ok()?.parent()?.canonicalize().ok();
    IS_POSSIBLE
        && here().is_some_and(|here| {
            programs_folder().and_then(|there| there.canonicalize()).is_ok_and(|there| there == here)
        })
}

/// Where the installed hub keeps its data. That is the same for whoever does something with it.
pub fn data_folder() -> io::Result<PathBuf> {
    match std::fs::read_to_string(programs_folder()?.join(DATA_FOLDER)) {
        Ok(folder) => Ok(folder.trim().into()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => system::usual_data_folder(),
        Err(error) => Err(error),
    }
}

/// From now on it is there, such as on a bigger disk. The hub must not run, and somebody else moves what it has.
pub fn set_data_folder(folder: &Path) -> io::Result<()> {
    let text = folder.to_str().ok_or_else(|| io::Error::other("the data folder has an unusual name"))?;
    std::fs::write(programs_folder()?.join(DATA_FOLDER), text)
}

/// Where the installed hub writes what every app on this computer may know, such as why it can't start.
pub fn folder_for_all() -> io::Result<PathBuf> {
    Ok(programs_folder()?.join(FOR_ALL))
}

/// Writes something there. Nothing happens unless this program is the installed hub.
pub fn tell_all(file: &str, text: &str) -> io::Result<()> {
    if !is_this() {
        return Ok(());
    }
    let folder = folder_for_all()?;
    std::fs::create_dir_all(&folder)?;
    std::fs::write(folder.join(file), text)?;
    let_all_read(&folder)?;
    let_all_read(&folder.join(file))
}

/// Takes it away again.
pub fn tell_nobody(file: &str) {
    if is_this()
        && let Ok(folder) = folder_for_all()
    {
        let _ = std::fs::remove_file(folder.join(file));
    }
}

/// What the hub makes is for itself alone, unless somebody says otherwise.
#[cfg(unix)]
fn let_all_read(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mode = if path.is_dir() { 0o755 } else { 0o644 };
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
}

/// Everybody may read what is next to the programs.
#[cfg(not(unix))]
fn let_all_read(_: &Path) -> io::Result<()> {
    Ok(())
}
