use std::{
    collections::{BTreeSet, HashMap, HashSet},
    io,
    sync::atomic::Ordering::Relaxed,
    time::{Duration, Instant},
};

use anyhow::bail;
use hub_blobs::{Archive, BlobId, Candidate, Catalogue, Error, Health, Inventory, Options, Speed, Store, Trouble};
use hub_home::Entry;
use hub_live::To;
use hub_protocol::{BackupState, Era, PlaceConfig, Returning, notices::NOTICES};
use jiff::{SignedDuration, Timestamp, civil::Date, tz::TimeZone};
use tempfile::TempPath;

use crate::{
    Backups, TOPIC, disks, problem,
    settings::Target,
    snapshot::{self, Name},
};

/// Every file is read once in this many days, to notice a disk that forgets.
const CHECK_DAYS: i64 = 30;
/// The databases are copied this often, and also whenever files were added or deleted. Without its entry in the
/// database, the backup of a photo is worth nothing.
const SNAPSHOT_AGE: SignedDuration = SignedDuration::from_hours(6);
/// A hub that has not written to its backup for so long is gone, because it would have made a snapshot by now.
const GONE: SignedDuration = SignedDuration::from_hours(7);

/// Copying files between home and one place ends after this long, and the next run begins at once. So a first backup that
/// takes days holds up neither the databases nor the other places.
const SLICE: Duration = Duration::from_secs(30 * 60);
/// Progress is not shown more often, because nobody could see a difference.
const PAUSE: Duration = Duration::from_millis(700);
/// Files leave room on a disk for this many snapshots, about as many as [`superfluous`] spares. Otherwise nothing but
/// photos would be copied once a disk is full.
const ROOM_FOR_SNAPSHOTS: u64 = 25;

/// How much of what is normally far away may lie on the hub's disk, in bytes. Enough for the previews of some 30,000
/// photos.
const CACHE: u64 = 10_000_000_000;

/// Whose turn it is to write to a place.
#[derive(Debug, PartialEq)]
enum Turn {
    Ours,
    /// Ours from that moment on, unless the hub before this one writes there until then.
    Later(Timestamp),
    /// Another hub was restored from this one's backup and has taken over.
    Theirs,
}

/// Two hubs would delete each other's files. So the one that was there last goes on, unless the owner chose otherwise.
fn turn(era: &Era, target: &Target, names: &[Name], now: Timestamp) -> Turn {
    match names.last() {
        Some(newest) if newest.era != era.id && !target.is_chosen => {
            let gone = newest.made + GONE;
            match era.before.iter().any(|past| past.id == newest.era) {
                false => Turn::Theirs,
                true if now < gone => Turn::Later(gone),
                true => Turn::Ours,
            }
        }
        _ => Turn::Ours,
    }
}

/// What this run knows about the files at home.
struct Home<'a> {
    store: &'a Store,
    inventory: Inventory,
    /// Files that need a copy from elsewhere.
    broken: BTreeSet<BlobId>,
    /// The part of the files whose turn it is to be read.
    due: Option<i64>,
    /// Somebody wants a snapshot, however new the last one is.
    asked: bool,
    /// What the inventory was like before the snapshot.
    revision: String,
    /// How many files went to the place whose turn it is.
    copied: u64,
    /// Made for the first place that needs it.
    snapshot: Option<anyhow::Result<(Name, TempPath)>>,
    /// Everything that is in the store, whether it still belongs there or not.
    present: HashSet<BlobId>,
    /// Whether there was time to read all files that are due.
    is_checked: bool,
}

impl Home<'_> {
    fn is_due(&self, id: &BlobId) -> bool {
        self.due == Some(i64::from(id.as_bytes()[0]) % CHECK_DAYS)
    }
}

impl Backups {
    /// Finds out what there is to copy, and what is damaged.
    async fn look_at_home(&self, today: i64) -> anyhow::Result<Home<'_>> {
        self.ensure_main_connected()?;
        let files = &self.0.files;
        let is_new_day = self.settings().checked_on != today;
        // Services look after what they keep, and charge for reading it.
        let due = (is_new_day && files.store().is_on_a_disk()).then_some(today % CHECK_DAYS);

