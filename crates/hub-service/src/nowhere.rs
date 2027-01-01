//! There is no installed hub for this system yet.

use std::{
    io,
    path::{Path, PathBuf},
};

use anyhow::bail;

use crate::State;

pub const IS_POSSIBLE: bool = false;

const NOT_YET: &str = "the hub can't be installed as a service on this system yet";

pub fn programs_folder() -> io::Result<PathBuf> {
    Err(io::Error::other(NOT_YET))
}

pub fn usual_data_folder() -> io::Result<PathBuf> {
    Err(io::Error::other(NOT_YET))
}

pub fn is_administrator() -> bool {
    false
}

pub fn state() -> Option<State> {
    None
}

pub fn starts_automatically() -> Option<bool> {
    None
}

pub fn enter(_: Option<&[String]>, _: Option<bool>) -> anyhow::Result<()> {
    bail!(NOT_YET)
}

pub fn give_programs(_: &Path) -> anyhow::Result<()> {
    bail!(NOT_YET)
}

pub fn give_data(_: &Path) -> anyhow::Result<()> {
    bail!(NOT_YET)
}

/// The firewall is up to whoever installed the system.
pub fn keeps_visitors_out() -> bool {
    false
}

pub fn let_in() -> anyhow::Result<()> {
    bail!("the hub can't change the firewall of this system")
}

pub fn set_automatic(_: bool) -> anyhow::Result<()> {
    bail!(NOT_YET)
}

pub fn start() -> anyhow::Result<()> {
    bail!(NOT_YET)
}

pub fn stop() -> anyhow::Result<bool> {
    bail!(NOT_YET)
}

pub fn take_away() -> anyhow::Result<()> {
    bail!(NOT_YET)
}

#[cfg(unix)]
pub fn become_the_hub() -> io::Result<()> {
    Ok(())
}
