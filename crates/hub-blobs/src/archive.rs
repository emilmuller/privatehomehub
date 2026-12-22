//! Sealed files bundled together, for places that are cheap to keep and expensive to
//! read from.
//!
//! ```text
//! packs/<name>      sealed files one after another, then the sealed index and its length
//! index/<name>      the same index, always quick to read
//! catalogue/<name>  copies of the databases, always quick to read
//! ```
//!
//! The index is written after its bundle, so an index never promises what is not there.
//! If every index were lost, they could be rebuilt from the ends of the bundles.

use std::collections::{BTreeMap, HashMap, HashSet};

use bytes::Bytes;
use futures::{StreamExt, TryStreamExt};
use serde::{Deserialize, Serialize};

use crate::{
    BlobId, ByteStream, Error, Key, PlaceConfig, Result, Store,
    key::random_name,
    place::{Place, Use},
    seal::{open_small, seal_small},
    thaw::{Freezer, Speed, Thaw},
};

/// A file that could be archived.
#[derive(Clone, Copy, Debug)]
pub struct Candidate {
    pub id: BlobId,
    /// When it was added, in seconds since 1970.
    pub added: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    /// Bundles are closed when they reach this size.
    pub pack_size: u64,
    /// How long a file waits at home first. Most unwanted photos are deleted in the first
    /// days, and an archive charges for months even if a file is removed the next day.
    pub settle_secs: u64,
    /// After this long a file is archived even if its bundle is not full.
    pub max_wait_secs: u64,
    /// How long the place charges for a bundle at least. Removing it earlier saves nothing.
    pub min_keep_secs: u64,
}

const DAY: u64 = 24 * 60 * 60;

