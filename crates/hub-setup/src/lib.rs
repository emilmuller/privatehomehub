//! Puts Private Home Hub onto computers, and takes it away again.
//!
//! - [`install_app`] puts the app onto this computer. The file that people download, see `hub-installer`, unpacks the app
//!   and lets it do this.
//! - [`set_up_hub`] puts a hub onto this computer, or onto another one in the same network, such as a Raspberry Pi.
//! - [`write_disk`] writes the system of a hub onto a memory card or a USB stick.
//! - [`prepare_card`] prepares it, so that the computer that starts from it is a hub that this app knows.
//!   [`start_from_stick`] has Home Assistant OS start from such a stick.
//! - [`keep_parts`] puts every part of the app into the Start menu, as an app of its own.
//! - [`take_away`] removes all programs from this computer.
//!
//! The app belongs to whoever uses it and goes into their folders, so nobody has to be an administrator for it. The hub
//! has an account of its own, see `hub-service`, so the system asks for an administrator once. Both can replace their
//! programs themselves when there is a new version.
//!
//! The hub is always put in place by its own program, `homehub-server install`, wherever that is. This crate only gets
//! the right one there, checks who made it, and hears how it goes.

mod app;
mod card;
mod disk;
mod home_assistant;
mod hub;
#[cfg(windows)]
mod opens;
mod parts;
mod ssh;
#[cfg(windows)]
mod windows;

pub use app::{has_hub, has_packages, install_app, is_installed, keep_entry, newer_app, take_away};
pub use card::{CardFor, CardIs, prepare_card};
pub use disk::{
    Disk, WRITE_DISK, WRITES_DISKS, Writing, disks, forget_image, get_image, write_disk, write_disk_for_app,
};
pub use home_assistant::start_from_stick;
pub use hub::{
    Done, Place, Stage, has_hub_for_here, has_hub_for_others, let_in, set_automatic, set_up_hub, sleeps,
    starts_automatically, wake,
};
pub use parts::{Part, keep_parts};
pub use ssh::{Computer, host, likely_computer};
#[cfg(windows)]
pub use windows::enter_start_menu;

/// A kind of link or file that the app can open for other programs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Opens {
    /// What such a link begins with, or what the name of such a file ends with, such as `mailto` or `ics`.
    pub mark: &'static str,
    pub is_file: bool,
    /// What kind of thing that is, such as "Calendar file".
    pub name: &'static str,
}

/// The program that opens something.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Opener {
    ThisApp,
    /// Another one, by its name.
    Other(String),
}

/// What the app starts with when somebody opens something with it, before the link or the path.
pub const HANDLE: &str = "--handle";
/// What it starts with when somebody sends files to it, before all of their paths.
pub const SEND_TO: &str = "--send-to";

/// Which program opens such things now. `None` if nobody has chosen one, or if the system does not say.
pub fn opener(#[cfg_attr(not(windows), expect(unused_variables))] opens: &Opens) -> Option<Opener> {
    #[cfg(windows)]
    return opens::opener(opens);
    #[cfg(not(windows))]
    None
}

/// The address of the settings of the system where people choose that, if it has any.
pub fn openers_settings() -> Option<String> {
    #[cfg(windows)]
    return Some(opens::settings());
    #[cfg(not(windows))]
    None
}

/// Whether the app is in the menu "Send to" of File Explorer. `None` where there is no such menu.
pub fn has_send_to() -> Option<bool> {
    #[cfg(windows)]
    return Some(opens::has_send_to());
    #[cfg(not(windows))]
    None
}

/// Puts the installed app into that menu, or takes it out. `id` is how the system knows the app.
pub fn set_send_to(
    #[cfg_attr(not(windows), expect(unused_variables))] on: bool,
    #[cfg_attr(not(windows), expect(unused_variables))] id: &str,
) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        let app = std::env::current_exe()?;
        opens::set_send_to(on.then_some((app.as_path(), id)))?;
    }
    Ok(())
}

/// Whether the installed app should be set to start with the computer now, which nobody has to do themselves. That is so
/// once. From then on it is only about what somebody wants, also if they have turned it off in the settings of Windows.
pub fn is_to_start_by_itself() -> bool {
    #[cfg(windows)]
    return is_installed()
        && windows::is_to_start_by_itself().unwrap_or_else(|error| {
            tracing::warn!(%error, "Windows does not say whether it is to start the app");
            false
        });
    #[cfg(not(windows))]
    false
}

/// What people see in the Start menu and in the settings of the system.
pub fn name() -> &'static str {
    if hub_keeper::is_tryout() { "Private Home Hub (test)" } else { "Private Home Hub" }
}

/// What Windows calls the hub when it starts it, and where it keeps what it knows about the programs.
#[cfg(windows)]
fn key() -> &'static str {
    if hub_keeper::is_tryout() { "PrivateHomeHub.Test" } else { "PrivateHomeHub" }
}

/// For programs without a black window of their own.
#[cfg(windows)]
const NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Yes,
    No,
    /// Do nothing at all. Only an answer to [`ask_or_cancel`].
    Cancel,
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

/// The same, with a way out.
pub fn ask_or_cancel(title: &str, question: &str) -> Answer {
    #[cfg(windows)]
    return windows::ask_or_cancel(title, question);
    #[cfg(not(windows))]
    ask(title, question)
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
    #[error("this computer isn't responding")]
    Unreachable,
    #[error("the username or password is incorrect")]
    WrongPassword,
    /// Somebody has answered the question for an administrator with no.
    #[error("this needs administrator permission")]
    Refused,
    /// The hub cannot run there. Says why, in words for people.
    #[error("{0}")]
    NotSuited(String),
    /// The hub is there, and says itself why it does not run.
    #[error("{0}")]
    Hub(String),
    #[error("the hub stopped without an error message")]
    Silent,
    #[error(transparent)]
    Release(#[from] hub_release::Error),
    #[error("the connection was lost: {0}")]
    Ssh(#[from] russh::Error),
    #[error(transparent)]
    Disk(#[from] std::io::Error),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

/// Where the programs are, for whoever uses this computer.
pub fn programs_folder() -> std::io::Result<std::path::PathBuf> {
    hub_keeper::programs_folder()
}
