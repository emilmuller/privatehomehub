//! Restores every backup from time to time, next to the hub. Nobody should find out that a backup doesn't work on the day
//! they need it.
//!
//! It goes the way it would after a loss: the newest snapshot comes back from its place, the recovery key opens it, and a
//! PostgreSQL that starts from it reads every row of every table. Some of the files come back as well. Nothing of this
//! touches the hub, and nothing of it stays.

use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    time::SystemTime,
};

use anyhow::ensure;
use hub_blobs::{BlobId, Catalogue, Error, Health, Store, Trouble};
use hub_home::Entry;
use hub_live::To;
use hub_postgres::Snapshots;
use hub_protocol::{PlaceConfig, RestoreTest, notices::NOTICES};
use jiff::{SignedDuration, Timestamp};
use uuid::Uuid;

use crate::{
    Backups, TOPIC, disks, problem,
    settings::{Settings, Target},
    smart_home, snapshot,
};

const DAY: SignedDuration = SignedDuration::from_hours(24);
const WEEK: SignedDuration = SignedDuration::from_hours(7 * 24);
/// Most services charge for what comes back from them.
const MONTH: SignedDuration = SignedDuration::from_hours(30 * 24);

/// So many files come back each time, but no more bytes than this. Every file on a disk is read once a month anyway.
const FILES: usize = 20;
const BYTES: u64 = 200_000_000;

/// What the hub itself may need meanwhile.
const RESERVE: u64 = 1_000_000_000;

const FOLDER: &str = "restore-test-";

/// How it went.
enum Outcome {
    Tested(RestoreTest),
    /// There was no way to find out, and why. That says nothing about the backup.
    Untested(String),
}

impl Target {
    fn is_test_due(&self, now: Timestamp) -> bool {
        let Some(copied) = self.state.databases_at else { return false };
        let every = if matches!(self.place, PlaceConfig::Folder(_)) { WEEK } else { MONTH };
        // Whoever waits for another hub to be gone has not written anything yet.
        self.state.waits_until.is_none()
            && self.state.problem.is_none()
            && match &self.state.tested {
                None => true,
                // The one that did not work is still the newest until the next run. If the next ones don't work either, there
                // is no point in fetching one every hour.
                Some(test) if test.problem.is_some() => {
                    copied > test.made && (self.failed_tests < 3 || now.duration_since(test.at) > DAY)
                }
                Some(test) => now.duration_since(test.at) > every,
            }
    }
}

impl Backups {
    /// Tests every backup whose turn it is. This can end at any moment, for example because somebody wants a backup now.
    pub(crate) async fn test_restores(&self) {
        let Some(snapshots) = &self.0.snapshots else { return };
        let due: Vec<Target> = {
            let settings = self.settings();
            let is_due = |target: &&Target| target.is_test_due(Timestamp::now()) && target.ensure_connected().is_ok();
            settings.targets.iter().filter(is_due).cloned().collect()
        };
        for target in due {
            self.clear_tests(snapshots).await;
            let outcome = match self.test_restore(&target, snapshots).await {
                Ok(outcome) => outcome,
                Err(error) => {
                    tracing::warn!("Couldn't test the backup to {}: {error:#}", target.name);
                    Outcome::Untested(problem(&error, &target.place))
                }
            };
            self.clear_tests(snapshots).await;
            if let Err(error) = self.note_test(&target, outcome).await {
                tracing::error!("Couldn't save how the test of a backup went: {error:#}");
            }
        }
    }

    /// Removes what a test has left that did not come to its end.
    async fn clear_tests(&self, snapshots: &Snapshots) {
        for entry in fs::read_dir(self.scratch()).into_iter().flatten().flatten() {
            if !entry.file_name().to_string_lossy().starts_with(FOLDER) {
                continue;
            }
            let path = entry.path();
            let cleared = async {
                snapshots.halt(&databases(&path)).await?;
                Ok(tokio::fs::remove_dir_all(&path).await?)
            };
            if let Err(error) = cleared.await as anyhow::Result<()> {
                tracing::warn!("{} can't be removed: {error:#}", path.display());
            }
        }
    }