impl Default for Options {
    fn default() -> Self {
        Self { pack_size: 128 << 20, settle_secs: 2 * DAY, max_wait_secs: 7 * DAY, min_keep_secs: 180 * DAY }
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct Index {
    created: u64,
    files: Vec<Entry>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
struct Entry {
    id: BlobId,
    offset: u64,
    len: u64,
}

/// A file on its way into a bundle.
#[derive(Clone, Copy)]
struct Member {
    id: BlobId,
    len: u64,
    added: u64,
}

impl Index {
    fn len(&self) -> u64 {
        self.files.iter().map(|f| f.len).sum()
    }
}

/// What a backup run did.
#[derive(Debug, Default)]
pub struct Report {
    pub files: usize,
    pub bytes: u64,
    pub packs: usize,
    /// Damaged or missing at the source. Repair them, then run again.
    pub skipped: Vec<BlobId>,
    /// Not archived yet because they are new or their bundle is not full.
    pub waiting: usize,
}

/// What [`Archive::tidy`] removed.
#[derive(Debug, Default)]
pub struct Tidied {
    pub packs: usize,
    pub bytes_freed: u64,
}

/// What it takes to get files back.
#[derive(Clone, Debug, Default)]
pub struct RestorePlan {
    /// Whether bundles have to be thawed first.
    pub frozen: bool,
    /// Bytes in all bundles involved. Thawing is charged for whole bundles.
    pub thaw_bytes: u64,
    /// Bytes that are really downloaded.
    pub download_bytes: u64,
    pub missing: Vec<BlobId>,
    files: BTreeMap<String, Vec<Entry>>,
}

impl RestorePlan {
    pub fn packs(&self) -> usize {
        self.files.len()
    }

    pub fn files(&self) -> usize {
        self.files.values().map(Vec::len).sum()
    }
}

pub struct Archive {
    cold: Place,
    quick: Place,
    freezer: Option<Freezer>,
    key: Key,
    options: Options,
    packs: BTreeMap<String, Index>,
    known: HashMap<BlobId, String>,
}

impl Archive {
    /// Opens or starts an archive. `key` locks the indexes; the files inside keep the
    /// locks they already have.
    pub async fn open(config: &PlaceConfig, key: Key, options: Options) -> Result<Self> {
        let freezer = match config {
            PlaceConfig::S3(s3) if s3.is_frozen() => Some(Freezer::new(s3)?),
            _ => None,
        };
        let mut archive = Self {
            cold: Place::open(config, Use::AsConfigured).await?,
            quick: Place::open(config, Use::Quick).await?,
            freezer,
            key,
            options,
            packs: BTreeMap::new(),
            known: HashMap::new(),
        };
        let indexes: Vec<(String, Index)> = futures::stream::iter(archive.quick.list("index/").await?)
            .map(|(name, _)| {
                let (quick, key) = (&archive.quick, &archive.key);
                async move {
                    let sealed = quick.read_all(&format!("index/{name}")).await?;
                    let plain = open_small(key, &sealed).map_err(|_| Error::WrongKey)?;
                    Ok::<_, Error>((name, serde_json::from_slice(&plain)?))
                }
            })
            .buffer_unordered(16)
            .try_collect()
            .await?;
        for (name, index) in indexes {
            archive.remember(name, index);
        }
        Ok(archive)
    }

    fn remember(&mut self, name: String, index: Index) {
        self.known.extend(index.files.iter().map(|f| (f.id, name.clone())));
        self.packs.insert(name, index);
    }

    pub fn contains(&self, id: &BlobId) -> bool {
        self.known.contains_key(id)
    }

    /// Bytes stored, for the cost estimate.
    pub fn bytes(&self) -> u64 {
        self.packs.values().map(Index::len).sum()
    }

    /// Archives everything that is due. `now` is in seconds since 1970.
    ///
    /// A run can stop at any point. The next one continues where it left off.
    pub async fn run(&mut self, source: &Store, candidates: &[Candidate], now: u64) -> Result<Report> {
        let mut report = Report::default();
        let mut due = Vec::new();
        let mut seen = HashSet::new();
        for c in candidates.iter().filter(|c| !self.contains(&c.id)) {
            if !seen.insert(c.id) {
                continue;
            }
            if now.saturating_sub(c.added) < self.options.settle_secs {
                report.waiting += 1;
            } else {
                due.push(*c);
            }
        }
        // Neighbours in time are usually restored together, so they share a bundle.
        due.sort_by_key(|c| (c.added, c.id));

        let mut pack = Vec::new();
        let mut size = 0;
        for c in due {
            let len = match source.sealed_len(&c.id).await {
                Err(Error::NotFound(id)) => {
                    report.skipped.push(id);
                    continue;
                }
                found => found?,
            };
            pack.push(Member { id: c.id, len, added: c.added });
            size += len;
            if size >= self.options.pack_size {
                self.write_pack(source, std::mem::take(&mut pack), now, &mut report).await?;
                size = 0;
            }
        }
        self.write_pack(source, pack, now, &mut report).await?;
        Ok(report)
    }

    async fn write_pack(
        &mut self,
        source: &Store,
        mut files: Vec<Member>,
        now: u64,
        report: &mut Report,
    ) -> Result<()> {
        while !files.is_empty() {
            // Checked again after leaving out a bad file. Otherwise one old, damaged file
            // would cause a tiny bundle on every run.
            let full = files.iter().map(|f| f.len).sum::<u64>() >= self.options.pack_size;
            if !full && files.iter().all(|f| now.saturating_sub(f.added) < self.options.max_wait_secs) {
                report.waiting += files.len();
                return Ok(());
            }
            let mut offset = 0;
            let entries = files.iter().map(|&Member { id, len, .. }| {
                let entry = Entry { id, offset, len };
                offset += len;
                entry
            });
            let index = Index { created: now, files: entries.collect() };
            match self.upload_pack(source, &index).await {
                Ok(name) => {
                    report.files += index.files.len();
                    report.bytes += index.len();
                    report.packs += 1;
                    self.remember(name, index);
                    return Ok(());
                }
                // One bad file must not keep the others from being backed up.
                Err(Error::Mismatch { expected: bad, .. } | Error::NotFound(bad)) => {
                    tracing::warn!(file = %bad, "left out of the backup because it is damaged");
                    files.retain(|f| f.id != bad);
                    report.skipped.push(bad);
                }
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    async fn upload_pack(&self, source: &Store, index: &Index) -> Result<String> {
        let name = random_name()?;
        let sealed_index = seal_small(&self.key, &serde_json::to_vec(index)?)?;
        let mut trailer = sealed_index.clone();
        trailer.extend_from_slice(&(sealed_index.len() as u64).to_le_bytes());

        let len = index.len() + trailer.len() as u64;
        let (source, files) = (source.clone(), index.files.clone());
        let content: ByteStream = async_stream::try_stream! {
            for file in files {
                let (_, mut sealed) = source.sealed(&file.id).await?;
                while let Some(bytes) = sealed.try_next().await? {
                    yield bytes;
                }
            }
            yield Bytes::from(trailer);
        }
        .boxed();
        self.cold.write(&format!("packs/{name}"), len, content).await?;
        self.quick.write(&format!("index/{name}"), sealed_index.len() as u64, once(sealed_index)).await?;
        Ok(name)
    }

    /// Stores a copy of the databases. Without it, the archive has files but no names.
    pub async fn put_catalogue(&self, name: &str, content: &[u8]) -> Result<()> {
        let sealed = seal_small(&self.key, content)?;
        self.quick.write(&catalogue(name)?, sealed.len() as u64, once(sealed)).await
    }

    pub async fn catalogues(&self) -> Result<Vec<String>> {
        let mut names: Vec<_> = self.quick.list("catalogue/").await?.into_iter().map(|(name, _)| name).collect();
        names.sort();
        Ok(names)
    }

    pub async fn catalogue(&self, name: &str) -> Result<Vec<u8>> {
        open_small(&self.key, &self.quick.read_all(&catalogue(name)?).await?)
    }

    pub async fn delete_catalogue(&self, name: &str) -> Result<()> {
        self.quick.delete(&catalogue(name)?).await
    }

    // Getting files back

    /// Every file in the archive, for when the home is gone.
    pub fn everything(&self) -> impl Iterator<Item = BlobId> {
        self.known.keys().copied()
    }

    /// Works out what a restore involves without starting it.
    pub fn plan_restore(&self, ids: impl IntoIterator<Item = BlobId>) -> RestorePlan {
        let mut plan = RestorePlan { frozen: self.freezer.is_some(), ..Default::default() };
        let mut wanted: BTreeMap<&String, HashSet<BlobId>> = BTreeMap::new();
        for id in ids {
            match self.known.get(&id) {
                Some(pack) => _ = wanted.entry(pack).or_default().insert(id),
                None => plan.missing.push(id),
            }
        }
        for (name, ids) in wanted {
            let index = &self.packs[name];
            let files: Vec<_> = index.files.iter().filter(|f| ids.contains(&f.id)).copied().collect();
            plan.thaw_bytes += index.len();
            plan.download_bytes += files.iter().map(|f| f.len).sum::<u64>();
            plan.files.insert(name.clone(), files);
        }
        plan
    }

    /// Orders the bundles out of frozen storage. This costs money.
    pub async fn thaw(&self, plan: &RestorePlan, days: u32, speed: Speed) -> Result<()> {
        let Some(freezer) = &self.freezer else { return Ok(()) };
        for name in plan.files.keys() {
            freezer.thaw(&format!("packs/{name}"), days, speed).await?;
        }
        Ok(())
    }

    /// How many bundles of a plan cannot be read yet.
    pub async fn still_frozen(&self, plan: &RestorePlan) -> Result<usize> {
        let Some(freezer) = &self.freezer else { return Ok(0) };
        let mut frozen = 0;
        for name in plan.files.keys() {
            frozen += usize::from(freezer.state(&format!("packs/{name}")).await? != Thaw::Ready);
        }
        Ok(frozen)
    }

    /// Downloads the files of a plan into a store. Files already there are not paid for
    /// again, so an interrupted restore can simply be repeated.
    pub async fn restore(&self, plan: &RestorePlan, target: &Store) -> Result<usize> {
        let frozen = self.still_frozen(plan).await?;
        if frozen > 0 {
            return Err(Error::Frozen(frozen));
        }
        let mut restored = 0;
        for (name, files) in &plan.files {
            for file in files {
                if target.contains(&file.id).await? {
                    continue;
                }
                let sealed = self.cold.read(&format!("packs/{name}"), file.offset..file.offset + file.len).await?;
                target.put_sealed(&file.id, file.len, sealed).await?;
                restored += 1;
            }
        }
        Ok(restored)
    }

    /// Stops paying for files that are gone.
    ///
    /// Bundles younger than the minimum charge are left alone. Bundles that are mostly
    /// unused are written again from the copy at home, never from the archive, because
    /// reading there costs more than it saves.
    pub async fn tidy(&mut self, source: &Store, is_live: impl Fn(&BlobId) -> bool, now: u64) -> Result<Tidied> {
        let mut tidied = Tidied::default();
        let old: Vec<String> = self
            .packs
            .iter()
            .filter(|(_, index)| now.saturating_sub(index.created) >= self.options.min_keep_secs)
            .map(|(name, _)| name.clone())
            .collect();
        let mut keep = Vec::new();
        let mut keep_size = 0;
        let mut drop = Vec::new();
        for name in old {
            let index = &self.packs[&name];
            let live: Vec<_> = index
                .files
                .iter()
                .filter(|f| is_live(&f.id))
                .map(|f| Member { id: f.id, len: f.len, added: 0 })
                .collect();
            let live_size: u64 = live.iter().map(|f| f.len).sum();
            if live_size * 2 >= index.len() {
                continue;
            }
            // Only give up a bundle if home still has good copies of what is worth keeping.
            let mut safe = true;
            for Member { id, .. } in &live {
                safe &= source.check(id).await? == crate::Health::Good;
            }
            if safe {
                keep_size += live_size;
                keep.extend(live);
                drop.push(name);
            }
        }

        let mut report = Report::default();
        let mut pack = Vec::new();
        let mut size = 0;
        for file in keep {
            pack.push(file);
            size += file.len;
            if size >= self.options.pack_size {
                self.write_pack(source, std::mem::take(&mut pack), now, &mut report).await?;
                size = 0;
            }
        }
        self.write_pack(source, pack, now, &mut report).await?;
        if !report.skipped.is_empty() {
            // Something broke in the meantime, so the old bundles are still needed.
            return Ok(tidied);
        }

        for name in drop {
            let Some(index) = self.packs.remove(&name) else { continue };
            self.known.retain(|_, pack| *pack != name);
            // The index goes first: a bundle without an index is only a little waste.
            self.quick.delete(&format!("index/{name}")).await?;
            self.cold.delete(&format!("packs/{name}")).await?;
            tidied.packs += 1;
            tidied.bytes_freed += index.len();
        }
        tidied.bytes_freed -= keep_size;
        Ok(tidied)
    }
}

fn once(bytes: Vec<u8>) -> ByteStream {
    futures::stream::iter([Ok(Bytes::from(bytes))]).boxed()
}

fn catalogue(name: &str) -> Result<String> {
    if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')) {
        return Err(Error::Refused("catalogue names may only have letters, digits, - and _".into()));
    }
    Ok(format!("catalogue/{name}"))
}
