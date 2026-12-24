//! The hub without a window, for a computer that starts it by itself. This program only keeps it running and takes care
//! of updates. The hub is the program next to it, and gets everything this one is started with.

#![cfg_attr(windows, windows_subsystem = "windows")]

use std::{io, process::Command};

use hub_keeper::{Asked, Update, keep};
use tracing_appender::rolling::{RollingFileAppender, Rotation};

fn main() -> io::Result<()> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    // A new version is asked this before it may take the place of the old one.
    if arguments.iter().any(|argument| argument == "--version") {
        println!("homehub-background");
        return Ok(());
    }
    let this = std::env::current_exe()?;
    let programs = this.parent().ok_or_else(|| io::Error::other("this program is in no folder"))?;
    let folder = Update::of(programs, "hub").folder().to_owned();
    std::fs::create_dir_all(&folder)?;
    let logs = RollingFileAppender::builder()
        .rotation(Rotation::DAILY)
        .filename_prefix("keeper")
        .filename_suffix("log")
        .max_log_files(14)
        .build(folder)
        .map_err(io::Error::other)?;
    tracing_subscriber::fmt().with_target(false).with_ansi(false).with_writer(logs).init();
    std::panic::set_hook(Box::new(|panic| tracing::error!("{panic}")));

    match keep(programs, &arguments).inspect_err(|error| tracing::error!(%error, "nobody keeps the hub running"))? {
        Asked::Stop | Asked::Nothing => Ok(()),
        Asked::Follow => follow(Command::new(&this).args(&arguments)),
    }
}

/// The new keeper takes the place of this one. For the system it is still the same program.
#[cfg(unix)]
fn follow(new: &mut Command) -> io::Result<()> {
    Err(std::os::unix::process::CommandExt::exec(new))
}

#[cfg(not(unix))]
fn follow(new: &mut Command) -> io::Result<()> {
    new.spawn().map(drop)
}