        // What is deleted during this run is dealt with in the next one.
        let inventory = self.inventory().await?;
        let revision = inventory.revision();
        let mut home = Home {
            store: files.store(),
            inventory,
            broken: BTreeSet::new(),
            due,
            asked: self.0.asked.swap(false, Relaxed),
            revision,
            copied: 0,
            snapshot: None,
            present: files.store().list().await?.into_iter().map(|(id, _)| id).collect(),
            is_checked: true,
        };
        // Its disk was not connected when it was deleted.
        for id in home.inventory.deleted.iter().filter(|id| home.present.contains(id)) {
            home.store.delete(id).await?;
        }
        for Candidate { id, .. } in &home.inventory.blobs {
            // There is still time for this in the next run.
            home.is_checked &= !self.0.hurry.load(Relaxed);
            let is_damaged = async || Ok::<_, Error>(home.store.check(id).await? != Health::Good);
            if !home.present.contains(id) || (home.is_checked && home.is_due(id) && is_damaged().await?) {
                home.broken.insert(*id);
            }
        }
        Ok(home)
    }

    /// Says at every place that nothing gets there, although it is none of their faults. Whoever looks at the page must
    /// not think that all is well.
    async fn hold_up(&self, error: &anyhow::Error) -> anyhow::Result<()> {
        let problem = format!("The hub can't read its own files. {}", problem(error, &self.place_of_files()));
        let targets = self.settings().targets.clone();
        let mut is_new = false;
        for mut target in targets {
            let before = target.state.clone();
            target.state.problem = Some(problem.clone());
            is_new |= before.problem != target.state.problem;
            self.write_down(&target, &before, 0).await;
        }
        let mut settings = self.settings();
        for target in &mut settings.targets {
            target.state.problem = Some(problem.clone());
        }
        settings.save(&self.0.data)?;
        self.0.live.tell(To::Everyone, TOPIC);
        if is_new {
            self.0.live.tell(To::Everyone, NOTICES);
        }
        Ok(())
    }

    /// Returns whether everything is done. If not, the next run goes on with it.
    pub(crate) async fn run(&self) -> anyhow::Result<bool> {
        let targets = self.settings().targets.clone();
        let files = &self.0.files;
        let today = Timestamp::now().as_second() / (24 * 60 * 60);
        let mut home = match self.look_at_home(today).await {
            Ok(home) => home,
            Err(error) => {
                self.hold_up(&error).await?;
                return Err(error);
            }
        };

        self.show_returning(&home);
        let mut is_done = true;
        for mut target in targets {
            let is_asked_for = target.bring_back;
            let before = target.state.clone();
            home.copied = 0;
            target.state.problem = match self.copy_to(&mut target, &mut home).await {
                Ok(is_all) => {
                    is_done &= is_all;
                    None
                }
                Err(error) => {
                    tracing::warn!("The backup to {} did not finish: {error:#}", target.name);
                    Some(problem(&error, &target.place))
                }
            };
            self.write_down(&target, &before, home.copied).await;
            let mut settings = self.settings();
            // The owner may have changed or removed it in the meantime.
            if let Some(kept) = settings.targets.iter_mut().find(|kept| kept.id == target.id) {
                if kept.state.problem != target.state.problem {
                    self.0.live.tell(To::Everyone, NOTICES);
                }
                (kept.state, kept.revision, kept.is_chosen) = (target.state, target.revision, target.is_chosen);
                kept.beside_the_hub = target.beside_the_hub;
                kept.bring_back &= target.bring_back || !is_asked_for;
                settings.save(&self.0.data)?;
                self.0.live.tell(To::Everyone, TOPIC);
            }
        }
        if is_done {
            *self.returning() = None;
        }

        // Something that was deleted while this ran is not lost.
        let still: HashSet<BlobId> = self.inventory().await?.blobs.into_iter().map(|blob| blob.id).collect();
        home.broken.retain(|id| still.contains(id));
        if is_done && !home.broken.is_empty() {
            tracing::error!("{} files are damaged or missing", home.broken.len());
        }
        {
            let mut settings = self.settings();
            settings.lost = home.broken.len() as u64;
            if home.is_checked {
                settings.checked_on = today;
            }
            settings.save(&self.0.data)?;
            self.0.live.tell(To::Everyone, TOPIC);
        }
        if home.is_checked && home.due.is_some() {
            self.write_down_check(&home).await;
        }
        files.redo_previews(&home.present).await?;
        files.store().tidy_cache(CACHE).await?;
        Ok(is_done)
    }

    /// Says on the page Activity what came of it, if there was something to do.
    async fn write_down(&self, target: &Target, before: &BackupState, copied: u64) {
        let (key, name) = (format!("backup:{}", target.id), &target.name);
        let is_new = copied > 0 || target.state.databases_at != before.databases_at;
        let said = match &target.state.problem {
            None if is_new || before.problem.is_some() => Entry::hub(key, format!("Backed up to {name}")),
            // A disk can be away for weeks.
            Some(problem) if target.ensure_connected().is_err() => {
                if before.problem.as_ref() == Some(problem) {
                    return;
                }
                Entry::hub(key, format!("Backup to {name}")).waiting(problem)
            }
            Some(problem) => {
                let next = Timestamp::now().saturating_add(SignedDuration::from_hours(1)).unwrap_or(Timestamp::MAX);
                Entry::hub(key, format!("Couldn't back up to {name}")).failed(problem).next(next)
            }
            None => return,
        };
        let said = said.because("The hub checks every hour for changes").counting(copied, "file", "files");
        let said = match target.place {
            PlaceConfig::Folder(_) => said,
            _ => said.sent(name, "Encrypted files and databases"),
        };
        self.0.journal.write(None, said).await;
    }

    async fn write_down_check(&self, home: &Home<'_>) {
        let checked = home.inventory.blobs.iter().filter(|blob| home.is_due(&blob.id)).count() as u64;
        if checked == 0 {
            return;
        }
        let said = Entry::hub("check-files", "Checked files for damage")
            .because("Every file is checked once a month")
            .counting(checked, "file", "files");
        let said = match home.broken.len() {
            0 => said,
            1 => said.failed("A file is damaged or missing, and no connected backup has it"),
            lost => said.failed(format!("{lost} files are damaged or missing, and no connected backup has them")),
        };
        self.0.journal.write(None, said).await;
    }

    /// Whether it is time for the next run, for somebody who has copied files since then.
    fn takes_a_break(&self, since: Instant) -> bool {
        since.elapsed() > SLICE || self.0.hurry.load(Relaxed)
    }

    /// How many of the files that are missing at home are back, for the owner's page.
    fn show_returning(&self, home: &Home<'_>) {
        let left = home.broken.len() as u64;
        {
            let mut returning = self.returning();
            // It may take more than one run.
            let total = returning.map_or(left, |before| before.total.max(left));
            *returning = (left > 0).then(|| Returning { done: total - left, total });
        }
        self.0.live.tell(To::Everyone, TOPIC);
    }

    /// How far the copy in this place is. Saved at the end of the run.
    fn show_state(&self, target: &Target) {
        if let Some(shown) = self.settings().targets.iter_mut().find(|shown| shown.id == target.id) {
            shown.state = target.state.clone();
        }
        self.0.live.tell(To::Everyone, TOPIC);
    }

    /// Returns whether everything is there.
    async fn copy_to(&self, target: &mut Target, home: &mut Home<'_>) -> anyhow::Result<bool> {
        target.ensure_connected()?;
        if let PlaceConfig::Folder(folder) = &target.place {
            // After a restore, the hub is on another computer than when somebody added this place.
            target.beside_the_hub = self.is_beside(folder.path.clone()).await?;
        }
        let catalogue = Catalogue::open(&target.place, self.0.key.clone()).await?;
        let names = snapshot::names(&catalogue).await?;
        let turn = match turn(&self.0.era, target, &names, Timestamp::now()) {
            // The owner knows whether the hub before this one is gone.
            Turn::Later(_) if home.asked => Turn::Ours,
            turn => turn,
        };
        let is_ours = turn == Turn::Ours;
        target.state.waits_until = None;
        // First, because copying the files can take days, and without its entry in the database a file is worth nothing.
        // A snapshot may mention files that are not here yet. If the hub is lost now, their names say what is missing.
        let databases = match is_ours {
            true => self.copy_databases(&catalogue, &names, target, home).await,
            false => Ok(()),
        };
        let (is_back, is_copied) = if target.place.is_frozen() {
            let mut archive = Archive::open(&target.place, self.0.key.clone(), Options::default()).await?;
            self.take_out(&mut archive, target, home).await?;
            (true, !is_ours || self.copy_bundles(&mut archive, target, home).await?)
        } else {
            let there = Store::open(&target.place, self.scratch()).await?;
            let copies = there.list().await?.into_iter().collect();
            let is_back = self.repair(&there, &copies, target, home).await?;
            (is_back, !is_ours || self.copy_files(&there, copies, &catalogue, target, home).await?)
        };
        databases?;
        match turn {
            Turn::Ours if is_copied => target.state.succeeded_at = Some(Timestamp::now()),
            Turn::Ours => {}
            // It is not certain yet that everything is copied, so this is no success.
            Turn::Later(from) => target.state.waits_until = Some(from),
            Turn::Theirs => bail!(
                "Another hub was restored from this backup and uses it now. Turn that hub off and add this place again, \
                 or choose a different place"
            ),
        }
        Ok(is_back && is_copied)
    }

    /// Stores a snapshot, unless the last one is still good enough.
    async fn copy_databases(
        &self,
        catalogue: &Catalogue,
        names: &[Name],
        target: &mut Target,
        home: &mut Home<'_>,
    ) -> anyhow::Result<()> {
        let age = Timestamp::now().duration_since(target.state.databases_at.unwrap_or(Timestamp::UNIX_EPOCH));
        if !home.asked && target.revision == home.revision && age <= SNAPSHOT_AGE {
            return Ok(());
        }
        if home.snapshot.is_none() {
            let Backups(inner) = self;
            home.snapshot = Some(snapshot::make(&inner.data, &inner.era, inner.snapshots.as_ref(), &inner.key).await);
            // It mentions files that were added in the meantime.
            home.inventory = self.inventory().await?;
        }
        let (name, file) = match &home.snapshot {
            Some(Ok(snapshot)) => snapshot,
            Some(Err(error)) if Trouble::of(error.as_ref()) == Some(Trouble::Full) => {
                bail!("The hub's own disk is full. Free up some space there")
            }
            Some(Err(error)) => bail!("Couldn't copy the databases: {error:#}"),
            None => return Ok(()),
        };
        // This makes room for the new one. Until that is there, the newest one stays in any case.
        let today = TimeZone::UTC.to_datetime(name.made).date();
        let stays = |old: &&Name| names.last() == Some(old) || target.proven == Some(old.made);
        for old in superfluous(names, today).iter().filter(|old| !stays(old)) {
            catalogue.delete(&old.to_string()).await?;
        }
        catalogue.put(&name.to_string(), file).await?;
        target.state.databases_at = Some(name.made);
        target.revision.clone_from(&home.revision);
        target.is_chosen = false;
        self.show_state(target);
        Ok(())
    }

    /// Gets files that are damaged or missing at home, the newest first, because those are the ones people look for.
    /// Returns whether that is all this place can do.
    async fn repair(
        &self,
        there: &Store,
        copies: &HashMap<BlobId, u64>,
        target: &Target,
        home: &mut Home<'_>,
    ) -> anyhow::Result<bool> {
        let began = Instant::now();
        let mut wanted: Vec<Candidate> = home.inventory.blobs.clone();
        wanted.retain(|blob| home.broken.contains(&blob.id) && copies.contains_key(&blob.id));
        wanted.sort_by_key(|blob| std::cmp::Reverse(blob.added));
        let (missing, mut shown, mut back) = (home.broken.len(), Instant::now(), Vec::new());
        let mut is_all = true;
        for Candidate { id, .. } in wanted {
            if self.takes_a_break(began) {
                is_all = false;
                break;
            }
            match home.store.repair_from(there, &id).await {
                Ok(()) => {
                    home.broken.remove(&id);
                    back.push(id);
                }
                Err(Error::Mismatch { .. } | Error::NotFound(_)) => {}
                Err(error) => return Err(error.into()),
            }
            if shown.elapsed() > PAUSE {
                shown = Instant::now();
                self.show_returning(home);
                self.0.files.are_back(&std::mem::take(&mut back)).await?;
            }
        }
        self.0.files.are_back(&back).await?;
        let restored = missing - home.broken.len();
        if restored > 0 {
            tracing::info!("Restored {restored} files from {}", target.name);
            let said = Entry::hub(format!("repair:{}", target.id), format!("Restored files from {}", target.name))
                .because("They were damaged or missing on the hub")
                .counting(restored as u64, "file", "files");
            self.0.journal.write(None, said).await;
        }
        Ok(is_all)
    }

    /// Returns whether all files are there.
    async fn copy_files(
        &self,
        there: &Store,
        mut copies: HashMap<BlobId, u64>,
        catalogue: &Catalogue,
        target: &mut Target,
        home: &mut Home<'_>,
    ) -> anyhow::Result<bool> {
        for id in home.inventory.deleted.iter().filter(|id| copies.remove(id).is_some()) {
            there.delete(id).await?;
        }
        let mut good: Vec<Candidate> = home.inventory.blobs.clone();
        good.retain(|blob| !home.broken.contains(&blob.id));
        let (old, mut new): (Vec<_>, Vec<_>) = good.into_iter().partition(|blob| copies.contains_key(&blob.id));
        // Nobody else has the photos of today.
        new.sort_by_key(|blob| std::cmp::Reverse(blob.added));

        let mut room = match &target.place {
            PlaceConfig::Folder(folder) => disks::free(&folder.path)?.unwrap_or(u64::MAX),
            _ => u64::MAX,
        };
        let snapshots = catalogue.sizes().await?;
        let largest = snapshots.iter().max().copied().unwrap_or_default();
        room = room.saturating_sub((ROOM_FOR_SNAPSHOTS * largest).saturating_sub(snapshots.iter().sum()));

        let (began, mut shown) = (Instant::now(), Instant::now());
        let (mut copied, mut left) = (Ok(true), new.len() as u64);
        for Candidate { id, .. } in &new {
            if self.takes_a_break(began) {
                copied = Ok(false);
                break;
            }
            let one = async {
                let len = home.store.sealed_len(id).await?;
                if len > room {
                    return Err(Error::Io(io::ErrorKind::StorageFull.into()));
                }
                there.copy_from(home.store, id).await?;
                Ok(len)
            };
            match one.await {
                Ok(len) => {
                    copies.insert(*id, len);
                    room -= len;
                    home.copied += 1;
                }
                // Deleted a moment ago, or damaged, which the next check at home finds.
                Err(Error::NotFound(_) | Error::Mismatch { .. }) => {}
                Err(error) => {
                    copied = Err(error.into());
                    break;
                }
            }
            left -= 1;
            if shown.elapsed() > PAUSE {
                shown = Instant::now();
                target.state.problem = None;
                target.count(&copies, left);
                self.show_state(target);
            }
        }
        target.count(&copies, left);
        // Reading everything again is free on a disk, but not from a service.
        if matches!(copied, Ok(true)) && matches!(target.place, PlaceConfig::Folder(_)) {
            for Candidate { id, .. } in old.iter().filter(|blob| home.is_due(&blob.id)) {
                if there.check(id).await? != Health::Good {
                    match there.repair_from(home.store, id).await {
                        Ok(()) | Err(Error::NotFound(_) | Error::Mismatch { .. }) => {}
                        Err(error) => return Err(error.into()),
                    }
                }
            }
        }
        copied
    }

    /// Gets lost files out of a frozen place, if the owner agreed to pay for it.
    async fn take_out(&self, archive: &mut Archive, target: &mut Target, home: &mut Home<'_>) -> anyhow::Result<()> {
        if target.bring_back {
            let plan = archive.plan_restore(home.broken.iter().copied());
            // Asking again does no harm and costs nothing while the files are readable.
            archive.thaw(&plan, 7, Speed::Cheap).await?;
            if archive.still_frozen(&plan).await? == 0 {
                archive.restore(&plan, home.store).await?;
                let back: Vec<BlobId> = home.broken.extract_if(.., |id| archive.contains(id)).collect();
                self.0.files.are_back(&back).await?;
                target.bring_back = false;
            }
        }
        Ok(())
    }

    /// Returns whether everything is there that is due.
    async fn copy_bundles(
        &self,
        archive: &mut Archive,
        target: &mut Target,
        home: &mut Home<'_>,
    ) -> anyhow::Result<bool> {
        let good: Vec<Candidate> =
            home.inventory.blobs.iter().filter(|blob| !home.broken.contains(&blob.id)).copied().collect();
        let now = Timestamp::now().as_second() as u64;
        let (began, before) = (Instant::now(), archive.files());
        let report = archive.run(home.store, &good, now, || !self.takes_a_break(began)).await?;
        if !report.is_cut_short {
            archive.tidy(home.store, |id| !home.inventory.deleted.contains(id), now).await?;
        }
        home.copied += archive.files().saturating_sub(before) as u64;
        (target.state.files, target.state.bytes, target.state.waiting) =
            (archive.files() as u64, archive.bytes(), report.waiting as u64);
        Ok(!report.is_cut_short)
    }
}

