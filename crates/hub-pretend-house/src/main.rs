//! See the library.

use std::path::PathBuf;

use anyhow::Context;
use hub_matter::pretend::CODE;
use hub_pretend_house::{PretendHouse, backup, register};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let first = std::env::args().nth(1).context("Say which folder")?;
    if first == "--backup" {
        let file = std::env::args().nth(2).context("Say where the backup goes")?;
        return Ok(std::fs::write(file, backup()?)?);
    }
    let data = PathBuf::from(first);
    let is_still = std::env::args().any(|argument| argument == "--still");
    let house = PretendHouse::start(&data).await?;
    println!("The smart home is running for the hub in {}", data.display());
    println!("The code of a new device: {CODE}");
    tokio::select! {
        ended = register() => ended?,
        () = house.go_on(), if !is_still => {}
        _ = tokio::signal::ctrl_c() => {}
    }
    house.stop().await;
    Ok(())
}
