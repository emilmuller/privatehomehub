//! Puts new versions in place, and goes back by itself when one does not work.
//!
//! A program that is broken cannot repair itself, so the one that watches an update is never the one that is new. This
//! crate is what the old side does. It is small, knows nothing about homes, and hardly ever has to change.
//!
//! 1. The running program unpacks a new version into [`Update::new_programs`], stops, and says that it is
//!    [`Step::Ready`].
//! 2. When it is gone, [`Update::begin`] puts a copy of the data aside with [`Aside::make`], moves the old programs aside
//!    and the new ones in, and somebody starts them.
//! 3. The new version opens the data, changes it to its own needs, and looks whether everything is there. Until it has
//!    said [`Update::is_proven`], it lets nobody in. So whatever happens before, nobody has written anything yet.
//! 4. If it ends, hangs, or the computer goes off before that, [`Update::give_up`] moves the old programs back, and the
//!    old version brings back its data with [`Aside::bring_back`]. Nothing is lost.
//!
//! After that nothing brings old data back by itself, because it would take away what people did in the meantime. If a
//! new version that left the data as it was ends again and again, the old programs come back alone.

mod aside;
mod beside;
mod files;
mod keep;
mod update;

use std::{
    io,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

pub use aside::Aside;
pub use beside::Beside;
pub use files::{remove, rename};
pub use keep::{
    Asked, Environment, HAS_SMART_HOME, KEEPER_CODE, KEPT, Quit, UPDATE, ask_to_stop, is_kept, keep, wait_until_gone,
};
pub use update::{State, Step, Update, why_not_started};

/// The program that keeps the hub running. It is replaced last, by itself.
pub const KEEPER: &str = "homehub-background";
/// The hub.
pub const SERVER: &str = "homehub-server";

/// The smart home, which runs next to the hub.
pub const SMART_HOME: &str = "homehub-smart-home";

/// What the keeper starts with when Windows runs it as a service, before everything that is for the hub.
pub const SERVICE: &str = "--service";

/// Libraries of Microsoft that PostgreSQL needs. A Windows that nobody installed anything on does not have them, so they
/// come with the hub. Our own programs do without.
pub const LIBRARIES: [&str; 3] = ["msvcp140.dll", "vcruntime140.dll", "vcruntime140_1.dll"];

/// The app for browsers, which the hub serves. One file, made with `homehub-release site`.
pub const SITE: &str = "homehub-site.tar";

/// The program that leads the internet to the hub with Tailscale. The hub starts it when somebody wants that.
pub const FUNNEL: &str = "homehub-funnel";

/// The files of a hub in a folder. Whoever builds the programs has no need for the libraries, so they can be missing. The
/// hub also does without the last three, and says what does not work then.
pub fn files_of_hub(folder: &Path) -> io::Result<Vec<String>> {
    let programs = [SERVER, KEEPER].map(file_name);
    if let Some(missing) = programs.iter().find(|program| !folder.join(program).exists()) {
        return Err(io::Error::new(io::ErrorKind::NotFound, format!("{missing} is missing in {}", folder.display())));
    }
    let others =
        LIBRARIES.map(str::to_owned).into_iter().chain([SITE.to_owned(), file_name(FUNNEL), file_name(SMART_HOME)]);
    Ok(programs.into_iter().chain(others.filter(|file| folder.join(file).exists())).collect())
}

/// A file that came with this program, if it did.
pub fn beside(file: &str) -> Option<PathBuf> {
    let file = std::env::current_exe().ok()?.parent()?.join(file);
    file.exists().then_some(file)
}

/// Names another folder for the programs, to try things out next to the real ones.
const ELSEWHERE: &str = "HOMEHUB_PROGRAMS";

/// Whether these programs are only there to try things out. The system gets to know them by another name then, so that
/// nothing changes about the real ones.
pub fn is_tryout() -> bool {
    std::env::var_os(ELSEWHERE).is_some()
}

/// Where the programs are, for whoever uses this computer. They have to be able to replace them, for updates.
pub fn programs_folder() -> io::Result<PathBuf> {
    if let Some(folder) = std::env::var_os(ELSEWHERE) {
        return std::path::absolute(folder);
    }
    let folder = if cfg!(windows) {
        dirs::data_local_dir().map(|folder| folder.join("Programs").join("PrivateHomeHub"))
    } else {
        dirs::home_dir().map(|folder| folder.join(".local").join("lib").join("private-home-hub"))
    };
    folder.ok_or_else(|| io::Error::other("this user has no folder for programs"))
}

/// Starts a program that goes on by itself when this one ends, and holds on to nothing of this one.
pub fn start_alone(program: &Path, arguments: &[String]) -> io::Result<()> {
    let mut command = Command::new(program);
    command.args(arguments).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    #[cfg(windows)]
    keep_output();
    command.spawn().map(drop)
}

/// Windows hands everything that is open to a new program. It would keep the output of this one open, and whoever reads
/// that would wait for as long as the new program runs.
// `CommandExt::inherit_handles` does this without `unsafe`, from Rust 1.101 on.
#[cfg(windows)]
fn keep_output() {
    use std::os::windows::io::AsRawHandle;

    use windows::Win32::Foundation::{HANDLE, HANDLE_FLAG_INHERIT, HANDLE_FLAGS, SetHandleInformation};

    for ours in [io::stdin().as_raw_handle(), io::stdout().as_raw_handle(), io::stderr().as_raw_handle()] {
        // SAFETY: only changes a flag of a handle that is open for as long as this program runs. Without an output there
        // is none, and Windows says so.
        #[allow(unsafe_code)]
        let _ = unsafe { SetHandleInformation(HANDLE(ours), HANDLE_FLAG_INHERIT.0, HANDLE_FLAGS(0)) };
    }
}

/// From now on, a program that this one starts and that Windows cannot load ends with an error. Otherwise Windows shows a
/// message about it, such as about a missing library, and the program that is broken waits there until somebody comes.
pub fn no_messages_from_windows() {
    #[cfg(windows)]
    {
        use windows::Win32::System::Diagnostics::Debug::{SEM_FAILCRITICALERRORS, SetErrorMode};

        // SAFETY: only sets a flag of this program, which the ones it starts get as well.
        #[allow(unsafe_code)]
        unsafe {
            SetErrorMode(SEM_FAILCRITICALERRORS)
        };
    }
}

/// The name of the file of a program.
pub fn file_name(program: &str) -> String {
    format!("{program}{}", std::env::consts::EXE_SUFFIX)
}
