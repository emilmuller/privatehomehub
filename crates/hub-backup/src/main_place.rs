//! Where the files themselves are: in the hub's own folder at first, or wherever the owner moves them.

use std::{
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use anyhow::{Context, bail, ensure};
use futures::StreamExt;
use hub_blobs::{Key, Moved, Store};
use hub_live::To;
use hub_protocol::{FilesHome, Folder, MoveFiles, Moving, PlaceConfig, clean_name};
use serde::{Deserialize, Serialize};
use tokio::sync::Notify;

use crate::{Backups, TOPIC, disks, problem, settings};

/// Next to the settings of the backups, for the same reasons.
const FILE: &str = "secrets/files.json";
/// Lies in every folder but the hub's own.
const MARK: &str = "private-home-hub-files";
/// Room that has to be left on a disk after a move, in bytes.
const ROOM: u64 = 5_000_000_000;

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Places {
    now: Spot,
    /// Where some of the files still are.
    leaving: Option<Spot>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Spot {
    name: String,
    /// `None` is the hub's own folder.
    place: Option<PlaceConfig>,
}

impl Places {
    /// Disks that files are on, but that nobody can reach.
    fn missing_disks(&self) -> Vec<PlaceConfig> {
        let missing =
            [Some(&self.now), self.leaving.as_ref()].into_iter().flatten().filter(|spot| !spot.is_connected());
        missing.filter_map(|spot| spot.place.clone()).collect()
    }
}

impl Default for Spot {
    fn default() -> Self {
        Self { name: "This hub".into(), place: None }
    }
}

impl Spot {
    fn config(&self, data: &Path) -> PlaceConfig {
        self.place.clone().unwrap_or_else(|| PlaceConfig::Folder(Folder { path: data.join("files") }))
    }

    /// The folder it has on a disk that can be unplugged.
    fn folder(&self) -> Option<&Path> {
        match &self.place {
            Some(PlaceConfig::Folder(folder)) => Some(&folder.path),
            _ => None,
        }
    }

    fn is_connected(&self) -> bool {
        self.folder().is_none_or(|folder| folder.join(MARK).exists())
    }

    /// Takes the hub's folder away again, if nothing is left in it.
    fn tidy(&self) {
        let Some(folder) = self.folder() else { return };
        let _ = std::fs::remove_file(folder.join(MARK));
        let blobs = folder.join("blobs");
        // Folders with something in them refuse to be removed.
        for inside in std::fs::read_dir(&blobs).into_iter().flatten().flatten() {
            let _ = std::fs::remove_dir(inside.path());
        }
        for empty in [blobs, folder.join(".partial"), folder.to_owned()] {
            let _ = std::fs::remove_dir(empty);
        }
    }
}

/// Opens the store for everything that anybody keeps in this hub.
pub async fn open_store(data: &Path) -> anyhow::Result<Store> {
    let places: Places = settings::load(data, FILE)?;
    disks::take_back(places.missing_disks()).await;
    if places.now.place.is_none() {
        std::fs::create_dir_all(data.join("files"))?;
    }
    if !places.now.is_connected() {
        tracing::error!("The disk with the files is not connected: {}", places.now.config(data));
    }
    let leaving = places.leaving.map(|spot| spot.config(data));
    Ok(Store::open_main(&places.now.config(data), leaving.as_ref(), data.join("uploads"), data.join("cache")).await?)
}

pub(crate) struct MainPlace {
    places: Mutex<Places>,
    progress: Mutex<Moved>,
    /// Why the files that are still in the old place cannot come over right now.
    problem: Mutex<Option<String>>,
    wake: Notify,
    /// Only one at a time decides where the files are.
    deciding: tokio::sync::Mutex<()>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl MainPlace {
    pub fn open(data: &Path) -> anyhow::Result<Self> {
        Ok(Self {
            places: Mutex::new(settings::load(data, FILE)?),
            progress: Mutex::default(),
            problem: Mutex::default(),
            wake: Notify::new(),
            deciding: tokio::sync::Mutex::default(),
        })
    }

    /// For a hub that was brought back on another computer: what was on a disk that is not here comes from the backup,
    /// into the hub's own folder.
    pub fn forget_missing_disks(data: &Path) -> anyhow::Result<()> {
        let mut places: Places = settings::load(data, FILE)?;
        places.leaving.take_if(|spot| !spot.is_connected());
        if !places.now.is_connected() {
            places.now = Spot::default();
        }
        settings::save(&places, data, FILE)
    }
}

/// Whether two places are the same, or one is inside of the other.
pub(crate) fn overlap(one: &PlaceConfig, other: &PlaceConfig) -> bool {
    let nested = |a: &str, b: &str| {
        let (a, b) = (format!("{}/", a.trim_matches('/')), format!("{}/", b.trim_matches('/')));
        a == "/" || b == "/" || a.starts_with(&b) || b.starts_with(&a)
    };
    match (one, other) {
        (PlaceConfig::Folder(a), PlaceConfig::Folder(b)) => a.path.starts_with(&b.path) || b.path.starts_with(&a.path),
        (PlaceConfig::S3(a), PlaceConfig::S3(b)) => {
            a.endpoint == b.endpoint && a.bucket == b.bucket && nested(&a.prefix, &b.prefix)
        }
        (PlaceConfig::WebDav(a), PlaceConfig::WebDav(b)) => {
            a.url.trim_end_matches('/') == b.url.trim_end_matches('/') && nested(&a.prefix, &b.prefix)
        }
        _ => false,
    }
}

impl Backups {
    /// The folders on disks of this computer that the hub cannot do without: its own, and the one with the files if
    /// that is another one.
    pub fn folders(&self) -> Vec<PathBuf> {
        let places = lock(&self.0.main.places);
        std::iter::once(self.0.data.clone()).chain(places.now.folder().map(Path::to_owned)).collect()
    }

    pub(crate) fn files_home(&self) -> FilesHome {
        let main = &self.0.main;
        let places = lock(&main.places);
        let config = places.now.config(&self.0.data);
        let Moved { done, total } = *lock(&main.progress);
        FilesHome {
            name: places.now.name.clone(),
            place: config.to_string(),
            own: places.now.place.is_none(),
            on_a_disk: matches!(config, PlaceConfig::Folder(_)),
            moving: places.leaving.as_ref().map(|spot| Moving { from: spot.name.clone(), done, total }),
            problem: match places.now.is_connected() {
                true => lock(&main.problem).clone(),
                false => Some("The disk with your files isn't connected".into()),
            },
        }
    }

    /// Where files are kept now.
    pub(crate) fn place_of_files(&self) -> PlaceConfig {
        lock(&self.0.main.places).now.config(&self.0.data)
    }

    pub(crate) fn missing_disks_with_files(&self) -> Vec<PlaceConfig> {
        lock(&self.0.main.places).missing_disks()
    }

    pub(crate) fn ensure_main_connected(&self) -> anyhow::Result<()> {
        ensure!(lock(&self.0.main.places).now.is_connected(), "the disk with the files is not connected");
        Ok(())
    }

    /// Whether files are kept in this place, or were until a moment ago.
    pub(crate) fn is_main(&self, place: &PlaceConfig) -> bool {
        let places = lock(&self.0.main.places);
        [Some(&places.now), places.leaving.as_ref()]
            .into_iter()
            .flatten()
            .any(|spot| overlap(&spot.config(&self.0.data), place))
    }

    /// Whether a disk that breaks would take this folder and something that is nowhere else.
    pub(crate) async fn is_beside(&self, folder: PathBuf) -> anyhow::Result<bool> {
        let mut others = vec![self.0.data.clone()];
        others.extend(lock(&self.0.main.places).now.folder().map(Path::to_owned));
        tokio::task::spawn_blocking(move || {
            for other in others {
                if disks::on_the_same_disk(&folder, &other)? {
                    return Ok(true);
                }
            }
            Ok(false)
        })
        .await?
    }

    /// Keeps the files somewhere else from now on, after making sure that it works. What there is follows by itself.
    pub async fn move_files(&self, to: MoveFiles) -> anyhow::Result<()> {
        let main = &self.0.main;
        let _alone = main.deciding.lock().await;
        let mut new = match to.place {
            Some(place) => Spot { name: clean_name(&to.name)?, place: Some(place) },
            None => Spot::default(),
        };
        settings::ensure_secure(&new.config(&self.0.data))?;
        ensure!(
            !new.config(&self.0.data).is_frozen(),
            "Restoring files from there takes hours. You can use it for backups, but not as the main storage"
        );
        if let Some(PlaceConfig::Folder(folder)) = &mut new.place {
            ensure!(folder.path.is_absolute(), "Enter the full path of the folder");
            if !folder.path.ends_with(disks::FILES) {
                folder.path.push(disks::FILES);
            }
            ensure!(!folder.path.starts_with(&self.0.data), "This folder is inside the hub's own folder");
            disks::take(&folder.path).await?;
        }
        let config = new.config(&self.0.data);
        let (now, is_moving) = {
            let places = lock(&main.places);
            (places.now.clone(), places.leaving.is_some())
        };
        ensure!(!overlap(&now.config(&self.0.data), &config), "Your files are already stored there");
        ensure!(!is_moving, "Your files are still being moved to {}", now.name);
        for target in &self.settings().targets {
            ensure!(
                !overlap(&target.place, &config),
                "Your backup \"{}\" is there. Choose a different place for your files",
                target.name
            );
        }

        if let PlaceConfig::Folder(folder) = &config {
            tokio::fs::create_dir_all(&folder.path).await?;
            let path = folder.path.clone();
            let free = tokio::task::spawn_blocking(move || disks::free(&path)).await??;
            let needed = self.0.files.store().list().await?.iter().map(|(_, len)| len).sum::<u64>();
            if let Some(free) = free {
                let gigabytes = |bytes: u64| bytes.div_ceil(1_000_000_000);
                ensure!(
                    free > needed + ROOM.min(needed / 10),
                    "There isn't enough space. Your files need {} GB, and {} GB are free",
                    gigabytes(needed),
                    free / 1_000_000_000
                );
            }
        }
        self.try_out(&config).await?;
        if let Some(folder) = new.folder() {
            tokio::fs::write(
                folder.join(MARK),
                "The files of a Private Home Hub. Don't change anything in this folder.\n",
            )
            .await?;
        }

        // Written down first. Otherwise nobody would know where new files are if the hub stopped right after this.
        self.settle(Places { now: new, leaving: Some(now.clone()) })?;
        if let Err(error) = self.0.files.store().move_to(&config).await {
            self.settle(Places { now, leaving: None })?;
            bail!(error);
        }
        *lock(&main.progress) = Moved::default();
        *lock(&main.problem) = None;
        main.wake.notify_one();
        Ok(())
    }

    /// Everything goes back to where it was before the move that is going on.
    pub async fn turn_around(&self) -> anyhow::Result<()> {
        let main = &self.0.main;
        let _alone = main.deciding.lock().await;
        let (now, leaving) = {
            let places = lock(&main.places);
            (places.now.clone(), places.leaving.clone())
        };
        let before = leaving.clone().context("Your files have already been moved")?;
        ensure!(before.is_connected(), "The disk with your files isn't connected");
        self.settle(Places { now: before.clone(), leaving: Some(now.clone()) })?;
        if let Err(error) = self.0.files.store().move_to(&before.config(&self.0.data)).await {
            self.settle(Places { now, leaving })?;
            bail!(error);
        }
        *lock(&main.progress) = Moved::default();
        *lock(&main.problem) = None;
        main.wake.notify_one();
        Ok(())
    }

    /// Writes, reads and deletes something, as the hub will do all the time.
    async fn try_out(&self, config: &PlaceConfig) -> anyhow::Result<()> {
        let store = Store::open(config, self.scratch()).await?;
        let (key, words) = (Key::generate()?, b"Is anyone there?");
        let stored = store.put(&key, futures::stream::iter([Ok(words.as_slice().into())]).boxed()).await?;
        let mut read = store.read(&stored.id, &key, 0..u64::MAX).await?;
        let first = read.next().await.context("The hub can't read back what it wrote there")??;
        ensure!(first.as_ref() == words, "The hub read back something different from what it wrote there");
        store.delete(&stored.id).await?;
        Ok(())
    }

    fn settle(&self, places: Places) -> anyhow::Result<()> {
        settings::save(&places, &self.0.data, FILE)?;
        *lock(&self.0.main.places) = places;
        self.0.live.tell(To::Everyone, TOPIC);
        Ok(())
    }

    /// Brings files to where they should be, whenever some are not.
    pub(crate) async fn keep_carrying(&self) {
        /// When the service or the disk may be back.
        const LATER: Duration = Duration::from_secs(60);
        let main = &self.0.main;
        loop {
            if lock(&main.places).leaving.is_none() {
                main.wake.notified().await;
                continue;
            }
            let error = self.carry().await.err();
            let failed = error.is_some();
            *lock(&main.problem) = error.map(|error| {
                tracing::warn!("Moving the files did not finish: {error:#}");
                problem(&error, &self.place_of_files())
            });
            self.0.live.tell(To::Everyone, TOPIC);
            if failed {
                let _ = tokio::time::timeout(LATER, main.wake.notified()).await;
            }
        }
    }

    async fn carry(&self) -> anyhow::Result<()> {
        /// More often, nobody could see a difference.
        const PAUSE: Duration = Duration::from_millis(700);
        let main = &self.0.main;
        self.ensure_main_connected()?;
        let is_there = lock(&main.places).leaving.as_ref().is_none_or(Spot::is_connected);
        ensure!(is_there, "The disk that still has some of your files isn't connected");
        let told = Mutex::new(Instant::now());
        let store = self.0.files.store();
        let damaged = store
            .carry_over(|moved| {
                *lock(&main.progress) = moved;
                let mut told = lock(&told);
                if told.elapsed() > PAUSE {
                    *told = Instant::now();
                    self.0.live.tell(To::Everyone, TOPIC);
                }
            })
            .await?;

        let _alone = main.deciding.lock().await;
        if store.is_moving() {
            // It turned around. There is more to do.
            return Ok(());
        }
        let (now, left) = {
            let mut places = lock(&main.places);
            (places.now.clone(), places.leaving.take())
        };
        self.settle(Places { now, leaving: None })?;
        if damaged == 0
            && let Some(left) = left
        {
            tokio::task::spawn_blocking(move || left.tidy()).await?;
        }
        tracing::info!("All files have moved. {damaged} are damaged and stayed behind");
        let folders: Vec<_> = self
            .settings()
            .targets
            .iter()
            .filter_map(|target| match &target.place {
                PlaceConfig::Folder(folder) => Some((target.id, folder.path.clone())),
                _ => None,
            })
            .collect();
        for (id, folder) in folders {
            let beside = self.is_beside(folder).await?;
            if let Some(target) = self.settings().targets.iter_mut().find(|target| target.id == id) {
                target.beside_the_hub = beside;
            }
        }
        self.settings().save(&self.0.data)?;
        // Brings damaged files back from a copy, if there is one.
        self.run_now();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_inside_of_each_other_are_noticed() {
        let folder = |path: &str| PlaceConfig::Folder(Folder { path: path.into() });
        assert!(overlap(&folder("/mnt/disk"), &folder("/mnt/disk/files")));
        assert!(!overlap(&folder("/mnt/disk"), &folder("/mnt/disk2")));
        let bucket = |bucket: &str, prefix: &str| {
            let s3 = serde_json::json!({
                "kind": "s3", "region": "eu", "bucket": bucket, "prefix": prefix,
                "access_key_id": "", "secret_access_key": "",
            });
            serde_json::from_value::<PlaceConfig>(s3).unwrap()
        };
        assert!(overlap(&bucket("a", ""), &bucket("a", "hub")));
        assert!(!overlap(&bucket("a", "hub/files"), &bucket("a", "hub/backup")));
        assert!(!overlap(&bucket("a", ""), &bucket("b", "")));
    }
}
