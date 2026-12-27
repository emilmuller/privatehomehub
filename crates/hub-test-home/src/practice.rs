//! Loses the home and restores it from a backup, to know that everything comes back before a real family needs it.
//!
//! The home is made up, but nothing else is: it is backed up to a folder the way its owner would do it, its hub is
//! turned off, and a new hub without anything becomes the old one with only that folder and the recovery key. Everybody
//! looks at everything before and after. The two halves may happen on different computers.

use std::{fs, net::SocketAddr, path::Path, time::Duration};

use anyhow::{Context, ensure};
use hub_client::{
    Session,
    protocol::{BackupOverview, Folder, NewBackup, PlaceConfig},
};
use hub_server::{Config, Hub};
use serde::{Deserialize, Serialize};

use crate::{
    family::sign_in,
    friends,
    look::{self, Seen},
    mail,
};

/// Long enough for a slow computer that also has previews to make.
const PATIENCE: Duration = Duration::from_secs(10 * 60);

/// How often everybody looks before it counts that something is different.
const TRIES: usize = 4;

/// What is left of the home, apart from its backup.
#[derive(Serialize, Deserialize)]
struct Left {
    recovery_key: String,
    /// What people remember of it.
    seen: Seen,
}

const LEFT: &str = "left.json";
/// What people see after the restore.
const FOUND: &str = "found.json";
const BACKUP: &str = "backup";

/// Backs a home up in an empty folder. After this, the home is only there.
pub async fn lose(hub: Hub, data: &Path, friends: bool, folder: &Path) -> anyhow::Result<()> {
    let is_empty = !folder.exists() || fs::read_dir(folder)?.next().is_none();
    ensure!(is_empty, "{} isn't empty", folder.display());
    fs::create_dir_all(folder.join(BACKUP))?;
    let folder = std::path::absolute(folder)?;
    let bob = sign_in(hub.address, "bob").await?;
    let place = PlaceConfig::Folder(Folder { path: folder.join(BACKUP) });
    bob.add_backup(&NewBackup { name: "Practice".into(), place }).await?;
    finished(&bob).await?;
    tracing::info!("Everybody looks at everything");
    let mut before = everybody(hub.address, friends, &folder).await?;
    let mut tries = 0;
    let overview = loop {
        bob.run_backups().await?;
        let overview = finished(&bob).await?;
        // A new home still has things to do in the background. Only what was the same before and after is in the backup.
        let again = everybody(hub.address, friends, &folder).await?;
        let differences = look::differences(&before, &again);
        if differences.is_empty() {
            break overview;
        }
        differences.iter().for_each(|difference| println!("{difference}"));
        println!("{} things are still changing", differences.len());
        tries += 1;
        ensure!(tries < TRIES, "The home never holds still");
        before = again;
    };
    let state = &overview.backups.first().context("the backup is gone")?.state;
    ensure!(state.problem.is_none() && state.waiting == 0, "The backup didn't work: {state:?}");
    let left = Left { recovery_key: bob.recovery_key().await?.key.expose().to_owned(), seen: before };
    bob.sign_out().await?;
    hub.stop().await?;
    fs::write(folder.join(LEFT), serde_json::to_vec(&left)?)?;
    // Whoever sends mail did not lose anything either.
    fs::copy(data.join(mail::FILE), folder.join(mail::FILE))?;
    tracing::info!("The home is lost with {} files", overview.files);
    Ok(())
}

/// Restores a home that was lost as a new hub, and returns how many things are different there. A backup that is damaged, by
/// a disk or by whoever wants to see what happens then, is one of them.
pub async fn restore(config: &Config, friends: bool, folder: &Path) -> anyhow::Result<usize> {
    let folder = std::path::absolute(folder)?;
    let Left { recovery_key, seen: before } = serde_json::from_slice(&fs::read(folder.join(LEFT))?)?;
    let place = PlaceConfig::Folder(Folder { path: folder.join(BACKUP) });
    let address = config.listen;
    let old = config.data()?;
    let config = Config {
        data: Some(folder.join("hub")),
        // Nobody has to download these a second time.
        postgres_programs: config
            .postgres_programs
            .clone()
            .or_else(|| friends::programs(&old.join("postgres/programs"))),
        models: config.models.clone().or_else(|| Some(old.join("models"))),
        ..config.clone()
    };
    let (restored, _) = hub_server::restore_here(&config, place, &recovery_key).await?;
    let hub = Hub::start(&config).await?;
    let bob = sign_in(address, "bob").await?;
    let overview = finished(&bob).await?;
    bob.sign_out().await?;
    let mut trouble = 0;
    for (count, words) in
        [(restored.damaged.into(), "newer backups are damaged"), (overview.lost, "files didn't come back")]
    {
        if count > 0 {
            println!("{count} {words}");
            trouble += usize::try_from(count)?;
        }
    }

    let mut tries = 0;
    let (after, differences) = loop {
        tracing::info!("Everybody looks once more");
        let after = everybody(hub.address, friends, &folder).await?;
        let differences = look::differences(&before, &after);
        tries += 1;
        // Such as a weather forecast, which nobody saves.
        if differences.is_empty() || tries == TRIES {
            break (after, differences);
        }
    };
    // For whoever wants to know more about a difference than one line.
    fs::write(folder.join(FOUND), serde_json::to_vec(&after)?)?;
    differences.iter().for_each(|difference| println!("{difference}"));
    println!("{} things compared, {} differences", after.len(), differences.len());
    hub.stop().await?;
    Ok(differences.len() + trouble)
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

async fn everybody(hub: SocketAddr, friends: bool, folder: &Path) -> anyhow::Result<Seen> {
    let mut seen = look::look(hub, &["bob", "alice", "emma", "rose"], folder).await?;
    // The friends did not lose anything, but they see a part of this home.
    if friends {
        seen.extend(look::look(friends::address(hub), &["kari", "nils"], folder).await?);
    }
    Ok(seen)
}