    async fn test_restore(&self, target: &Target, snapshots: &Snapshots) -> anyhow::Result<Outcome> {
        let catalogue = Catalogue::open(&target.place, self.0.key.clone()).await?;
        let names = snapshot::names(&catalogue).await?;
        let Some(name) = names.iter().rev().find(|name| name.era == self.0.era.id) else {
            return Ok(Outcome::Untested("There's no complete backup in this place yet".into()));
        };
        // The snapshot, what comes out of it, and what PostgreSQL adds when it starts.
        let largest = catalogue.sizes().await?.into_iter().max().unwrap_or_default();
        let needed = largest + snapshots.bytes().await? * 5 / 4 + RESERVE;
        if disks::free(&self.0.data)?.is_some_and(|free| free < needed) {
            let size = hub_words::size(needed as i64);
            return Ok(Outcome::Untested(format!("There isn't enough free space on the hub. A test needs {size}")));
        }

        let mut test =
            RestoreTest { at: Timestamp::now(), made: name.made, tables: 0, rows: 0, files: 0, problem: None };
        let folder = self.scratch().join(format!("{FOLDER}{}", Uuid::new_v4().simple()));
        create_private(&folder)?;
        let file = folder.join("snapshot");
        match catalogue.get(&name.to_string(), &file).await {
            Ok(()) => {}
            Err(error @ (Error::WrongKey | Error::Unsealable)) => {
                tracing::error!("The backup from {} in {} is damaged: {error}", name.made, target.name);
                test.problem = Some("The latest backup is damaged".into());
                return Ok(Outcome::Tested(test));
            }
            Err(error) => return Err(error.into()),
        }
        match restore(file, &folder, snapshots).await {
            Ok(contents) => (test.tables, test.rows) = (contents.tables, contents.rows),
            Err(error) if Trouble::of(error.as_ref()) == Some(Trouble::Full) => {
                return Ok(Outcome::Untested("There isn't enough free space on the hub".into()));
            }
            Err(error) => {
                tracing::error!("The backup from {} in {} can't be restored: {error:#}", name.made, target.name);
                test.problem = Some("The databases in the latest backup can't be restored".into());
                return Ok(Outcome::Tested(test));
            }
        }
        let (unpacked, data, key) = (folder.join("hub"), self.0.data.clone(), self.0.key.clone());
        let made = SystemTime::try_from(name.made)?;
        let checked = tokio::task::spawn_blocking(move || smart_home::check(&unpacked, &data, made, &key)).await?;
        if let Err(error) = checked {
            tracing::error!("The backup from {} in {} has no good smart home: {error:#}", name.made, target.name);
            test.problem = Some("The smart home in the latest backup can't be restored".into());
            return Ok(Outcome::Tested(test));
        }
        // Whatever is frozen takes hours to come back, and costs extra.
        if !target.place.is_frozen() {
            let damaged;
            (test.files, damaged) = self.test_files(target).await?;
            test.problem = match damaged {
                0 => None,
                1 => Some("A file in this backup was damaged. The hub replaced it".into()),
                _ => Some(format!("{damaged} files in this backup were damaged. The hub replaced them")),
            };
        }
        test.at = Timestamp::now();
        Ok(Outcome::Tested(test))
    }

    /// Reads some of the files, others each time. Returns how many, and how many of them were damaged.
    async fn test_files(&self, target: &Target) -> anyhow::Result<(u64, u64)> {
        let there = Store::open(&target.place, self.scratch()).await?;
        let mut copies = there.list().await?;
        let known: HashSet<BlobId> = self.inventory().await?.blobs.into_iter().map(|blob| blob.id).collect();
        copies.retain(|(id, _)| known.contains(id));
        // They are called after their content, so the next ones after any point are as good as drawn by lot.
        copies.sort_unstable();
        let start = BlobId::of(Uuid::new_v4().as_bytes());
        let first = copies.partition_point(|(id, _)| *id < start);
        copies.rotate_left(first);
        let (mut files, mut bytes, mut damaged) = (0, 0, 0);
        for (id, size) in copies {
            if files as usize == FILES {
                break;
            }
            if bytes + size > BYTES {
                continue;
            }
            files += 1;
            bytes += size;
            if there.check(&id).await? != Health::Good {
                damaged += 1;
                match there.repair_from(self.0.files.store(), &id).await {
                    Ok(()) | Err(Error::NotFound(_) | Error::Mismatch { .. }) => {}
                    Err(error) => return Err(error.into()),
                }
            }
        }
        Ok((files, damaged))
    }

