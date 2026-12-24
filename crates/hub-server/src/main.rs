//! The hub, and what there is to do with it from a terminal.

use std::{io::Write, path::PathBuf, process::ExitCode};

use anyhow::Context;
use clap::{Parser, Subcommand};
use hub_protocol::{Folder, PlaceConfig, setup::Said};
use hub_server::{Config, End, Installed, Maintenance, StartByItself};
use tracing_appender::rolling::{RollingFileAppender, Rotation};
use tracing_subscriber::EnvFilter;
use uuid::Uuid;

/// The server of your Private Home Hub.
#[derive(Parser)]
#[command(name = "homehub-server", version = hub_release::VERSION)]
struct Arguments {
    #[command(flatten)]
    config: Config,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Run the hub. This is what happens without a command.
    Run,
    /// Put the hub onto this computer to stay. It starts by itself from then on, and gets new versions.
    Install {
        /// Do not start the hub when the computer starts.
        #[arg(long)]
        no_automatic_start: bool,
        /// Say how it goes in a way that the app understands, which does this for people.
        #[arg(long, hide = true)]
        for_app: bool,
    },
    /// Stop the hub that is running, and wait until it has.
    Stop,
    /// Start the hub without a window whenever you sign in to this computer, or no longer.
    StartByItself {
        #[arg(value_parser = clap::builder::BoolishValueParser::new(), action = clap::ArgAction::Set, value_name = "on|off")]
        on: bool,
    },
    /// Make a link to choose a new password for someone who forgot theirs.
    Recover { username: String },
    /// Bring back a whole hub from a backup, into an empty data folder. Asks for the recovery key.
    BringBack {
        /// The folder of the backup.
        #[arg(long, conflicts_with = "place", required_unless_present = "place")]
        folder: Option<PathBuf>,
        /// A file that describes another kind of place, the way "place" does when it is added as a backup.
        #[arg(long)]
        place: Option<PathBuf>,
    },
    /// List, make or go back to restore points of the home database.
    RestorePoints {
        #[command(subcommand)]
        action: Option<RestorePointAction>,
    },
}

#[derive(Subcommand)]
enum RestorePointAction {
    /// Show all restore points, newest first.
    List,
    /// Make one now.
    Create { label: String },
    /// Go back to one. The current version is kept as a new restore point.
    Restore { id: Uuid },
}

fn main() -> anyhow::Result<ExitCode> {
    hub_server::program(start)
}

async fn start() -> anyhow::Result<ExitCode> {
    let Arguments { config, command } = Arguments::parse();
    let log = tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_env("HOMEHUB_LOG").unwrap_or_else(|_| EnvFilter::new("info,sqlx=warn")))
        .with_target(false);
    if config.kept {
        log.with_ansi(false).with_writer(log_files(&config)?).init();
        // There is nobody to see it otherwise.
        std::panic::set_hook(Box::new(|panic| tracing::error!("{panic}")));
    } else {
        log.with_writer(std::io::stderr).init();
    }
    match command {
        None | Some(Command::Run) => {
            let end = run(&config).await;
            if config.kept
                && let Err(error) = &end
            {
                tracing::error!("The hub stopped: {error:#}");
            }
            return Ok(match end? {
                End::Stopped => ExitCode::SUCCESS,
                End::Update => ExitCode::from(hub_keeper::UPDATE as u8),
            });
        }
        Some(Command::Install { no_automatic_start, for_app: false }) => install(&config, !no_automatic_start).await,
        Some(Command::Install { no_automatic_start, for_app: true }) => {
            install_for_app(&config, !no_automatic_start).await
        }
        Some(Command::Stop) => stop(&config).await,
        Some(Command::StartByItself { on }) => start_by_itself(&config, on),
        // Not next to an existing hub like the other commands: there is none yet.
        Some(Command::BringBack { folder, place }) => bring_back(&config, folder, place).await,
        Some(command) => {
            let maintenance = Maintenance::open(&config).await?;
            let result = maintain(&maintenance, command).await;
            maintenance.close().await?;
            result
        }
    }?;
    Ok(ExitCode::SUCCESS)
}

/// One file for each day, in `logs` in the data folder.
fn log_files(config: &Config) -> anyhow::Result<RollingFileAppender> {
    Ok(RollingFileAppender::builder()
        .rotation(Rotation::DAILY)
        .filename_prefix("hub")
        .filename_suffix("log")
        .max_log_files(14)
        .build(config.data()?.join("logs"))?)
}

