//! Copies of the whole hub in places the owner chooses.
//!
//! Every place gets all files, sealed as they are at home, and once a day a snapshot of all databases and the hub's
//! secrets. So a single place and the recovery key are enough to bring everything back, including who may see what.
//! Places that are quick to read get whole files and also serve to repair damage at home. Frozen ones get bundles.
//!
//! The owner sets this up and holds the recovery key, but never sees names of files that are private to others here.

mod disks;
mod main_place;
mod recover;
mod routes;
mod run;
mod settings;
mod snapshot;

use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    time::Duration,
};

use anyhow::{Context, ensure};
use hub_blobs::{Catalogue, Error, Inventory, Key, Ledger, Store, cost};
use hub_files::Files;
use hub_live::{Live, To};
use hub_postgres::Snapshots;
use hub_protocol::{Backup, BackupOverview, NewBackup, Offer, PlaceConfig, clean_name};
use tokio::sync::Notify;
use uuid::Uuid;

pub use disks::{Space, free, space};
use main_place::MainPlace;
pub use main_place::open_store;
pub use recover::recover;
pub use routes::router;
use settings::{Settings, Target};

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
    data: PathBuf,
    settings: Mutex<Settings>,
    main: MainPlace,
    wake: Notify,
    running: AtomicBool,
    live: Live,
}

/// Said whenever the owner's page about backups would look different.
const TOPIC: &str = "backups";

impl Backups {
    pub fn open(
        data: PathBuf,
        files: Files,
        others: Vec<Box<dyn Ledger>>,
        snapshots: Option<Snapshots>,
        key: Key,
        live: Live,
    ) -> anyhow::Result<Self> {
        let settings = Mutex::new(Settings::load(&data)?);
        let main = MainPlace::open(&data)?;
        let (wake, running) = Default::default();
        Ok(Self(Arc::new(Inner { files, others, snapshots, key, data, settings, main, wake, running, live })))
    }

    fn settings(&self) -> MutexGuard<'_, Settings> {
        self.0.settings.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Keeps all copies up to date, and everything where it should be, for as long as the hub runs.
    pub async fn work(self) {
        tokio::join!(self.keep_copying(), self.keep_carrying());
    }

    async fn keep_copying(&self) {
        loop {
            self.set_running(true);
            if let Err(error) = self.run().await {
                tracing::error!("The backup failed: {error:#}");
            }
            self.set_running(false);
            let _ = tokio::time::timeout(Duration::from_secs(60 * 60), self.0.wake.notified()).await;
        }
    }

    fn set_running(&self, running: bool) {
        self.0.running.store(running, Relaxed);
        self.0.live.tell(To::Everyone, TOPIC);
    }

    /// Does not wait for the next hour.
    pub fn run_now(&self) {
        // Set here as well, so that whoever asks right after this does not take the last run for this one.
        self.set_running(true);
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

    pub async fn overview(&self) -> anyhow::Result<BackupOverview> {
        let inventory = self.inventory().await?;
        let home = self.files_home();
        let settings = self.settings();
        Ok(BackupOverview {
            home,
            running: self.0.running.load(Relaxed),
            files: inventory.blobs.len() as u64,
            bytes: inventory.bytes,
            lost: settings.lost,
            backups: settings.targets.iter().map(Target::show).collect(),
        })
    }

    /// Adds a place after making sure that it works and does not hold the backup of another hub.
    pub async fn add(&self, new: NewBackup) -> anyhow::Result<Backup> {
        settings::ensure_secure(&new.place)?;
        let mut target = Target::new(clean_name(&new.name)?, new.place);
        ensure!(!self.is_main(&target.place), "Your files are stored there. Choose a different place for the backup");
        if let PlaceConfig::Folder(folder) = &mut target.place {
            ensure!(folder.path.is_absolute(), "Enter the full path of the folder");
            folder.path = disks::own_folder(&folder.path);
            ensure!(!folder.path.starts_with(&self.0.data), "The hub already uses this folder for its files");
            // A place that already holds this hub's backup keeps being the same place.
            tokio::fs::create_dir_all(&folder.path).await.context("The hub has no permission to write there")?;
        }
        if let PlaceConfig::Folder(folder) = &target.place {
            target.beside_the_hub = self.is_beside(folder.path.clone()).await?;
        }
        if !target.place.is_frozen() {
            Store::open(&target.place, self.scratch()).await?;
        }
        let catalogue = Catalogue::open(&target.place, self.0.key.clone()).await?;
        let probe = tempfile::NamedTempFile::new()?;
        if let Some(name) = catalogue.names().await?.last() {
            match catalogue.get(name, probe.path()).await {
                Err(Error::Unsealable) => anyhow::bail!("This place already has the backup of another hub"),
                other => other?,
            }
        }
        catalogue.put("test", probe.path()).await?;
        catalogue.delete("test").await?;
        target.claim().await?;

        let shown = target.show();
        {
            let mut settings = self.settings();
            settings.targets.push(target);
            settings.save(&self.0.data)?;
        }
        self.run_now();
        Ok(shown)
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
