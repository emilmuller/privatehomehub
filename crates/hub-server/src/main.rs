//! The hub, and what there is to do with it from a terminal.

use std::{
    fs::OpenOptions,
    io::Write,
    path::{Path, PathBuf},
    process::ExitCode,
};

use anyhow::Context;
use clap::{Parser, Subcommand};
use hub_protocol::{Folder, PlaceConfig, prepared::is_secret, setup::Said};
use hub_server::{Config, End, Installed, Maintenance, StartByItself, WayBack, Wishes};
use jiff::tz::TimeZone;
use parking_lot::Mutex;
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
    /// Run the hub. This is the default.
    Run,
    /// Install the hub on this computer. It starts automatically and updates itself. Needs administrator rights.
    Install {
        /// Don't start the hub when the computer starts.
        #[arg(long)]
        no_automatic_start: bool,
        /// Install the hub for your own account, without administrator rights. Every program you run can then read its
        /// data.
        #[arg(long)]
        user: bool,
        /// Replace the program files without a backup and without checking that this version works with your data. Use
        /// it to repair a hub that no longer starts.
        #[arg(long)]
        force: bool,
        /// Write the progress as JSON, for the app. It goes into this file or pipe, or to the output.
        #[arg(long, hide = true, value_name = "FILE")]
        for_app: Option<Option<PathBuf>>,
        /// A file with the secret that the app has prepared this hub with, such as on a memory card.
        #[arg(long, hide = true, value_name = "FILE")]
        setup_secret: Option<PathBuf>,
    },
    /// Remove the hub from this computer. Its data stays.
    Uninstall,
    /// Stop the running hub.
    Stop,
    /// Turn on or off that the hub starts automatically.
    #[command(name = "autostart")]
    StartByItself {
        #[arg(value_parser = clap::builder::BoolishValueParser::new(), action = clap::ArgAction::Set, value_name = "on|off")]
        on: bool,
    },
    /// Allow the hub in Windows Firewall, as installing it does. Hubs that were installed with an older version need this
    /// for port forwarding.
    #[cfg(windows)]
    Firewall,
    /// Help a child, or the owner of the hub, choose a new password. Everyone else gets back in with the app.
    Recover { username: String },
    /// Restore your home from a backup onto a hub that isn't set up yet. Asks for the recovery key.
    Restore {
        /// The disk or folder with the backup.
        #[arg(long, conflicts_with = "place", required_unless_present = "place")]
        folder: Option<PathBuf>,
        /// A JSON file with the settings of another storage, the same as "place" when a backup is added.
        #[arg(long)]
        place: Option<PathBuf>,
    },
    /// List, create or restore the restore points of what everyone at home sees.
    RestorePoints {
        #[command(subcommand)]
        action: Option<RestorePointAction>,
    },
    /// Show the open source software in the hub and its licenses.
    Licenses,
}

#[derive(Subcommand)]
enum RestorePointAction {
    /// List all restore points, newest first.
    List,
    /// Create one now.
    Create { label: String },
    /// Restore one. The current version is saved as a new restore point.
    Restore { id: Uuid },
}

fn main() -> anyhow::Result<ExitCode> {
    hub_server::program(start)
}

async fn start() -> anyhow::Result<ExitCode> {
    let Arguments { config, command } = Arguments::parse();
    prepare(command.as_ref()).await?;
    let log = tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_env("HOMEHUB_LOG").unwrap_or_else(|_| EnvFilter::new(hub_server::LOG)))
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
        Some(Command::Install { no_automatic_start, user, force, for_app, setup_secret }) => {
            let setup_secret = setup_secret.and_then(|file| read_secret(&file));
            let wishes = Wishes { automatic: !no_automatic_start, for_this_user: user, force, setup_secret };
            match for_app {
                None => install(&config, wishes).await,
                Some(to) => install_for_app(&config, wishes, to).await,
            }
        }
        Some(Command::Uninstall) => uninstall().await,
        Some(Command::Stop) => stop(&config).await,
        Some(Command::StartByItself { on }) => start_by_itself(&config, on),
        #[cfg(windows)]
        Some(Command::Firewall) => {
            hub_server::ensure_administrator()?;
            hub_service::let_in()
        }
        Some(Command::Licenses) => Ok(hub_licenses::print()?),
        // Not next to an existing hub like the other commands: there is none yet.
        Some(Command::Restore { folder, place }) => restore(&config, folder, place).await,
        Some(command) => {
            let maintenance = Maintenance::open(&config).await?;
            let result = maintain(&maintenance, command).await;
            maintenance.close().await?;
            result
        }
    }?;
    Ok(ExitCode::SUCCESS)
}

