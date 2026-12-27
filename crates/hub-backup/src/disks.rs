//! The disks of the computer, for an owner who does not know what a path is.

use std::{
    io::ErrorKind,
    path::{Path, PathBuf},
};

use anyhow::anyhow;
use hub_blobs::{Catalogue, Key};
use hub_protocol::{Disk, Folder, FoundBackup, PlaceConfig};
use sysinfo::Disks;

use crate::{settings::mark, snapshot};

const FOLDER: &str = "Private Home Hub backup";
/// For the files themselves.
pub const FILES: &str = "Private Home Hub files";
/// Smaller ones belong to the computer itself, such as the one it starts from.
const SMALLEST: u64 = 4_000_000_000;

/// Where in `folder` a backup goes: into a folder of its own, so that it never mixes with what is there already.
pub fn own_folder(folder: &Path) -> PathBuf {
    let is_empty = || std::fs::read_dir(folder).is_ok_and(|mut inside| inside.next().is_none());
    if folder.ends_with(FOLDER) || mark(folder).is_some() || is_empty() {
        folder.to_owned()
    } else {
        folder.join(FOLDER)
    }
}

/// Where the disk that holds `path` begins.
fn disk_of<'a>(all: &'a Disks, path: &Path) -> Option<&'a Path> {
    let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
    // Disks can be mounted inside of others. The longest path is the closest one.
    all.iter()
        .map(|disk| disk.mount_point())
        .filter(|place| std::fs::canonicalize(place).is_ok_and(|place| path.starts_with(place)))
        .max_by_key(|place| place.components().count())
}

/// Whether one broken disk would take both.
pub fn on_the_same_disk(one: &Path, other: &Path) -> anyhow::Result<bool> {
    let all = Disks::new_with_refreshed_list()?;
    Ok(disk_of(&all, one) == disk_of(&all, other))
}

/// How much there is on a disk, in bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Space {
    pub place: PathBuf,
    pub free: u64,
    pub whole: u64,
}

/// The disk that `folder` is on.
pub fn space(folder: &Path) -> anyhow::Result<Option<Space>> {
    let all = Disks::new_with_refreshed_list()?;
    let place = disk_of(&all, folder);
    let disk = all.iter().find(|disk| Some(disk.mount_point()) == place);
    Ok(disk.map(|disk| Space {
        place: disk.mount_point().to_owned(),
        free: disk.available_space(),
        whole: disk.total_space(),
    }))
}

/// How much still fits next to `folder`.
pub fn free(folder: &Path) -> anyhow::Result<Option<u64>> {
    Ok(space(folder)?.map(|space| space.free))
}

/// Where a backup can go, the best place first. `data` is where the hub is.
pub fn disks(data: &Path) -> anyhow::Result<Vec<Disk>> {
    let taken = hub_service::connect_disks();
    let mut found = connected(data, |disk| !disk.is_read_only() && disk.total_space() >= SMALLEST)?;
    let taken = taken.into_iter().filter(|disk| disk.bytes >= SMALLEST).map(|disk| Disk {
        name: disk.name,
        folder: disk.place.join(FOLDER),
        files: disk.place.join(FILES),
        bytes: disk.bytes,
        free: None,
        removable: true,
        holds_the_hub: false,
    });
    found.extend(taken);
    found.sort_by_key(|disk| (disk.holds_the_hub, std::cmp::Reverse(disk.free)));
    Ok(found)
}

/// Before the hub uses a folder that it was given. The disk may have been unplugged and be back, or belong to whoever
/// sits at the computer.
pub async fn take(folder: &Path) -> anyhow::Result<()> {
    let folder = folder.to_owned();
    let taken = tokio::task::spawn_blocking(move || hub_service::take_disk(&folder)).await?;
    // Whoever needs the folder says better what is wrong if there is no such disk.
    taken.or_else(|error| if error.kind() == ErrorKind::NotFound { Ok(()) } else { Err(anyhow!("{error}")) })
}

