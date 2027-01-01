//! Copies of the whole hub in places the owner chooses.
//!
//! Every place gets all files, sealed as they are at home, and several times a day a snapshot of all databases and the
//! hub's secrets. So a single place and the recovery key are enough to bring everything back, including who may see what.
//! Places that are quick to read get whole files and also serve to repair damage at home. Frozen ones get bundles.
//!
//! A place belongs to one hub at a time. After a restore there can be two that think it is theirs, the old one and the
//! new one, so every snapshot says in its name which [`Era`] it is from. See `run::turn`.
//!
//! The owner sets this up and holds the recovery key, but never sees names of files that are private to others here.

mod disks;
mod era;
mod main_place;
mod noticing;
mod recovery_key;
mod restore;
mod restore_test;
mod routes;
mod run;
mod settings;
mod smart_home;
mod snapshot;
mod words;

use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{
            AtomicBool,
            Ordering::{Relaxed, SeqCst},
        },
    },
    time::{Duration, Instant},
};

use anyhow::ensure;
use hub_blobs::{Catalogue, Error, Inventory, Key, Ledger, Store, cost};
use hub_files::Files;
use hub_home::Journal;
use hub_live::{Live, To};
use hub_postgres::Snapshots;
use hub_protocol::{
    Backup, BackupOverview, Era, FilesHome, FoundBackup, NewBackup, Offer, PlaceConfig, Returning, clean_name,
};
use jiff::Timestamp;
use parking_lot::{Mutex, MutexGuard};
use tokio::sync::Notify;
use uuid::Uuid;

pub use disks::{Space, free, space};
pub use era::era;
use main_place::MainPlace;
pub use main_place::open_store;
pub use noticing::Watch;
pub use restore::{Opener, finish, prepare, prepared};
pub use routes::router;
use settings::{Settings, Target};
pub use smart_home::settle_smart_home;
pub use words::problem;

/// Cheap to clone.
#[derive(Clone)]
pub struct Backups(Arc<Inner>);

struct Inner {
    /// Has the store with all files, and knows what is behind most of them.
    files: Files,
    /// Who else keeps something there.
    others: Vec<Box<dyn Ledger>>,
    /// `None` if the databases are in a PostgreSQL that somebody else takes care of.
    snapshots: Option<Snapshots>,
    /// Seals the snapshots and says what is in the bundles. On paper it is the recovery key.
    key: Key,
    era: Era,
    data: PathBuf,
    settings: Mutex<Settings>,
    main: MainPlace,
    wake: Notify,
    running: AtomicBool,
    /// Somebody waits for a run to begin, so the one that is going on should come to an end. Until then, it counts as
    /// running: whoever asks right after this must not take the last run for the one they wait for.
    hurry: AtomicBool,
    /// Somebody wants a backup of how everything is right now.
    asked: AtomicBool,
    returning: Mutex<Option<Returning>>,
    live: Live,
    journal: Journal,
    opened: Instant,
}

/// Said whenever the owner's page about backups would look different.
const TOPIC: &str = "backups";

/// The app must not say that a backup goes on after it crashed.
struct NotRunning<'a>(&'a Backups);

impl Drop for NotRunning<'_> {
    fn drop(&mut self) {
        self.0.set_running(false);
    }
}

impl Backups {
    pub fn open(
        data: PathBuf,
        files: Files,
        others: Vec<Box<dyn Ledger>>,
        snapshots: Option<Snapshots>,
        key: Key,
        era: Era,
        live: Live,
        journal: Journal,
    ) -> anyhow::Result<Self> {
        let settings = Mutex::new(Settings::load(&data)?);
        let main = MainPlace::open(&data)?;
        let (wake, running, hurry, asked, returning) = Default::default();
        Ok(Self(Arc::new(Inner {
            files,
            others,
            snapshots,
            key,
            era,
            data,
            settings,
            main,
            wake,
            running,
            hurry,
            asked,
            returning,
            live,
            journal,
            opened: Instant::now(),
        })))
    }

