//! Loses the home and restores it from a backup, to know that everything comes back before a real family needs it.
//!
//! The home is made up, but nothing else is: it is backed up to a folder the way its owner would do it, its hub is
//! turned off, and a new hub without anything becomes the old one with only that folder and the recovery key. Everybody
//! looks at everything before and after.

use std::{fs, path::Path, time::Duration};

use anyhow::{Context, ensure};
use hub_client::{
    Session,
    protocol::{BackupOverview, Folder, NewBackup, PlaceConfig},
};
use hub_server::{Config, Hub};

use crate::{
    family::sign_in,
    friends,
    look::{self, Seen},
};

/// Long enough for a slow computer that also has previews to make.
const PATIENCE: Duration = Duration::from_secs(10 * 60);

/// Returns the restored hub, and how many things are different there.
pub async fn restore(hub: Hub, config: &Config, folder: &Path) -> anyhow::Result<(Hub, usize)> {
    if folder.exists() {
        fs::remove_dir_all(folder)?;
    }
    let address = hub.address;
    let bob = sign_in(address, "bob").await?;
    let place = PlaceConfig::Folder(Folder { path: folder.join("backup") });
    fs::create_dir_all(folder.join("backup"))?;
    bob.add_backup(&NewBackup { name: "Practice".into(), place: place.clone() }).await?;
    finished(&bob).await?;
    tracing::info!("Everybody looks at everything");
    let before = everybody(&hub, folder).await?;
    // Whatever was still being made in the background until now belongs into the backup, too.
    bob.run_backups().await?;
    let overview = finished(&bob).await?;
    let state = &overview.backups.first().context("the backup is gone")?.state;
    ensure!(state.problem.is_none() && state.waiting == 0, "The backup didn't work: {state:?}");
    let key = bob.recovery_key().await?.key;
    drop(bob);

    tracing::info!("The hub is lost with {} files, and a new one is restored from the backup", overview.files);
    hub.stop().await?;
    let old = config.data()?;
    let config = Config {
        listen: address,
        data: Some(folder.join("hub")),
        // Nobody has to download these a second time.
        postgres_programs: config.postgres_programs.clone().or_else(|| friends::programs(&old.join("postgres/programs"))),
        models: config.models.clone().or_else(|| Some(old.join("models"))),
        ..config.clone()
    };
    let (restored, _) = hub_server::restore_here(&config, place, key.expose()).await?;
    ensure!(restored.damaged == 0, "{} backups are damaged", restored.damaged);
    let hub = Hub::start(&config).await?;
    let bob = sign_in(address, "bob").await?;
    let overview = finished(&bob).await?;
    ensure!(overview.lost == 0, "{} files didn't come back", overview.lost);

    tracing::info!("Everybody looks once more");
    let after = everybody(&hub, folder).await?;
    let differences = look::differences(&before, &after);
    differences.iter().for_each(|difference| println!("{difference}"));
    println!("{} things compared, {} differences", after.len(), differences.len());
    Ok((hub, differences.len()))
}

async fn finished(owner: &Session) -> anyhow::Result<BackupOverview> {
    let finished = async {
        loop {
            let overview = owner.backups().await?;
            if !overview.running {
                return anyhow::Ok(overview);
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    };
    tokio::time::timeout(PATIENCE, finished).await.context("the backup does not finish")?
}

async fn everybody(hub: &Hub, folder: &Path) -> anyhow::Result<Seen> {
    let mut seen = look::look(hub.address, &["bob", "alice", "emma", "rose"], folder).await?;
    // The friends did not lose anything, but they see a part of this home.
    seen.extend(look::look(friends::address(hub.address), &["kari", "nils"], folder).await?);
    Ok(seen)
}
