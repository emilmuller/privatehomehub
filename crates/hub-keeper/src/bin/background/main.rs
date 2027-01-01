//! The hub without a window, for a computer that starts it by itself. This program only keeps it running and takes care
//! of updates. The hub is the program next to it, and gets everything this one is started with.

#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
mod service;

use std::{io, path::Path};

use hub_keeper::{Asked, KEEPER_CODE, Quit, SERVICE, Update, keep};
use tracing_appender::rolling::{RollingFileAppender, Rotation};

fn main() -> io::Result<()> {
    let mut arguments: Vec<String> = std::env::args().skip(1).collect();
    // A new version is asked this before it may take the place of the old one.
    if arguments.iter().any(|argument| argument == "--version") {
        let version = option_env!("HOMEHUB_VERSION").unwrap_or(env!("CARGO_PKG_VERSION"));
        println!("homehub-background {version} {KEEPER_CODE}");
        return Ok(());
    }
    if arguments.first().is_some_and(|argument| argument == SERVICE) {
        arguments.remove(0);
        #[cfg(windows)]
        return service::run(arguments);
    }
    // Asked now, because Linux later says where this file has gone, and that is among the old programs after an update.
    let this = std::env::current_exe()?;
    match run(&arguments, &Quit::default())? {
        Asked::Stop | Asked::Nothing => Ok(()),
        Asked::Follow => follow(&this, &arguments),
    }
}

/// Keeps the hub next to this program running.
fn run(arguments: &[String], quit: &Quit) -> io::Result<Asked> {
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
    keep(programs, arguments, quit).inspect_err(|error| tracing::error!(%error, "nobody keeps the hub running"))
}

/// The new keeper takes the place of this one. For the system it is still the same program.
fn follow(this: &Path, arguments: &[String]) -> io::Result<()> {
    let mut new = std::process::Command::new(this);
    new.args(arguments);
    #[cfg(unix)]
    return Err(std::os::unix::process::CommandExt::exec(&mut new));
    #[cfg(not(unix))]
    new.spawn().map(drop)
}
