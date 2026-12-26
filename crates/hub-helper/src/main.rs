//! Lets the AI work on a computer that doesn't have the app, such as a Mac or a server without a screen. Its owner
//! connects it once with a code. After that it starts with the computer, waits for work from the hub, and does it the same
//! way as the app does on other computers, see `hub-local`.

mod connect;
mod kept;
mod update;
mod work;

use std::{path::PathBuf, process::ExitCode};

use anyhow::{Context, bail};
use clap::{Parser, Subcommand};
use hub_autostart::{Entry, Program};
use hub_client::Worker;
use tracing_subscriber::EnvFilter;

use kept::Kept;

/// Lets the assistant of your Private Home Hub work on this computer.
#[derive(Parser)]
#[command(name = "homehub-helper", version = hub_release::VERSION)]
struct Arguments {
    #[command(subcommand)]
    command: Option<Command>,
    /// The address of the hub, if it isn't found on the network.
    #[arg(long, global = true, value_name = "ADDRESS")]
    hub: Option<String>,
    /// Work until this window is closed instead of starting automatically with the computer.
    #[arg(long)]
    here: bool,
    /// Keep everything in this folder, to try something out.
    #[arg(long, global = true, hide = true, value_name = "FOLDER")]
    data: Option<PathBuf>,
}

#[derive(Subcommand)]
enum Command {
    /// Show whether this computer is connected.
    Status,
    /// Disconnect this computer from the hub and stop starting automatically.
    Disconnect,
    /// Show the open source software in the helper and its licenses.
    Licenses,
    /// Do what the assistant asks for. The computer starts this automatically.
    #[command(hide = true)]
    Work,
}

#[tokio::main]
async fn main() -> ExitCode {
    let usual = EnvFilter::new("warn,mdns_sd=off");
    let filter = EnvFilter::try_from_env("HOMEHUB_LOG").unwrap_or(usual);
    tracing_subscriber::fmt().with_env_filter(filter).with_target(false).with_writer(std::io::stderr).init();
    match run(Arguments::parse()).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error:#}");
            ExitCode::FAILURE
        }
    }
}

async fn run(arguments: Arguments) -> anyhow::Result<()> {
    let kept = Kept::open(arguments.data)?;
    match arguments.command {
        Some(Command::Status) => status(&kept).await,
        Some(Command::Disconnect) => disconnect(&kept).await,
        Some(Command::Work) => {
            let Some(worker) = kept.worker()? else { return Ok(()) };
            work::work(worker, &kept).await
        }
        Some(Command::Licenses) => Ok(hub_licenses::print()?),
        None => begin(&kept, arguments.hub.as_deref(), arguments.here).await,
    }
}

/// Connects this computer if nobody has done that yet, and has it work from now on.
async fn begin(kept: &Kept, hub: Option<&str>, here: bool) -> anyhow::Result<()> {
    let worker = match kept.worker()? {
        Some(worker) => {
            println!("This computer is connected to “{}” already.", worker.hub().info().name);
            worker
        }
        None => {
            let worker = connect::connect(hub).await?;
            kept.save(&worker)?;
            worker
        }
    };
    if !here && let Err(error) = start_automatically(kept) {
        println!("The helper can't start automatically on this computer: {error:#}");
    } else if !here {
        println!("The assistant can use it now, also after a restart. You can close this window.");
        println!("To disconnect this computer, run: {} disconnect", shown_program());
        return Ok(());
    }
    println!("The assistant can use it as long as this window is open. Press Ctrl+C to stop.");
    work::work(worker, kept).await
}

async fn status(kept: &Kept) -> anyhow::Result<()> {
    let Some(worker) = kept.worker()? else {
        println!("Not connected. To connect this computer, run: {}", shown_program());
        return Ok(());
    };
    let is_there = worker.learn_way().await;
    match &is_there {
        Ok(()) => println!("Connected to “{}”.", worker.hub().info().name),
        Err(error) if error.is_signed_out() => println!("Someone removed this computer from the hub."),
        Err(_) => println!("Connected to “{}”, but the hub can't be reached right now.", worker.hub().info().name),
    }
    let starts = entry(kept).and_then(|entry| entry.is_on()).unwrap_or(false);
    println!("Starts automatically: {}", if starts { "yes" } else { "no" });
    Ok(())
}

async fn disconnect(kept: &Kept) -> anyhow::Result<()> {
    let Some(worker) = kept.worker()? else { bail!("This computer isn't connected to a hub.") };
    if let Ok(entry) = entry(kept) {
        let _ = entry.stop();
        entry.set(false)?;
    }
    if let Err(error) = worker.sign_out().await.or_else(|error| if error.is_signed_out() { Ok(()) } else { Err(error) })
    {
        println!("The hub can't be reached. Also remove this computer in the app: Settings > Computers. ({error})");
    }
    kept.forget()?;
    println!("Disconnected. The assistant can't use this computer anymore.");
    Ok(())
}

fn start_automatically(kept: &Kept) -> anyhow::Result<()> {
    let entry = entry(kept)?;
    entry.set(true)?;
    if !entry.start()? {
        bail!("only the app can do that on this system");
    }
    Ok(())
}

/// Starts this program with the computer.
fn entry(kept: &Kept) -> anyhow::Result<Entry> {
    let path = std::env::current_exe().context("this program doesn't know where it is")?;
    if kept.is_trial {
        let folder = kept.folder().to_str().context("the folder has an unusual name")?;
        let (name, title) = (&format!("{}-trial", kept::NAME), "Private Home Hub Helper (trial)");
        let arguments = &["work".into(), "--data".into(), folder.into()];
        return Entry::new(&Program { name, title, path: &path, arguments });
    }
    let title = "Private Home Hub Helper";
    Entry::new(&Program { name: kept::NAME, title, path: &path, arguments: &["work".into()] })
}

fn shown_program() -> String {
    std::env::current_exe().map_or_else(|_| "homehub-helper".into(), |path| path.display().to_string())
}

/// Whoever this computer worked for has removed it.
fn is_removed(kept: &Kept) -> anyhow::Result<()> {
    if let Ok(entry) = entry(kept) {
        // What runs is this, and it ends right after.
        entry.set(false)?;
    }
    kept.forget()?;
    println!("Someone removed this computer from the hub. To connect it again, run: {}", shown_program());
    Ok(())
}

/// Written so that the hub can be found again where it is now.
fn remember(worker: &Worker, kept: &Kept) {
    if let Err(error) = kept.save(worker) {
        tracing::warn!("The helper can't save where the hub is: {error:#}");
    }
}
