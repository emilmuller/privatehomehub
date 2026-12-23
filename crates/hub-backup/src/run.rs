use std::{
    collections::{BTreeSet, HashMap, HashSet},
    path::Path,
};

use anyhow::Context;
use hub_blobs::{Archive, BlobId, Candidate, Catalogue, Error, Health, Inventory, Options, Speed, Store};
use hub_protocol::{BackupState, PlaceConfig};
use jiff::{SignedDuration, Timestamp, civil::Date, tz::TimeZone};

use crate::{Backups, settings::Target, snapshot};

/// Every file is read once in this many days, to notice a disk that forgets.
const CHECK_DAYS: i64 = 30;
/// The databases are copied this often, and also whenever files were added or deleted. Without its entry in the
/// database, the backup of a photo is worth nothing.
const SNAPSHOT_AGE: SignedDuration = SignedDuration::from_hours(6);

/// How much of what is normally far away may lie on the hub's disk, in bytes. Enough for the previews of some 30,000
/// photos.
const CACHE: u64 = 10_000_000_000;

/// What this run knows about the files at home.
struct Home<'a> {
    store: &'a Store,
    inventory: Inventory,
    /// Files that need a copy from elsewhere.
    broken: BTreeSet<BlobId>,
    /// The part of the files whose turn it is to be read.
    due: Option<i64>,
}

impl Home<'_> {
    fn is_due(&self, id: &BlobId) -> bool {
        self.due == Some(i64::from(id.as_bytes()[0]) % CHECK_DAYS)
    }
}

impl Backups {
    pub(crate) async fn run(&self) -> anyhow::Result<()> {
        self.ensure_main_connected()?;
        let targets = self.settings().targets.clone();
        let files = &self.0.files;
        let today = Timestamp::now().as_second() / (24 * 60 * 60);
        let is_new_day = self.settings().checked_on != today;
        // Services look after what they keep, and charge for reading it.
        let due = (is_new_day && files.store().is_on_a_disk()).then_some(today % CHECK_DAYS);

        // What is deleted during this run is dealt with in the next one.
        let mut home = Home { store: files.store(), inventory: self.inventory().await?, broken: BTreeSet::new(), due };
        let present: HashSet<BlobId> = home.store.list().await?.into_iter().map(|(id, _)| id).collect();
        // Its disk was not connected when it was deleted.
        for id in home.inventory.deleted.iter().filter(|id| present.contains(id)) {
            home.store.delete(id).await?;
        }
        for Candidate { id, .. } in &home.inventory.blobs {
            if !present.contains(id) || (home.is_due(id) && home.store.check(id).await? != Health::Good) {
                home.broken.insert(*id);
            }
        }

        let newest = |target: &Target| target.state.databases_at.unwrap_or(Timestamp::UNIX_EPOCH);
        let revision = home.inventory.revision();
        let needs_snapshot = |target: &Target| {
            target.revision != revision || Timestamp::now().duration_since(newest(target)) > SNAPSHOT_AGE
        };
        let snapshot = if targets.iter().any(needs_snapshot) {
            Some(snapshot::make(&self.0.data, self.0.snapshots.as_ref(), &self.0.key).await.context("the databases")?)
        } else {
            None
        };

        for mut target in targets {
            let snapshot = snapshot.as_deref().filter(|_| needs_snapshot(&target));
            let result = self.copy_to(&mut target, &mut home, snapshot).await;
            target.state.problem = match result {
                Ok(()) => {
                    target.state.succeeded_at = Some(Timestamp::now());
                    None
                }
                Err(error) => {
                    tracing::warn!("The backup to {} did not finish: {error:#}", target.name);
                    Some(format!("{error:#}"))
                }
            };
            let mut settings = self.settings();
            // The owner may have changed or removed it in the meantime.
            if let Some(kept) = settings.targets.iter_mut().find(|kept| kept.id == target.id) {
                (kept.state, kept.revision, kept.bring_back) = (target.state, target.revision, target.bring_back);
                settings.save(&self.0.data)?;
                self.0.live.tell(hub_live::To::Everyone, crate::TOPIC);
            }
        }

        // Something that was deleted while this ran is not lost.
        let still: HashSet<BlobId> = self.inventory().await?.blobs.into_iter().map(|blob| blob.id).collect();
        home.broken.retain(|id| still.contains(id));
        if !home.broken.is_empty() {
            tracing::error!("{} files are damaged or missing", home.broken.len());
        }
        {
            let mut settings = self.settings();
            settings.lost = home.broken.len() as u64;
            settings.checked_on = today;
            settings.save(&self.0.data)?;
            self.0.live.tell(hub_live::To::Everyone, crate::TOPIC);
        }
        files.redo_previews(&present).await?;
        files.store().tidy_cache(CACHE).await?;
        Ok(())
    }