/// Which snapshots are not needed any more. All of today's stay, then one for each day of a week, each week of a month
/// and each month of a year. The oldest come first.
fn superfluous(names: &[Name], today: Date) -> Vec<Name> {
    let mut kept = HashSet::new();
    names
        .iter()
        .rev()
        .filter(|name| {
            let date = TimeZone::UTC.to_datetime(name.made).date();
            let week = date.iso_week_date();
            let period = match (today - date).get_days() {
                ..1 => name.to_string(),
                1..7 => date.to_string(),
                7..35 => format!("week {} {}", week.year(), week.week()),
                35..366 => format!("month {} {}", date.year(), date.month()),
                _ => return true,
            };
            !kept.insert(period)
        })
        .copied()
        .collect()
}

#[cfg(test)]
mod tests {
    use hub_protocol::Folder;
    use jiff::{ToSpan, civil::date};

    use super::*;

    #[test]
    fn old_snapshots_thin_out() {
        let today = date(2027, 6, 15);
        let era = Era::first().id;
        let mut names = Vec::new();
        for days in 0..500 {
            // As if this had run every day.
            let made = TimeZone::UTC.to_timestamp((today - days.days()).at(3, 0, 0, 0)).unwrap();
            names.insert(0, Name { made, era });
        }
        let gone = superfluous(&names, today);
        let left: Vec<_> = names.iter().filter(|name| !gone.contains(name)).map(Name::to_string).collect();
        assert!((19..=25).contains(&left.len()), "{left:?}");
        assert!(left.iter().any(|name| name.starts_with("2027-06-15")));
        assert!(!left.iter().any(|name| name.starts_with("2026-05")));
    }

