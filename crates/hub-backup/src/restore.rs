//! Restores a hub from any place that has a backup of it.
//!
//! This brings the databases and the secrets, which is quick. The files follow once the hub runs, because it notices that
//! they are missing. If they were kept with a service, they are still there.
//!
//! Everything is gathered in a folder of its own first and only takes the place of the hub when it is complete. So the
//! power may go out at any moment: afterwards there is either nothing yet, or [`finish`] goes on where it stopped.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use anyhow::{Context, bail, ensure};
use hub_blobs::{Catalogue, Error, Key, Trouble};
use hub_house_line::FROM_BACKUP;
use hub_postgres::{Contents, Engine};
use hub_protocol::{PlaceConfig, RestoreTest, Restored};
use jiff::Timestamp;

use crate::{
    disks, era,
    main_place::{MainPlace, overlap},
    settings::{self, Settings, mark},
    snapshot,
};

const WORK: &str = "restoring";
/// Lies in the work folder once everything is there.
const COMPLETE: &str = "complete";
/// What a hub makes for itself and what does not go with the databases of another one.
const OF_THIS_HUB: &[&str] =
    &["files", "uploads", "cache", "ai-chats", "weather", "backup", "setup-link.txt", "setup-secret.txt"];

/// Folders with something of the home next to programs of this computer, which stay where they are.
const MIXED: &[&str] = &["postgres", "updates"];

/// What it takes to start the databases of a backup.
pub struct Opener {
    /// Where the programs of PostgreSQL are.
    pub programs: PathBuf,
    /// Finds the administrator's password among the secrets of a hub.
    pub password: fn(&Path) -> anyhow::Result<String>,
}

/// Gathers the hub of a backup next to the one in `data`. Until [`finish`], nothing changes for that one.
///
/// Takes the newest snapshot that is not damaged, and whose databases start and can be read. Fails with
/// [`Error::WrongKey`] if there is none that this key opens.
pub async fn prepare(data: &Path, mut place: PlaceConfig, key: Key, opener: &Opener) -> anyhow::Result<Restored> {
    if let PlaceConfig::Folder(folder) = &mut place {
        ensure!(folder.path.is_absolute(), "Enter the full path of the folder");
        disks::take(&folder.path).await?;
        // People choose the disk, and not the folder on it.
        folder.path = disks::own_folder(&folder.path);
        ensure!(mark(&folder.path).is_some(), "There's no backup in {}", folder.path.display());
    }
    settings::ensure_secure(&place)?;
    let work = data.join(WORK);
    remove(&work)?;
    fs::create_dir_all(&work).with_context(|| format!("{} can't be created", work.display()))?;
    let restored = gather(&work, place, key, opener).await;
    if restored.is_err() {
        remove(&work)?;
    }
    restored
}

async fn gather(work: &Path, place: PlaceConfig, key: Key, opener: &Opener) -> anyhow::Result<Restored> {
    let hub = work.join("hub");
    let (about, contents, damaged) = unpack_newest(work, &hub, &place, key, opener).await?;

    let mut settings = Settings::load(&hub)?;
    // Whoever is here has the recovery key, and has found this place.
    let mut used = Vec::new();
    for target in &mut settings.targets {
        // On another computer, the disk may have another name. A service may have a new password.
        let is_this = match &place {
            PlaceConfig::Folder(folder) => mark(&folder.path) == Some(target.id),
            service => overlap(&target.place, service),
        };
        if is_this {
            target.place = place.clone();
        }
        // The hub this one takes over from may still run.
        target.is_chosen = false;
        target.revision.clear();
        if is_this {
            used.push(target.id);
            // No test could show better that this backup works.
            target.note_test(RestoreTest {
                at: Timestamp::now(),
                made: about.made,
                tables: contents.tables,
                rows: contents.rows,
                files: 0,
                problem: None,
            });
        }
    }
    settings.note_copy(Timestamp::now(), used);
    settings.save(&hub)?;
    MainPlace::forget_missing_disks(&hub)?;
    settings::save(&about.era.after_restore(about.made), &hub, era::FILE)?;
    snapshot::settle(&hub)?;
    fs::write(work.join(COMPLETE), "")?;
    snapshot::settle(work)?;
    Ok(Restored { made: about.made, damaged })
}

