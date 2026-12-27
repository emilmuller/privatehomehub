//! Checks a hub that is running somewhere. Every hub can make an invitation for it.

use anyhow::Context;
use clap::Parser;
use hub_protocol::homes::HomeLink;
use tracing_subscriber::EnvFilter;

/// Checks whether a hub follows the rules in docs/between-homes.md, so that it works with older, newer and changed versions.
#[derive(Parser)]
#[command(name = "homehub-conformance", version)]
struct Arguments {
    /// An invitation to connect with a home, made on the hub to check. It is used up afterwards.
    invitation: String,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_env("HOMEHUB_LOG").unwrap_or_else(|_| EnvFilter::new("error")))
        .with_writer(std::io::stderr)
        .init();
    let link: HomeLink = Arguments::parse().invitation.parse().context("This isn't an invitation from a home")?;
    let rules = hub_conformance::check(&link).await?;
    for rule in &rules {
        println!("{} {}", if rule.problem.is_none() { "✓" } else { "✗" }, rule.says);
        rule.problem.iter().for_each(|problem| println!("    {problem}"));
    }
    let broken = rules.iter().filter(|rule| rule.problem.is_some()).count();
    println!("{} of {} rules followed", rules.len() - broken, rules.len());
    anyhow::ensure!(broken == 0, "Read docs/between-homes.md for more about them");
    Ok(())
}