    #[test]
    fn only_one_of_two_hubs_writes_to_a_place() {
        let at = |hour: i64| Timestamp::from_second(hour * 3600).unwrap();
        let old = Era::first();
        let new = old.clone().after_restore(at(10));
        let mut target = Target::new("Disk".into(), PlaceConfig::Folder(Folder { path: "/media/disk".into() }));
        target.is_chosen = false;
        let by = |era: &Era, hour| Name { made: at(hour), era: era.id };

        // The new hub waits until it is certain that the old one is gone.
        assert_eq!(turn(&new, &target, &[by(&old, 10)], at(11)), Turn::Later(at(17)));
        assert_eq!(turn(&new, &target, &[by(&old, 10), by(&old, 16)], at(18)), Turn::Later(at(23)));
        assert_eq!(turn(&new, &target, &[by(&old, 10)], at(18)), Turn::Ours);
        // Then the old one must not go on, should it come back.
        let both = [by(&old, 10), by(&new, 18)];
        assert_eq!(turn(&new, &target, &both, at(40)), Turn::Ours);
        assert_eq!(turn(&old, &target, &both, at(40)), Turn::Theirs);
        // Unless the owner says so. The other one gives way.
        let chosen = Target { is_chosen: true, ..target.clone() };
        assert_eq!(turn(&old, &chosen, &both, at(40)), Turn::Ours);
        let back = [by(&old, 10), by(&new, 18), by(&old, 40)];
        assert_eq!(turn(&old, &target, &back, at(41)), Turn::Ours);
        assert_eq!(turn(&new, &target, &back, at(41)), Turn::Later(at(47)));
        assert_eq!(turn(&old, &target, &[], at(41)), Turn::Ours);
    }
}