/// The installed hub has an account of its own. Whoever does something with its data needs the right to.
async fn prepare(command: Option<&Command>) -> anyhow::Result<()> {
    let is_about_data =
        matches!(command, Some(Command::Recover { .. } | Command::Restore { .. } | Command::RestorePoints { .. }));
    if !hub_service::is_this() || !is_about_data {
        return Ok(());
    }
    #[cfg(unix)]
    hub_service::become_the_hub()?;
    // Nobody else can start its database there.
    #[cfg(windows)]
    hub_server::wake().await?;
    Ok(())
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
                "\nThis hub has no owner yet. Open Private Home Hub on this computer, or paste this link into the app:\n\n\
                 {link}\n"
            );
        }
    })
    .await
}

/// Without it, the hub makes a link of its own as always.
fn read_secret(file: &Path) -> Option<String> {
    let secret = std::fs::read_to_string(file).unwrap_or_default().trim().to_owned();
    let is_one = is_secret(&secret);
    if !is_one {
        eprintln!("{} isn't used, because the app didn't write it.", file.display());
    }
    is_one.then_some(secret)
}

async fn install(config: &Config, wishes: Wishes) -> anyhow::Result<()> {
    let installed = hub_server::install(config, wishes, |words| println!("{words}…")).await?;
    let name = gethostname::gethostname().to_string_lossy().into_owned();
    match installed {
        Installed::New { setup_link } => println!(
            "\nYour hub is running on {name}.\n\n\
             To finish setup, open Private Home Hub on your computer and paste this link. Don't share it: the first \
             person to use it becomes the owner.\n\n{setup_link}\n"
        ),
        Installed::Known => println!("\nYour hub is running on {name}."),
    }
    Ok(())
}

async fn install_for_app(config: &Config, wishes: Wishes, to: Option<PathBuf>) -> anyhow::Result<()> {
    let to: Box<dyn Write + Send> = match to {
        None => Box::new(std::io::stdout()),
        Some(to) => Box::new(OpenOptions::new().write(true).open(to)?),
    };
    let to = Mutex::new(to);
    let say = |said: Said| {
        let words = serde_json::to_string(&said).expect("words always fit into JSON");
        // The app may have gone away. The hub is put in place anyway.
        let mut to = to.lock();
        let _ = writeln!(to, "{words}").and_then(|()| to.flush());
    };
    let installed = hub_server::install(config, wishes, |words| say(Said::Doing(words.into()))).await;
    say(match installed {
        Ok(Installed::New { setup_link }) => Said::New { setup_link },
        Ok(Installed::Known) => Said::Known,
        Err(error) => Said::Failed(format!("{error:#}")),
    });
    Ok(())
}

async fn uninstall() -> anyhow::Result<()> {
    // The settings of Windows start this without the right to do it.
    #[cfg(windows)]
    if !hub_service::is_administrator() && hub_service::is_this() {
        println!("Removing the hub…");
        let again = hub_service::start_as_administrator(&std::env::current_exe()?, &["uninstall"])
            .and_then(|again| again.wait())
            .context("The hub wasn't removed")?;
        anyhow::ensure!(again, "Some files of the hub couldn't be removed");
        return Ok(());
    }
    let data = hub_service::data_folder()?;
    hub_server::uninstall().await?;
    println!("The hub was removed. Its data is still in {}.", data.display());
    Ok(())
}