/// Also says how many newer ones are damaged.
async fn unpack_newest(
    work: &Path,
    hub: &Path,
    place: &PlaceConfig,
    key: Key,
    opener: &Opener,
) -> anyhow::Result<(snapshot::About, Contents, u32)> {
    let catalogue = Catalogue::open(place, key).await?;
    let names = snapshot::names(&catalogue).await?;
    ensure!(!names.is_empty(), "There's no complete backup in this place yet");
    let file = work.join("snapshot");
    let (mut damaged, mut other_key, mut unreadable) = (0u32, 0u32, 0u32);
    for name in names.iter().rev() {
        let about = match catalogue.get(&name.to_string(), &file).await {
            Ok(()) => snapshot::about(&file),
            // A disk that is about to fail may still give away an older one. A service that is not there has none.
            Err(error @ (Error::Service(_) | Error::Http(_))) if !matches!(place, PlaceConfig::Folder(_)) => {
                return Err(error.into());
            }
            Err(error) => {
                other_key += u32::from(matches!(error, Error::WrongKey));
                Err(error.into())
            }
        };
        let unpacked = match about {
            Ok(about) if about.version > hub_release::version() => bail!(
                "This backup is from version {}, and this hub has version {}. Install the latest version, then try again",
                about.version,
                hub_release::version()
            ),
            Ok(about) => match snapshot::unpack(file.clone(), hub.to_owned()).await {
                Ok(()) => {
                    // Otherwise, a disk may be full of what is in there twice.
                    fs::remove_file(&file)?;
                    let opened = open(hub, opener).await;
                    unreadable += u32::from(opened.is_err());
                    opened.map(|contents| (about, contents))
                }
                Err(error) => Err(error),
            },
            Err(error) => Err(error),
        };
        match unpacked {
            Ok((about, contents)) => return Ok((about, contents, damaged)),
            // It says nothing about the snapshot.
            Err(error) if Trouble::of(error.as_ref()) == Some(Trouble::Full) => {
                bail!("The hub's own disk is full. Free up some space there, then try again")
            }
            Err(error) => {
                tracing::warn!("The backup from {} can't be used: {error:#}", name.made);
                damaged += 1;
                remove(hub)?;
            }
        }
    }
    if other_key == names.len() as u32 {
        return Err(Error::WrongKey).context(
            "This recovery key doesn't open the backup. Either it's from a different hub, or the backup is damaged",
        );
    }
    // That can also be about this computer.
    ensure!(unreadable == 0, "The databases in the backup don't start on this computer. The hub's log says why");
    bail!("The backup is damaged")
}

/// Starts the databases of a hub that was just unpacked, and reads everything in them.
async fn open(hub: &Path, opener: &Opener) -> anyhow::Result<Contents> {
    let databases = hub.join("postgres");
    // This hub had a PostgreSQL that somebody else takes care of.
    if !databases.exists() {
        return Ok(Contents::default());
    }
    Engine::try_out(&databases, &opener.programs, &(opener.password)(hub)?).await
}

/// Where a hub that [`prepare`] has gathered waits.
pub fn prepared(data: &Path) -> PathBuf {
    data.join(WORK).join("hub")
}

/// Puts a hub that [`prepare`] has gathered in the place of the one in `data`, which must not run. False if there is
/// none. Every start of a hub begins with this.
pub fn finish(data: &Path) -> anyhow::Result<bool> {
    let work = data.join(WORK);
    if !work.join(COMPLETE).exists() {
        return Ok(false);
    }
    for name in OF_THIS_HUB {
        remove(&data.join(name))?;
    }
    let hub = prepared(data);
    for inside in MIXED.iter().chain(&["."]) {
        let (from, to) = (hub.join(inside), data.join(inside));
        if !from.exists() {
            continue;
        }
        fs::create_dir_all(&to)?;
        for entry in fs::read_dir(&from)? {
            let name = entry?.file_name();
            if !MIXED.iter().any(|mixed| name == *mixed) {
                // The one that is there now may be running, see `smart_home`.
                let place =
                    to.join(if name == hub_house_line::FOLDER { FROM_BACKUP.as_ref() } else { name.as_os_str() });
                remove(&place)?;
                fs::rename(from.join(&name), place)?;
            }
        }
    }
    remove(&work)?;
    tracing::info!("The restored hub is in place");
    Ok(true)
}

