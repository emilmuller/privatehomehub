use std::path::PathBuf;

use anyhow::Context;
use auto_launch::{AutoLaunchBuilder, LinuxLaunchMode, WindowsEnableMode};
use clap::{Parser, Subcommand};
use hub_protocol::{Folder, PlaceConfig};
use hub_server::{Config, Maintenance};
use tracing_subscriber::EnvFilter;
use uuid::Uuid;

/// The server of your Private Home Hub.
#[derive(Parser)]
#[command(name = "homehub-server", version)]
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

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_env("HOMEHUB_LOG").unwrap_or_else(|_| EnvFilter::new("info,sqlx=warn")))
        .with_target(false)
        .with_writer(std::io::stderr)
        .init();
    let Arguments { config, command } = Arguments::parse();
    match command {
        None | Some(Command::Run) => run(&config).await,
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
    }
}

async fn run(config: &Config) -> anyhow::Result<()> {
    hub_server::run(config, |hub| {
        if let Some(link) = &hub.setup_link {
            println!(
                "\nThis hub has no owner yet. Open Private Home Hub on this computer, or paste this link into it:\n\n\
                 {link}\n"
            );
        }
    })
    .await
}

async fn stop(config: &Config) -> anyhow::Result<()> {
    let stopped = hub_server::stop(&config.data()?).await?;
    println!("{}", if stopped { "The hub has stopped." } else { "The hub was not running." });
    Ok(())
}

/// Starts the program without a window that is next to this one.
fn start_by_itself(config: &Config, on: bool) -> anyhow::Result<()> {
    let program =
        std::env::current_exe()?.with_file_name(format!("homehub-background{}", std::env::consts::EXE_SUFFIX));
    let program = program.to_str().context("this program is in a folder with an unusual name")?;
    let mut arguments = Vec::new();
    if config.data.is_some() {
        arguments = vec!["--data".to_owned(), config.data()?.to_string_lossy().into_owned()];
    }
    let entry = AutoLaunchBuilder::new()
        .set_app_name("PrivateHomeHub")
        .set_app_path(program)
        .set_args(&arguments)
        .set_windows_enable_mode(WindowsEnableMode::CurrentUser)
        .set_linux_launch_mode(LinuxLaunchMode::Systemd)
        .build()?;
    if on {
        anyhow::ensure!(std::path::Path::new(program).exists(), "{program} is missing");
        entry.enable()?;
        println!("The hub now starts when you sign in to this computer.");
    } else {
        entry.disable()?;
        println!("The hub no longer starts by itself.");
    }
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
    println!("Brought back the hub as it was at {made} UTC. Start it, and it fetches the files.");
    Ok(())
}

async fn maintain(maintenance: &Maintenance, command: Command) -> anyhow::Result<()> {
    match command {
        Command::Run | Command::Stop | Command::StartByItself { .. } | Command::BringBack { .. } => {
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
                println!("Made restore point {}", maintenance.create_restore_point(&label).await?.id);
            }
            RestorePointAction::Restore { id } => {
                let replaced = maintenance.restore(id).await?;
                println!("Done. The version before this is kept as restore point {}", replaced.id);
            }
        },
    }
    Ok(())
}
