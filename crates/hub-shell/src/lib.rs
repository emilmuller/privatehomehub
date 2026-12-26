//! Runs commands for the AI on the computer that this runs on.
//!
//! In a sandbox, a command reaches the folder it works in, reads the programs that are installed, and gets packages and
//! code from the internet. Everything else of the person stays out of reach: their other files, their keys, their
//! programs. So nobody has to allow it. That needs a system that can do it, see [`has_sandbox`].
//!
//! What cannot work in there runs like in a terminal of the person, once they have allowed it.

mod asked;
#[cfg(windows)]
mod bash;
mod git;
mod home;
mod person;
mod places;
mod process;
mod proxy;
mod runner;
mod shell;

use std::sync::{Mutex, MutexGuard, PoisonError};

#[cfg(windows)]
pub use self::process::NO_WINDOW;
pub use self::{
    asked::output_within,
    git::kept_in,
    process::{Input, Output, Process},
    runner::{Order, Runner, Tell, has_sandbox},
    shell::{find, is_installed, shell_name},
};

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
