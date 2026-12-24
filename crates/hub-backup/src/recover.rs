use std::path::Path;

use anyhow::{Context, ensure};
use hub_blobs::{Catalogue, Error, Key};
use hub_protocol::PlaceConfig;

use crate::{
    main_place::MainPlace,
    settings::{Settings, mark},
    snapshot,
};

/// Brings back a hub into an empty data folder, from any place that holds a backup of it. Returns the name of the
/// snapshot it used, which is the time it was made.
///
/// This brings back the databases and secrets, which is quick. The files follow once the hub runs, because it notices
/// that they are missing. If they were kept with a service, they are still there.
pub async fn recover(data: &Path, place: PlaceConfig, key: Key) -> anyhow::Result<String> {
    for name in ["secrets", "postgres"] {
        ensure!(!data.join(name).exists(), "{} already contains a hub", data.display());
    }
    if let PlaceConfig::Folder(folder) = &place {
        ensure!(mark(&folder.path).is_some(), "there is no backup in {}", folder.path.display());
    }
    std::fs::create_dir_all(data)?;
    let work = tempfile::tempdir_in(data)?;
    let catalogue = Catalogue::open(&place, key).await?;
    let name = catalogue.names().await?.pop().context("there is no complete backup in this place")?;
    let snapshot = work.path().join("snapshot");
    catalogue.get(&name, &snapshot).await.map_err(|error| match error {
        Error::Unsealable => anyhow::anyhow!("this is not the recovery key of this backup"),
        other => other.into(),
    })?;
    let unpacked = work.path().join("hub");
    snapshot::unpack(snapshot, unpacked.clone()).await?;

    // On another computer, the disk may have another name.
    let mut settings = Settings::load(&unpacked)?;
    if let PlaceConfig::Folder(folder) = &place
        && let Some(target) = settings.targets.iter_mut().find(|target| mark(&folder.path) == Some(target.id))
    {
        target.place = place;
    }
    settings.save(&unpacked)?;
    MainPlace::forget_missing_disks(&unpacked)?;
    // The secrets come last: without them, starting this over is still possible.
    for name in ["postgres", "secrets"] {
        if unpacked.join(name).exists() {
            std::fs::rename(unpacked.join(name), data.join(name))?;
        }
    }
    Ok(name)
}
