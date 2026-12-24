//! Puts Private Home Hub onto computers, and takes it away again.
//!
//! - [`install_app`] puts the app onto this computer. The file that people download is the app itself, which does this
//!   when somebody opens it.
//! - [`set_up_hub`] puts a hub onto this computer, or onto another one in the same network, such as a Raspberry Pi.
//! - [`take_away`] removes all programs from this computer.
//!
//! Nothing here needs an administrator. Everything goes into the folders of whoever does it, so the programs can also
//! replace themselves when there is a new version.
//!
//! The hub is always put in place by its own program, `homehub-server install`, wherever that is. This crate only gets
//! the right one there, checks who made it, and hears how it goes.

mod app;
mod hub;
mod ssh;
#[cfg(windows)]
mod windows;

pub use app::{came_as_installer, has_hub, has_packages, install_app, is_installed, keep_entry, newer_app, take_away};
pub use hub::{Done, Place, Stage, has_hub_for_here, has_hub_for_others, set_up_hub, sleeps, wake};
pub use ssh::{Computer, host, likely_computer};

/// For programs without a black window of their own.
#[cfg(windows)]
const NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Yes,
    No,
}

/// Asks something in a small window of the system, when the app has none.
pub fn ask(title: &str, question: &str) -> Answer {
    #[cfg(windows)]
    return windows::ask(title, question);
    #[cfg(not(windows))]
    {
        println!("{title}: {question}");
        Answer::Yes
    }
}

/// Says something in the same way.
pub fn tell(title: &str, words: &str) {
    #[cfg(windows)]
    windows::tell(title, words);
    #[cfg(not(windows))]
    eprintln!("{title}: {words}");
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("this computer does not answer")]
    Unreachable,
    #[error("the user name or the password is not right")]
    WrongPassword,
    /// The hub cannot run there. Says why, in words for people.
    #[error("{0}")]
    NotSuited(String),
    /// The hub is there, and says itself why it does not run.
    #[error("{0}")]
    Hub(String),
    #[error(transparent)]
    Release(#[from] hub_release::Error),
    #[error("the connection broke: {0}")]
    Ssh(#[from] russh::Error),
    #[error(transparent)]
    Disk(#[from] std::io::Error),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

/// Where the programs are, for whoever uses this computer.
pub fn programs_folder() -> std::io::Result<std::path::PathBuf> {
    hub_keeper::programs_folder()
}
