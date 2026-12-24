//! Puts new versions in place, and goes back by itself when one does not work.
//!
//! A program that is broken cannot repair itself, so the one that watches an update is never the one that is new. This
//! crate is what the old side does. It is small, knows nothing about homes, and hardly ever has to change.
//!
//! 1. The running program unpacks a new version into [`Update::new_programs`], stops, puts a copy of its data aside
//!    with [`Aside::make`], and says that it is [`Step::Ready`].
//! 2. [`Update::begin`] moves the old programs aside and the new ones in, and somebody starts them.
//! 3. The new version opens the data, changes it to its own needs, and looks whether everything is there. Until it has
//!    said [`Update::is_proven`], it lets nobody in. So whatever happens before, nobody has written anything yet.
//! 4. If it ends, hangs, or the computer goes off before that, [`Update::give_up`] moves the old programs back, and the
//!    old version brings back its data with [`Aside::bring_back`]. Nothing is lost.
//!
//! After that nothing brings old data back by itself, because it would take away what people did in the meantime. If a
//! new version that left the data as it was ends again and again, the old programs come back alone.

mod aside;
mod files;
mod keep;
mod update;

use std::{
    io,
    path::{Path, PathBuf},
};

pub use aside::Aside;
pub use files::{remove, rename};
pub use keep::{Asked, KEPT, UPDATE, ask_to_stop, is_kept, keep, wait_until_gone};
pub use update::{State, Step, Update};

/// The program that keeps the hub running. It is replaced last, by itself.
pub const KEEPER: &str = "homehub-background";
/// The hub.
pub const SERVER: &str = "homehub-server";

/// Libraries of Microsoft that PostgreSQL needs. A Windows that nobody installed anything on does not have them, so they
/// come with the hub. Our own programs do without.
pub const LIBRARIES: [&str; 3] = ["msvcp140.dll", "vcruntime140.dll", "vcruntime140_1.dll"];

/// The files of a hub in a folder. Whoever builds the programs has no need for the libraries, so they can be missing.
pub fn files_of_hub(folder: &Path) -> io::Result<Vec<String>> {
    let programs = [SERVER, KEEPER].map(file_name);
    if let Some(missing) = programs.iter().find(|program| !folder.join(program).exists()) {
        return Err(io::Error::new(io::ErrorKind::NotFound, format!("{missing} is missing in {}", folder.display())));
    }
    let libraries = LIBRARIES.into_iter().filter(|library| folder.join(library).exists());
    Ok(programs.into_iter().chain(libraries.map(str::to_owned)).collect())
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

/// The name of the file of a program.
pub fn file_name(program: &str) -> String {
    format!("{program}{}", std::env::consts::EXE_SUFFIX)
}
