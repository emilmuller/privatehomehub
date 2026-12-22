use std::path::PathBuf;

use clap::{Parser, Subcommand};
use hub_protocol::{Folder, PlaceConfig};
use hub_server::{Config, Hub, Maintenance};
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
    let hub = Hub::start(config).await?;
    tracing::info!("The hub is running on {}, identity {}", hub.address, hub.key.short());
    tracing::info!("Other apps can connect at http://{}", hub.apps_address);
    if let Some(link) = &hub.setup_link {
        println!(
            "\nThis hub has no owner yet. Open Private Home Hub on this computer, or paste this link into it:\n\n{link}\n"
        );
    }
    stop_signal().await?;
    tracing::info!("Stopping");
    hub.stop().await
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

#[cfg(unix)]
async fn stop_signal() -> std::io::Result<()> {
    use tokio::signal::unix::{SignalKind, signal};
    let mut terminate = signal(SignalKind::terminate())?;
    tokio::select! {
        result = tokio::signal::ctrl_c() => result,
        _ = terminate.recv() => Ok(()),
    }
}

#[cfg(windows)]
async fn stop_signal() -> std::io::Result<()> {
    use tokio::signal::windows::{ctrl_break, ctrl_close, ctrl_shutdown};
    let (mut stopped, mut closed, mut shutdown) = (ctrl_break()?, ctrl_close()?, ctrl_shutdown()?);
    tokio::select! {
        result = tokio::signal::ctrl_c() => result,
        _ = stopped.recv() => Ok(()),
        _ = closed.recv() => Ok(()),
        _ = shutdown.recv() => Ok(()),
    }
}

async fn maintain(maintenance: &Maintenance, command: Command) -> anyhow::Result<()> {
    match command {
        Command::Run | Command::BringBack { .. } => unreachable!("handled above"),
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
