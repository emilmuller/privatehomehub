//! The relay on its server. `homehub-relay install` makes it a service that starts with the server, and
//! `scripts/relay.sh` brings it there.

mod place;
#[cfg(target_os = "linux")]
mod server;
#[cfg(not(target_os = "linux"))]
#[path = "nowhere.rs"]
mod server;
mod update;

use std::{net::Ipv4Addr, path::PathBuf, process::ExitCode};

use clap::{Args, Parser, Subcommand};
use hub_own_relay::{LETS_ENCRYPT, Listen, Relay, Setup};
use tracing_subscriber::EnvFilter;

/// A relay for your Private Home Hub. Your hub and your devices find each other through it when you're away from home.
#[derive(Parser)]
#[command(name = "homehub-relay", version = hub_release::VERSION)]
struct Arguments {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Install the relay on this server. It starts automatically with the server and updates automatically.
    Install(Wishes),
    /// Show the address of the installed relay.
    Address,
    /// Uninstall the relay.
    Uninstall,
    /// Run the relay until this window is closed.
    Run {
        #[command(flatten)]
        wishes: Wishes,
        /// Folder for the secret and the certificate of the relay.
        #[arg(long, value_name = "FOLDER", default_value = "relay-data")]
        data: PathBuf,
        /// Run as the service of the system, which gets the newest version whenever it starts.
        #[arg(long, hide = true)]
        service: bool,
    },
    /// Install the newest version now.
    Update,
    /// Show the open source software in the relay and its licenses.
    Licenses,
}

#[derive(Args)]
struct Wishes {
    /// The public IP address or the domain name of this server, if it isn't found automatically.
    #[arg(long, value_name = "ADDRESS")]
    host: Option<String>,
    /// What the address of the relay ends in, so that only your home can use it. The app shows it when you set up a relay.
    #[arg(long, value_name = "SECRET")]
    secret: Option<String>,
    /// Get certificates from here, to try something out.
    #[arg(long, hide = true, value_name = "ADDRESS", default_value = LETS_ENCRYPT)]
    certificates_from: String,
}

#[tokio::main]
async fn main() -> ExitCode {
    let usual = EnvFilter::new("warn,hub_own_relay=info,homehub_relay=info");
    let filter = EnvFilter::try_from_env("HOMEHUB_LOG").unwrap_or(usual);
    // Systemd writes down when something was said by itself.
    let log = tracing_subscriber::fmt().with_env_filter(filter).with_target(false).with_writer(std::io::stderr);
    log.with_ansi(false).without_time().init();
    match run(Arguments::parse().command).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error:#}");
            ExitCode::FAILURE
        }
    }
}

async fn run(command: Command) -> anyhow::Result<()> {
    match command {
        Command::Install(wishes) => server::install(&wishes).await,
        Command::Address => server::address(),
        Command::Uninstall => server::uninstall(),
        Command::Update => update::update(&std::env::current_exe()?).await,
        Command::Licenses => Ok(hub_licenses::print()?),
        Command::Run { wishes, data, service } => {
            let Wishes { host, secret, certificates_from } = wishes;
            let host = match host {
                Some(host) => host,
                None => place::public_address().await?,
            };
            let secret = if service { Some(server::secret()?) } else { secret };
            let listen = Listen::usual(Ipv4Addr::UNSPECIFIED.into());
            let relay = Relay::start(Setup { host, secret, data, listen, certificates_from }).await?;
            if service {
                tracing::info!("The relay is running.");
                tokio::select! {
                    ended = relay.run() => ended,
                    // The system starts it anew, and gets that version on the way.
                    () = update::newer() => Ok(()),
                }
            } else {
                println!("The relay is running. To use it, enter this address in the app:\n{}", relay.address());
                relay.run().await
            }
        }
    }
}
