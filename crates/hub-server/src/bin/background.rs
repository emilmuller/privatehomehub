//! The hub without a window, for a computer that starts it by itself. What it has to say goes into `logs` in the data
//! folder.
//!
//! When Windows shuts down it ends this program without a word. That is fine: PostgreSQL is made for sudden ends and
//! picks up where it was.

#![cfg_attr(windows, windows_subsystem = "windows")]

use clap::Parser;
use hub_server::Config;
use tracing_appender::rolling::{RollingFileAppender, Rotation};
use tracing_subscriber::EnvFilter;

/// Runs your Private Home Hub in the background.
#[derive(Parser)]
#[command(name = "homehub-background", version)]
struct Arguments {
    #[command(flatten)]
    config: Config,
}

fn main() -> anyhow::Result<()> {
    hub_server::program(start)
}

async fn start() -> anyhow::Result<()> {
    let Arguments { config } = Arguments::parse();
    let logs = RollingFileAppender::builder()
        .rotation(Rotation::DAILY)
        .filename_prefix("hub")
        .filename_suffix("log")
        .max_log_files(14)
        .build(config.data()?.join("logs"))?;
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_env("HOMEHUB_LOG").unwrap_or_else(|_| EnvFilter::new("info,sqlx=warn")))
        .with_target(false)
        .with_ansi(false)
        .with_writer(logs)
        .init();
    // There is nobody to see it otherwise.
    std::panic::set_hook(Box::new(|panic| tracing::error!("{panic}")));
    let result = hub_server::run(&config, |_| {}).await;
    if let Err(error) = &result {
        tracing::error!("The hub stopped: {error:#}");
    }
    result
}