pub(crate) fn remove(path: &Path) -> anyhow::Result<()> {
    let removed = match fs::symlink_metadata(path) {
        Ok(it) if it.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(error) => Err(error),
    };
    match removed {
        Err(error) if error.kind() != io::ErrorKind::NotFound => {
            Err(error).with_context(|| format!("{} can't be removed", path.display()))
        }
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use hub_protocol::{Era, Folder};
    use tempfile::TempDir;
    use uuid::Uuid;

    use super::*;
    use crate::settings::Target;

    /// A disk with backups of a hub whose only secret says when each was made.
    struct Backup {
        disk: TempDir,
        key: Key,
        names: Vec<snapshot::Name>,
    }

    impl Backup {
        fn place(&self) -> PlaceConfig {
            PlaceConfig::Folder(Folder { path: self.disk.path().into() })
        }

        async fn of(days: &[&str]) -> Self {
            let (home, disk, key, era) =
                (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap(), Key::generate().unwrap(), Era::first());
            fs::create_dir(home.path().join("secrets")).unwrap();
            // Nothing makes this smaller, so a snapshot has more than one piece.
            let noise: Vec<u8> = (0..40_000).flat_map(|_| Uuid::new_v4().into_bytes()).collect();
            fs::write(home.path().join("secrets/noise"), noise).unwrap();
            fs::create_dir_all(home.path().join("tailscale/certs")).unwrap();
            fs::create_dir(home.path().join("updates")).unwrap();
            let web_address =
                ["tailscale/tailscaled.state", "tailscale/certs/home.crt", "tailscale/tailscaled.log1.txt"];
            for file in web_address.iter().chain(&["updates/book.json", "updates/this.json"]) {
                fs::write(home.path().join(file), file).unwrap();
            }
            fs::write(home.path().join("secrets/.tmp1"), "half of it").unwrap();
            let target = Target::new("Disk".into(), PlaceConfig::Folder(Folder { path: "/media/old-name".into() }));
            fs::write(disk.path().join("private-home-hub-backup"), target.id.to_string()).unwrap();
            Settings { targets: vec![target], ..Settings::default() }.save(home.path()).unwrap();
            let mut backup = Self { disk, key, names: vec![] };
            let catalogue = Catalogue::open(&backup.place(), backup.key.clone()).await.unwrap();
            for day in days {
                fs::write(home.path().join("secrets/day"), day).unwrap();
                let (name, file) = snapshot::make(home.path(), &era, None, &backup.key).await.unwrap();
                let name = snapshot::Name { made: format!("{day}T03:00:00Z").parse().unwrap(), ..name };
                catalogue.put(&name.to_string(), &file).await.unwrap();
                backup.names.push(name);
            }
            backup
        }

        /// Changes some bytes in the middle, or at the very beginning.
        fn damage(&self, index: usize, at_the_start: bool) {
            let path = self.disk.path().join("catalogue").join(self.names[index].to_string());
            let mut content = fs::read(&path).unwrap();
            let at = if at_the_start { 40 } else { content.len() - 20 };
            content[at] ^= 0xff;
            fs::write(path, content).unwrap();
        }
    }

    /// There are no databases here.
    fn opener() -> Opener {
        Opener { programs: PathBuf::new(), password: |_| Ok(String::new()) }
    }

    fn day(data: &Path) -> String {
        fs::read_to_string(data.join("secrets/day")).unwrap()
    }

    #[tokio::test]
    async fn the_newest_backup_that_is_not_damaged_comes_back() {
        let backup = Backup::of(&["2026-12-22", "2026-12-23", "2026-12-24"]).await;
        let data = tempfile::tempdir().unwrap();
        fs::create_dir(data.path().join("updates")).unwrap();
        for file in ["updates/book.json", "updates/newest.json"] {
            fs::write(data.path().join(file), "from the new hub").unwrap();
        }
        let restore = async |key: &Key| {
            let restored =
                prepare(data.path(), backup.place(), key.clone(), &opener()).await.map_err(|error| error.to_string());
            assert_eq!(finish(data.path()).unwrap(), restored.is_ok());
            assert!(!data.path().join(WORK).exists());
            restored
        };
        assert_eq!(restore(&backup.key).await.unwrap().damaged, 0);
        assert_eq!(day(data.path()), "2026-12-24");
        // It keeps its address on the internet and whether it updates by itself, and nothing that is only of use on the old
        // computer.
        for (file, is_back) in [
            ("tailscale/tailscaled.state", true),
            ("tailscale/certs/home.crt", true),
            ("tailscale/tailscaled.log1.txt", false),
            ("secrets/.tmp1", false),
            ("updates/book.json", true),
            ("updates/this.json", false),
        ] {
            assert_eq!(fs::read_to_string(data.path().join(file)).ok(), is_back.then(|| file.to_owned()));
        }
        assert!(data.path().join("updates/newest.json").exists(), "the new computer keeps its programs");
        // The disk has another name here, and everyone can tell that the hub went back.
        let settings = Settings::load(data.path()).unwrap();
        assert!(settings.targets[0].place.is_same_as(&backup.place()) && !settings.targets[0].is_chosen);
        assert_eq!(era::era(data.path()).unwrap().before.len(), 1);

        backup.damage(2, false);
        assert_eq!(restore(&backup.key).await.unwrap().damaged, 1);
        assert_eq!(day(data.path()), "2026-12-23");
        backup.damage(1, true);
        assert_eq!(restore(&backup.key).await.unwrap().damaged, 2);
        assert_eq!(day(data.path()), "2026-12-22");

        let other = Key::generate().unwrap();
        assert!(restore(&other).await.unwrap_err().starts_with("This recovery key doesn't open the backup."));
        backup.damage(0, false);
        assert_eq!(restore(&backup.key).await.unwrap_err(), "The backup is damaged");
        assert_eq!(day(data.path()), "2026-12-22", "a restore that fails changes nothing");
    }

    #[tokio::test]
    async fn the_power_may_go_out_at_any_moment() {
        let backup = Backup::of(&["2026-12-24"]).await;
        let data = tempfile::tempdir().unwrap();
        let begin = async || {
            for old in ["secrets", "files", "postgres/data-19"] {
                fs::create_dir_all(data.path().join(old)).unwrap();
                fs::write(data.path().join(old).join("old"), "").unwrap();
            }
            fs::create_dir_all(data.path().join("postgres/programs")).unwrap();
            prepare(data.path(), backup.place(), backup.key.clone(), &opener()).await.unwrap();
            fs::create_dir_all(prepared(data.path()).join("postgres/data-19")).unwrap();
            fs::write(prepared(data.path()).join("postgres/data-19/new"), "").unwrap();
        };
        let is_restored = || {
            assert_eq!(day(data.path()), "2026-12-24");
            assert!(data.path().join("postgres/data-19/new").exists());
            assert!(data.path().join("postgres/programs").exists(), "they need not be downloaded again");
            for gone in ["secrets/old", "files", "postgres/data-19/old", WORK] {
                assert!(!data.path().join(gone).exists(), "{gone}");
            }
        };

        // While it still gathers: the hub that was there is as it was.
        begin().await;
        fs::remove_file(data.path().join(WORK).join(COMPLETE)).unwrap();
        assert!(!finish(data.path()).unwrap());
        assert!(data.path().join("secrets/old").exists());

        // After some of it has moved already.
        for moved in [&["postgres/data-19"][..], &["secrets"], &["postgres/data-19", "secrets", "era.json"]] {
            begin().await;
            for name in moved {
                remove(&data.path().join(name)).unwrap();
                fs::rename(prepared(data.path()).join(name), data.path().join(name)).unwrap();
            }
            assert!(finish(data.path()).unwrap());
            is_restored();
            assert!(!finish(data.path()).unwrap());
        }
    }
}