async fn run(config: &Config) -> anyhow::Result<End> {
    hub_server::run(config, |hub| {
        if let Some(link) = &hub.setup_link {
            println!(
                "\nThis hub isn't set up yet. Open Private Home Hub on this computer, or paste this link into the \
                 app:\n\n{link}\n"
            );
        }
    })
    .await
}

async fn install(config: &Config, by_itself: bool) -> anyhow::Result<()> {
    let installed = hub_server::install(config, by_itself, |words| println!("{words} …")).await?;
    let name = gethostname::gethostname().to_string_lossy().into_owned();
    match installed {
        Installed::New { setup_link } => println!(
            "\nYour hub is running on {name}.\n\nTo set it up, open Private Home Hub on your computer and paste this \
             link into the app. Whoever uses the link first becomes the hub's owner, so don't share \
             it:\n\n{setup_link}\n"
        ),
        Installed::Known => println!("\nYour hub is running on {name}. All its data is still there."),
    }
    Ok(())
}

async fn install_for_app(config: &Config, by_itself: bool) -> anyhow::Result<()> {
    let say = |said: Said| {
        // The app may have gone away. The hub is put in place anyway.
        let _ = writeln!(std::io::stdout(), "{}", serde_json::to_string(&said).expect("words always fit into JSON"));
    };
    let installed = hub_server::install(config, by_itself, |words| say(Said::Doing(words.into()))).await;
    say(match installed {
        Ok(Installed::New { setup_link }) => Said::New { setup_link },
        Ok(Installed::Known) => Said::Known,
        Err(error) => Said::Failed(format!("{error:#}")),
    });
    Ok(())
}

async fn stop(config: &Config) -> anyhow::Result<()> {
    let programs = std::env::current_exe()?.parent().context("this program is in no folder")?.to_owned();
    let stopped = hub_server::stop_kept(&programs, &config.data()?).await?;
    println!("{}", if stopped { "The hub has stopped." } else { "The hub wasn't running." });
    Ok(())
}

fn start_by_itself(config: &Config, on: bool) -> anyhow::Result<()> {
    let hub = StartByItself::of(config)?.context("homehub-background is missing, or the hub uses another database")?;
    hub.set(on)?;
    println!(
        "{}",
        if on {
            "The hub now starts automatically when you sign in to this computer."
        } else {
            "The hub no longer starts automatically."
        }
    );
    Ok(())
}

async fn bring_back(config: &Config, folder: Option<PathBuf>, place: Option<PathBuf>) -> anyhow::Result<()> {
    let place = match (folder, place) {
        (Some(path), _) => PlaceConfig::Folder(Folder { path: std::path::absolute(path)? }),
        (_, Some(file)) => serde_json::from_slice(&std::fs::read(file)?)?,
        _ => unreachable!("one of them is required"),
    };
    println!("Recovery key:");
    let mut key = String::new();
    std::io::stdin().read_line(&mut key)?;
    let made = hub_server::bring_back(config, place, &key).await?;
    println!("Restored the hub from the backup of {made} UTC. Start the hub to download the files.");
    Ok(())
}

async fn maintain(maintenance: &Maintenance, command: Command) -> anyhow::Result<()> {
    match command {
        Command::Run
        | Command::Install { .. }
        | Command::Stop
        | Command::StartByItself { .. }
        | Command::BringBack { .. } => {
            unreachable!("handled above")
        }
        Command::Recover { username } => {
            println!(
                "Open this link in Private Home Hub within 24 hours to choose a new password:\n\n{}",
                maintenance.recover(&username).await?
            );
        }
        Command::RestorePoints { action } => match action.unwrap_or(RestorePointAction::List) {
            RestorePointAction::List => {
                for point in maintenance.restore_points().await? {
                    let megabytes = point.size_bytes as f64 / 1e6;
                    println!("{}  {:.0}  {megabytes:.0} MB  {}", point.id, point.created_at, point.label);
                }
            }
            RestorePointAction::Create { label } => {
                println!("Created restore point {}", maintenance.create_restore_point(&label).await?.id);
            }
            RestorePointAction::Restore { id } => {
                let replaced = maintenance.restore(id).await?;
                println!("Restored. The version before this was saved as restore point {}", replaced.id);
            }
        },
    }
    Ok(())
}
