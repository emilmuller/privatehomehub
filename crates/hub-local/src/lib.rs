//! Lets the AI work in folders on the computer that this runs on, whether that is in the app or in the helper.
//!
//! The AI thinks on the hub and asks this computer to do what has to happen here. [`Hands`] waits for that, `files`,
//! `edit` and `commands` do it, and [`History`] can undo it. Which folders the AI may work in is written down on this
//! computer in [`Folders`], when the person chooses one. So whatever the hub asks for, nothing else can be reached with
//! the tools for files, and commands are only run once the person has allowed it. That question is asked by the hub.
//!
//! A conversation without a folder gets one of its own as soon as it makes something. Scripts run in a sandbox there, so
//! they need no question. Commands do as well where the system can do that, see `hub-shell`.
//!
//! What people ask for themselves, such as to undo something, comes in as an [`Ask`](hub_client::protocol::ai::computers::Ask):
//! from the app that runs here, or through the hub from one on another device of the same person. See `asks`.

mod about;
mod asks;
mod calls;
mod commands;
mod desk;
mod diff;
mod edit;
mod editors;
mod files;
mod folder;
mod folders;
mod hands;
mod history;
mod line;
mod pages;
mod parcels;
mod pictures;
mod place;
mod printed;
mod room;
mod site;
mod tools;

use std::sync::{Mutex, MutexGuard, PoisonError};

use hub_client::protocol::ai::computers::ComputerResult;
use serde::de::DeserializeOwned;

pub use hub_browser::{Held, Press, Sight, Size, View, in_browsers};
pub use hub_python::Python;
/// Whether a script can only reach what it is given here.
pub use hub_sandbox::is_possible as has_sandbox;
pub use hub_shell::Runner;

pub use self::{
    about::{system, this_computer},
    calls::Calls,
    editors::{CodeEditor, code_editor},
    folders::{Chosen, Folders},
    hands::Hands,
    history::History,
    line::Line,
    pages::{Pages, size},
    place::names,
};

/// What went wrong, in words for the AI.
type Outcome = Result<ComputerResult, String>;

fn said(output: impl Into<String>) -> Outcome {
    Ok(ComputerResult { output: output.into(), ..Default::default() })
}

/// In characters. The hub does not give the AI more than 30,000 at once, see `LONGEST_RESULT` in `hub-agent`.
const LONGEST_OUTPUT: usize = 26_000;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn read<T: DeserializeOwned>(input: serde_json::Value) -> Result<T, String> {
    serde_json::from_value(input).map_err(|error| format!("The input is invalid: {error}"))
}

#[cfg(test)]
mod tests;