    async fn note_test(&self, target: &Target, outcome: Outcome) -> anyhow::Result<()> {
        let key = format!("restore-test:{}", target.id);
        let said = Entry::hub(key, format!("Tested restoring from {}", target.name));
        let said = match &outcome {
            Outcome::Tested(RestoreTest { problem: Some(problem), .. }) => said.failed(problem),
            Outcome::Tested(test) => said.counting(test.rows, "row", "rows"),
            Outcome::Untested(why) => said.waiting(why),
        };
        let is_disk = matches!(target.place, PlaceConfig::Folder(_));
        let why = if is_disk { "The hub does this once a week" } else { "The hub does this once a month" };
        {
            let mut settings = self.settings();
            // The owner may have removed it in the meantime.
            let Some(kept) = settings.targets.iter_mut().find(|kept| kept.id == target.id) else { return Ok(()) };
            let is_news = kept.state.untested.is_none();
            match outcome {
                Outcome::Tested(test) => kept.note_test(test),
                Outcome::Untested(why) => {
                    kept.state.untested = Some(why);
                    // It tries again every hour, and nobody wants to read that.
                    if !is_news {
                        return Ok(());
                    }
                }
            }
            settings.save(&self.0.data)?;
        }
        self.0.live.tell(To::Everyone, TOPIC);
        self.0.live.tell(To::Everyone, NOTICES);
        self.0.journal.write(None, said.because(why)).await;
        Ok(())
    }
}

impl Target {
    pub(crate) fn note_test(&mut self, test: RestoreTest) {
        self.state.untested = None;
        if test.problem.is_some() {
            self.failed_tests += 1;
            // Then the next run makes a new one.
            self.revision.clear();
        } else {
            self.failed_tests = 0;
            self.proven = Some(test.made);
        }
        self.state.tested = Some(test);
    }
}

/// Nobody else on this computer may look into it. On Windows, the hub's own folder takes care of that.
fn create_private(folder: &Path) -> std::io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(folder)
}

/// Where the databases of a hub are that was unpacked for a test.
fn databases(folder: &Path) -> PathBuf {
    folder.join("hub/postgres")
}

async fn restore(file: PathBuf, folder: &Path, snapshots: &Snapshots) -> anyhow::Result<hub_postgres::Contents> {
    snapshot::about(&file)?;
    let hub = folder.join("hub");
    snapshot::unpack(file.clone(), hub.clone()).await?;
    fs::remove_file(file)?;
    ensure!(!Settings::load(&hub)?.targets.is_empty(), "It doesn't know any backup");
    snapshots.try_out(&databases(folder)).await
}

#[cfg(test)]
mod tests {
    use hub_protocol::Folder;

    use super::*;

    #[test]
    fn it_comes_back_every_week_and_sooner_if_it_failed() {
        let mut target = Target::new("Disk".into(), PlaceConfig::Folder(Folder { path: "/media/disk".into() }));
        let now = Timestamp::now();
        let later = |hours| now + SignedDuration::from_hours(hours);
        let test = |at: Timestamp, problem: Option<&str>| {
            let problem = problem.map(Into::into);
            RestoreTest { at, made: at, tables: 1, rows: 1, files: 1, problem }
        };
        assert!(!target.is_test_due(now), "there is nothing to test yet");
        target.state.databases_at = Some(now);
        assert!(target.is_test_due(now));

        target.note_test(test(now, None));
        target.state.databases_at = Some(later(24));
        assert!(!target.is_test_due(later(24)) && target.is_test_due(later(8 * 24)));
        assert_eq!(target.proven, Some(now));

        // The next one is tested as soon as it is there, but the hub does not go on like this for ever.
        for hour in 1..=3 {
            target.revision = "as it was".into();
            target.note_test(test(later(hour), Some("The latest backup is damaged")));
            assert!(target.revision.is_empty(), "so the next run makes a new one");
            target.state.databases_at = Some(later(hour));
            assert!(!target.is_test_due(later(hour)));
            target.state.databases_at = Some(later(hour + 1));
            assert_eq!(target.is_test_due(later(hour + 1)), hour < 3);
        }
        assert!(target.is_test_due(later(3 + 25)));
        assert_eq!(target.proven, Some(now), "the last good one stays until then");
    }
}