    fn settings(&self) -> MutexGuard<'_, Settings> {
        self.0.settings.lock()
    }

    fn returning(&self) -> MutexGuard<'_, Option<Returning>> {
        self.0.returning.lock()
    }

    /// Keeps all copies up to date, and everything where it should be, for as long as the hub runs.
    pub async fn work(self) {
        tokio::join!(self.keep_copying(), self.keep_carrying());
    }

    async fn keep_copying(&self) {
        let _not_running = NotRunning(self);
        loop {
            // In this order, see `is_running`.
            self.set_running(true);
            self.0.hurry.store(false, SeqCst);
            let is_done = self.run().await.unwrap_or_else(|error| {
                tracing::error!("The backup failed: {error:#}");
                true
            });
            if !is_done || self.0.hurry.load(SeqCst) {
                continue;
            }
            self.set_running(false);
            tokio::select! {
                () = self.test_restores() => self.wait().await,
                // Nobody waits for the end of a test.
                () = self.0.wake.notified() => {}
            }
        }
    }

    /// For the next hour, for somebody who asks for a run, or for a disk that was not connected. Many people connect
    /// theirs for a few minutes only.
    async fn wait(&self) {
        const LOOK: Duration = Duration::from_secs(10);
        let next = Instant::now() + Duration::from_secs(60 * 60);
        let mut away = self.settings().targets.clone();
        away.retain(|target| target.ensure_connected().is_err());
        while Instant::now() < next {
            let is_asked = tokio::time::timeout(LOOK, self.0.wake.notified()).await.is_ok();
            let mut missing: Vec<PlaceConfig> = away.iter().map(|target| target.place.clone()).collect();
            missing.extend(self.missing_disks_with_files());
            if !missing.is_empty() {
                disks::take_back(missing).await;
            }
            if is_asked || away.iter().any(|target| target.ensure_connected().is_ok()) {
                return;
            }
        }
    }

    fn set_running(&self, running: bool) {
        self.0.running.store(running, SeqCst);
        self.0.live.tell(To::Everyone, TOPIC);
    }

    fn is_running(&self) -> bool {
        // The one that somebody waits for begins to run before it stops being waited for.
        self.0.hurry.load(SeqCst) || self.0.running.load(SeqCst)
    }

    /// Copies everything as it is now, also what is only in the databases.
    pub fn back_up_now(&self) {
        self.0.asked.store(true, Relaxed);
        self.run_now();
    }

    /// Does not wait for the next hour.
    fn run_now(&self) {
        self.0.hurry.store(true, SeqCst);
        self.0.live.tell(To::Everyone, TOPIC);
        self.0.wake.notify_one();
    }

    /// Everything that somebody keeps in the store.
    async fn inventory(&self) -> anyhow::Result<Inventory> {
        let mut all = Ledger::inventory(&self.0.files).await.map_err(anyhow::Error::from_boxed)?;
        for other in &self.0.others {
            all = all.join(other.inventory().await.map_err(anyhow::Error::from_boxed)?);
        }
        Ok(all)
    }

    /// Where files are now, and what the places are called that get a copy of everything.
    pub fn places(&self) -> (FilesHome, Vec<String>) {
        (self.files_home(), self.settings().targets.iter().map(|target| target.name.clone()).collect())
    }

    pub async fn overview(&self) -> anyhow::Result<BackupOverview> {
        let inventory = self.inventory().await?;
        let home = self.files_home();
        let settings = self.settings();
        let mut backups: Vec<Backup> = settings.targets.iter().map(Target::show).collect();
        // A hub that was off for a week has only just begun.
        if self.0.opened.elapsed() > Duration::from_secs(24 * 60 * 60) {
            for (target, shown) in settings.targets.iter().zip(&mut backups) {
                if shown.state.problem.is_none() && target.is_stuck(Timestamp::now()) {
                    shown.state.problem = Some("The backup doesn't finish. Restart the hub's computer".into());
                }
            }
        }
        Ok(BackupOverview {
            home,
            running: self.is_running(),
            files: inventory.blobs.len() as u64,
            bytes: inventory.bytes,
            lost: settings.lost,
            returning: *self.returning(),
            backups,
            key_copy: Some(settings.key_copy()),
        })
    }

    /// Adds a place after making sure that it works and does not hold the backup of another hub.
    pub async fn add(&self, new: NewBackup) -> anyhow::Result<Backup> {
        settings::ensure_secure(&new.place)?;
        let mut target = Target::new(clean_name(&new.name)?, new.place);
        ensure!(!self.is_main(&target.place), "Your files are stored there. Choose a different place for the backup");
        if let PlaceConfig::Folder(folder) = &mut target.place {
            ensure!(folder.path.is_absolute(), "Enter the full path of the folder");
            disks::take(&folder.path).await?;
            folder.path = disks::own_folder(&folder.path);
            ensure!(!folder.path.starts_with(&self.0.data), "The hub already uses this folder for its files");
            // A place that already holds this hub's backup keeps being the same place.
            tokio::fs::create_dir_all(&folder.path).await?;
        }
        if let PlaceConfig::Folder(folder) = &target.place {
            target.beside_the_hub = self.is_beside(folder.path.clone()).await?;
        }
        if !target.place.is_frozen() {
            Store::open(&target.place, self.scratch()).await?;
        }
        let catalogue = Catalogue::open(&target.place, self.0.key.clone()).await?;
        let probe = tempfile::NamedTempFile::new()?;
        ensure!(
            !is_of_another_hub(&catalogue, probe.path()).await?,
            "This place already has the backup of another hub"
        );
        catalogue.put("test", probe.path()).await?;
        catalogue.delete("test").await?;
        target.claim().await?;

        let shown = target.show();
        {
            let mut settings = self.settings();
            // Whoever adds a place again has a new password for it, or wants it back from another hub.
            settings.targets.retain(|known| !known.place.is_same_as(&target.place));
            settings.targets.push(target);
            settings.save(&self.0.data)?;
        }
        self.run_now();
        Ok(shown)
    }

    /// Backups on the disks of this computer, for somebody who wants to restore one here. The newest comes first.
    pub async fn found(&self) -> anyhow::Result<Vec<FoundBackup>> {
        disks::backups(&self.0.data).await
    }

    /// Stops copying to a place. What is there stays there.
    pub fn remove(&self, id: Uuid) -> anyhow::Result<bool> {
        let mut settings = self.settings();
        let before = settings.targets.len();
        settings.targets.retain(|target| target.id != id);
        settings.save(&self.0.data)?;
        self.0.live.tell(To::Everyone, TOPIC);
        Ok(settings.targets.len() < before)
    }

    /// What copies would cost, cheapest first. For as much as there is now, or for so many `bytes`.
    pub async fn offers(&self, bytes: Option<u64>) -> anyhow::Result<Vec<Offer>> {
        /// About what a photo from a phone has.
        const USUAL: u64 = 3_000_000;
        let (bytes, files) = match bytes {
            Some(bytes) => (bytes, bytes / USUAL),
            None => {
                let inventory = self.inventory().await?;
                (inventory.bytes, inventory.blobs.len() as u64)
            }
        };
        let mut offers: Vec<_> = cost::TARIFFS
            .iter()
            .filter_map(|tariff| {
                let uploads =
                    if tariff.usable_as_main { files } else { bytes.div_ceil(hub_blobs::Options::default().pack_size) };
                let estimate = tariff.estimate(bytes, uploads)?;
                Some(Offer {
                    id: tariff.id.into(),
                    name: tariff.name.into(),
                    frozen: !tariff.usable_as_main,
                    currency: match tariff.currency {
                        cost::Currency::Usd => "USD".into(),
                        cost::Currency::Eur => "EUR".into(),
                    },
                    per_month: estimate.per_month,
                    first_upload: estimate.first_upload,
                    full_restore: estimate.full_restore,
                })
            })
            .collect();
        offers.sort_by(|a, b| a.per_month.total_cmp(&b.per_month));
        Ok(offers)
    }

    /// Orders lost files out of a frozen place. This costs money, so it only happens when the owner asks for it. They
    /// come home by themselves once they are readable.
    pub fn bring_back(&self, id: Uuid) -> anyhow::Result<bool> {
        let mut settings = self.settings();
        let Some(target) = settings.targets.iter_mut().find(|target| target.id == id) else { return Ok(false) };
        target.bring_back = true;
        settings.save(&self.0.data)?;
        drop(settings);
        self.run_now();
        Ok(true)
    }

    fn scratch(&self) -> PathBuf {
        self.0.data.join("backup")
    }
}

/// Whether none of the snapshots in a place opens with the key of this hub.
async fn is_of_another_hub(catalogue: &Catalogue, probe: &Path) -> anyhow::Result<bool> {
    let mut any = false;
    for name in snapshot::names(catalogue).await?.iter().rev() {
        match catalogue.get(&name.to_string(), probe).await {
            Err(Error::WrongKey) => any = true,
            Ok(()) | Err(Error::Unsealable) => return Ok(false),
            Err(error) => return Err(error.into()),
        }
    }
    Ok(any)
}
