//! Newer versions of the relay. Hubs and devices get theirs from the same releases, and a relay has to understand both.

use std::{path::Path, time::Duration};

use anyhow::Context;
use hub_release::{Part, RELEASES, Release, Source, trusts_somebody, version};
use tokio::{task::spawn_blocking, time::sleep};

const DAY: u64 = 24 * 60 * 60;

/// Waits until there is a newer version.
pub async fn newer() {
    loop {
        // Not all relays at the same time.
        let mut later = [0; 2];
        hub_primitives::random(&mut later);
        sleep(Duration::from_secs(DAY + u64::from(u16::from_ne_bytes(later)) / 4)).await;
        match next().await {
            Ok(Some(_)) => return,
            Ok(None) => {}
            Err(error) => tracing::warn!("Couldn't check for updates: {error:#}"),
        }
    }
}

/// Puts the newest version in the place of `program`. Who made it is checked on the way.
pub async fn update(program: &Path) -> anyhow::Result<()> {
    let Some((source, release)) = next().await? else { return Ok(()) };
    let folder = program.parent().context("this program is in no folder")?;
    let new = tempfile::tempdir_in(folder)?;
    let (package, unpacked) = (new.path().join("package"), new.path().join("programs"));
    source.fetch(&release.version, &release.package(Part::Relay)?.download, &package, |_| {}).await?;
    let to = unpacked.clone();
    spawn_blocking(move || hub_release::unpack(&package, &to)).await??;
    std::fs::rename(unpacked.join("homehub-relay"), program)?;
    println!("Version {} is installed.", release.version);
    Ok(())
}

async fn next() -> anyhow::Result<Option<(Source, Release)>> {
    if !trusts_somebody() {
        return Ok(None);
    }
    let source: Source = RELEASES.parse()?;
    let (_, release) = source.next(&version(), |sealed| sealed.open()).await?;
    let is_for_us = release.version > version() && release.package(Part::Relay).is_ok();
    Ok(is_for_us.then_some((source, release)))
}