    async fn copy_to(&self, target: &mut Target, home: &mut Home<'_>, snapshot: Option<&Path>) -> anyhow::Result<()> {
        target.ensure_connected()?;
        if target.place.is_frozen() {
            self.copy_bundles(target, home).await?;
        } else {
            self.copy_files(target, home).await?;
        }
        // Last, so that everything a snapshot mentions is there.
        if let Some(snapshot) = snapshot {
            let catalogue = Catalogue::open(&target.place, self.0.key.clone()).await?;
            let now = Timestamp::now();
            catalogue.put(&now.strftime("%Y-%m-%dT%H-%M-%S").to_string(), snapshot).await?;
            target.state.databases_at = Some(now);
            target.revision = home.inventory.revision();
            for name in superfluous(&catalogue.names().await?, TimeZone::UTC.to_datetime(now).date()) {
                catalogue.delete(&name).await?;
            }
        }
        Ok(())
    }

    async fn copy_files(&self, target: &mut Target, home: &mut Home<'_>) -> anyhow::Result<()> {
        let there = Store::open(&target.place, self.scratch()).await?;
        let mut copies: HashMap<BlobId, u64> = there.list().await?.into_iter().collect();

        for id in home.broken.clone().iter().filter(|id| copies.contains_key(id)) {
            match home.store.repair_from(&there, id).await {
                Ok(()) => {
                    tracing::info!("Repaired {id} from {}", target.name);
                    home.broken.remove(id);
                }
                Err(Error::Mismatch { .. } | Error::NotFound(_)) => {}
                Err(error) => return Err(error.into()),
            }
        }
        // Reading everything again is free on a disk, but not from a service.
        let is_disk = matches!(target.place, PlaceConfig::Folder(_));
        for Candidate { id, .. } in home.inventory.blobs.iter().filter(|blob| !home.broken.contains(&blob.id)) {
            let copied = if !copies.contains_key(id) {
                there.copy_from(home.store, id).await.map(drop)
            } else if is_disk && home.is_due(id) && there.check(id).await? != Health::Good {
                there.repair_from(home.store, id).await
            } else {
                continue;
            };
            match copied {
                Ok(()) => drop(copies.insert(*id, there.sealed_len(id).await?)),
                // Deleted a moment ago, or damaged, which the next check at home finds.
                Err(Error::NotFound(_) | Error::Mismatch { .. }) => {}
                Err(error) => return Err(error.into()),
            }
        }
        for id in home.inventory.deleted.iter().filter(|id| copies.remove(id).is_some()) {
            there.delete(id).await?;
        }
        (target.state.files, target.state.bytes, target.state.waiting) =
            (copies.len() as u64, copies.values().sum(), 0);
        Ok(())
    }

    async fn copy_bundles(&self, target: &mut Target, home: &mut Home<'_>) -> anyhow::Result<()> {
        let mut archive = Archive::open(&target.place, self.0.key.clone(), Options::default()).await?;
        if target.bring_back {
            let plan = archive.plan_restore(home.broken.iter().copied());
            // Asking again does no harm and costs nothing while the files are readable.
            archive.thaw(&plan, 7, Speed::Cheap).await?;
            if archive.still_frozen(&plan).await? == 0 {
                archive.restore(&plan, home.store).await?;
                home.broken.retain(|id| !archive.contains(id));
                target.bring_back = false;
            }
        }
        let good: Vec<Candidate> =
            home.inventory.blobs.iter().filter(|blob| !home.broken.contains(&blob.id)).copied().collect();
        let now = Timestamp::now().as_second() as u64;
        let report = archive.run(home.store, &good, now).await?;
        archive.tidy(home.store, |id| !home.inventory.deleted.contains(id), now).await?;
        target.state = BackupState {
            files: archive.files() as u64,
            bytes: archive.bytes(),
            waiting: report.waiting as u64,
            ..target.state.clone()
        };
        Ok(())
    }
}

/// Which snapshots are not needed any more. All of today's stay, then one for each day of a week, each week of a month
/// and each month of a year. Names start with the date. Anything else is left alone.
fn superfluous(names: &[String], today: Date) -> Vec<String> {
    let mut kept = HashSet::new();
    names
        .iter()
        .rev()
        .filter(|name| {
            let Some(date) = name.get(..10).and_then(|date| date.parse::<Date>().ok()) else { return false };
            let age = (today - date).get_days();
            let week = date.iso_week_date();
            let period = match age {
                ..1 => (*name).clone(),
                1..7 => date.to_string(),
                7..35 => format!("week {} {}", week.year(), week.week()),
                35..366 => format!("month {} {}", date.year(), date.month()),
                _ => return true,
            };
            !kept.insert(period)
        })
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use jiff::{ToSpan, civil::date};

    use super::*;

    #[test]
    fn old_snapshots_thin_out() {
        let today = date(2027, 6, 15);
        let mut names: Vec<String> = vec!["something-else".into()];
        for days in 0..500 {
            let day = today - days.days();
            // As if this had run every day.
            names.insert(0, format!("{day}T03-00-00"));
        }
        names.sort();
        let gone = superfluous(&names, today);
        let left: Vec<_> = names.iter().filter(|name| !gone.contains(name)).collect();
        assert!((20..=26).contains(&left.len()), "{left:?}");
        assert!(left.iter().any(|name| *name == "something-else"));
        assert!(left.iter().any(|name| name.starts_with("2027-06-15")));
        assert!(!left.iter().any(|name| name.starts_with("2026-05")));
    }
}