/// The same for places that somebody misses, which may not be back for a long time.
pub async fn take_back(places: Vec<PlaceConfig>) {
    for place in places {
        if let PlaceConfig::Folder(folder) = place
            && let Err(error) = take(&folder.path).await
        {
            tracing::debug!("{} isn't available: {error}", folder.path.display());
        }
    }
}

fn connected(data: &Path, is_wanted: impl Fn(&sysinfo::Disk) -> bool) -> anyhow::Result<Vec<Disk>> {
    let all = Disks::new_with_refreshed_list()?;
    let home = disk_of(&all, data);
    let mut found: Vec<Disk> = Vec::new();
    for disk in all.iter().filter(|disk| is_wanted(disk)) {
        let place = disk.mount_point();
        let holds_the_hub = home == Some(place);
        if !holds_the_hub && is_part_of_the_system(place) {
            continue;
        }
        let name = disk.name().to_string_lossy();
        let letter = place.to_string_lossy();
        let name = match (cfg!(windows), name.trim()) {
            (true, "") => letter.trim_end_matches('\\').to_owned(),
            (true, name) => format!("{name} ({})", letter.trim_end_matches('\\')),
            // On other systems the name is a device, and the folder has the name that people gave it.
            _ => place.file_name().map_or("This computer".into(), |name| name.to_string_lossy().into_owned()),
        };
        // The hub may write next to its own folder, but often not at the top of the disk it is on.
        let base = if holds_the_hub { data.parent().unwrap_or(place) } else { place };
        found.push(Disk {
            name,
            folder: base.join(FOLDER),
            files: base.join(FILES),
            bytes: disk.total_space(),
            free: Some(disk.available_space()),
            removable: disk.is_removable(),
            holds_the_hub,
        });
    }
    found.sort_by(|a, b| a.folder.cmp(&b.folder));
    found.dedup_by(|a, b| a.folder == b.folder);
    Ok(found)
}

/// Where people can have a backup that they made with another computer: on top of a disk, or in our folder there.
pub async fn backups(data: &Path) -> anyhow::Result<Vec<FoundBackup>> {
    let data = data.to_owned();
    // A disk that sleeps can take seconds to answer.
    let connect = move || {
        hub_service::connect_disks();
        connected(&data, |_| true)
    };
    let disks = tokio::task::spawn_blocking(connect).await??;
    let mut found = Vec::new();
    for disk in disks {
        for folder in [disk.folder.parent().map(Path::to_owned), Some(disk.folder.clone())].into_iter().flatten() {
            if mark(&folder).is_none() {
                continue;
            }
            let place = PlaceConfig::Folder(Folder { path: folder.clone() });
            // The key is not known yet. The names do not need it.
            let names = async { snapshot::names(&Catalogue::open(&place, Key::generate()?).await?).await };
            match names.await {
                Ok(names) => found.extend(names.last().map(|newest| FoundBackup {
                    disk: disk.name.clone(),
                    folder,
                    made: newest.made,
                })),
                Err(error) => tracing::warn!("The backup in {} can't be read: {error:#}", folder.display()),
            }
        }
    }
    found.sort_by_key(|it| std::cmp::Reverse(it.made));
    Ok(found)
}

/// Linux and macOS show a lot that is not a disk to anybody but themselves.
fn is_part_of_the_system(place: &Path) -> bool {
    !cfg!(windows)
        && !["/media", "/mnt", "/run/media", "/Volumes", "/home", "/srv"].iter().any(|it| place.starts_with(it))
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_backup_never_mixes_with_other_files() {
        let folder = tempfile::tempdir().unwrap();
        assert_eq!(super::own_folder(folder.path()), folder.path());
        std::fs::write(folder.path().join("taxes.pdf"), "").unwrap();
        let own = folder.path().join(super::FOLDER);
        assert_eq!(super::own_folder(folder.path()), own);
        assert_eq!(super::own_folder(&own), own);
    }

    #[test]
    fn the_disk_of_the_hub_is_known() {
        let here = std::env::current_dir().unwrap();
        assert!(super::on_the_same_disk(&here, &here.join("src")).unwrap());
        assert!(super::disks(&here).unwrap().iter().filter(|disk| disk.holds_the_hub).count() <= 1);
    }
}