async fn stop(config: &Config) -> anyhow::Result<()> {
    let programs = std::env::current_exe()?.parent().context("this program is in no folder")?.to_owned();
    let stopped = hub_server::stop_kept(&programs, &config.data()?).await?;
    println!("{}", if stopped { "Hub stopped." } else { "The hub isn't running." });
    Ok(())
}

fn start_by_itself(config: &Config, on: bool) -> anyhow::Result<()> {
    let hub = StartByItself::of(config)?
        .context("Autostart isn't available: homehub-background is missing, or the hub uses an external database")?;
    if let StartByItself::Service = hub {
        hub_server::ensure_administrator()?;
    }
    hub.set(on)?;
    println!("{}", if on { "Autostart is on." } else { "Autostart is off." });
    Ok(())
}

async fn restore(config: &Config, folder: Option<PathBuf>, place: Option<PathBuf>) -> anyhow::Result<()> {
    let place = match (folder, place) {
        (Some(path), _) => PlaceConfig::Folder(Folder { path: std::path::absolute(path)? }),
        (_, Some(file)) => serde_json::from_slice(&std::fs::read(file)?)?,
        _ => unreachable!("one of them is required"),
    };
    println!("Recovery key:");
    let mut key = String::new();
    std::io::stdin().read_line(&mut key)?;
    println!("Restoring the backup…");
    let (restored, runs) = hub_server::restore_here(config, place, &key).await?;
    let made = TimeZone::system().to_datetime(restored.made).strftime("%-d %B %Y at %H:%M");
    println!("\nRestored the backup from {made}.");
    match restored.damaged {
        0 => {}
        1 => println!("There is a newer backup, but it's damaged."),
        many => println!("There are {many} newer backups, but they're damaged."),
    }
    println!(
        "{} Everyone can sign in with the password they had. Photos and files are restored in the background.\n\n\
         Keep the old hub turned off. Two hubs of the same home get in each other's way.",
        if runs { "Your hub is running." } else { "Start the hub to continue." }
    );
    Ok(())
}

async fn maintain(maintenance: &Maintenance, command: Command) -> anyhow::Result<()> {
    match command {
        Command::Run
        | Command::Install { .. }
        | Command::Uninstall
        | Command::Stop
        | Command::StartByItself { .. }
        | Command::Licenses
        | Command::Restore { .. } => {
            unreachable!("handled above")
        }
        #[cfg(windows)]
        Command::Firewall => unreachable!("handled above"),
        Command::Recover { username } => match maintenance.recover(&username).await? {
            WayBack::Link(link) => {
                println!("Open this link in Private Home Hub within 24 hours to choose a new password:\n\n{link}");
            }
            WayBack::Code { code, hours } => println!(
                "Recovery code for the owner:\n\n    {code}\n\n\
                 It works after {days} days in which the hub is on. Then open the app, choose “Forgot your password?” and \
                 enter it.\n\n\
                 The owner sees this on all of their devices and can deny it. The code can't open their old messages. Their \
                 own recovery code can, and it works right away.",
                days = hours / 24,
            ),
            WayBack::OnlyTheirs => anyhow::bail!(
                "only {username} can choose a new password, so that nobody else gets access to their private data. \
                 They can use one of these, under “Forgot your password?” in the app:\n\
                 - their recovery code\n\
                 - a recovery code from a contact they chose\n\
                 - a passkey, or a device where they're still signed in"
            ),
        },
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_app_can_install_it() {
        let to = |words: &[&str]| {
            let words = ["homehub-server", "install", "--for-app"].iter().chain(words);
            match Arguments::try_parse_from(words).unwrap().command {
                Some(Command::Install { for_app, .. }) => for_app,
                _ => panic!("this is another command"),
            }
        };
        assert_eq!(to(&[]), Some(None));
        assert_eq!(to(&[r"\\.\pipe\private-home-hub"]), Some(Some(r"\\.\pipe\private-home-hub".into())));
    }
}
