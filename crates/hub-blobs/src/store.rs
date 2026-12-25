use std::{
    collections::{HashMap, HashSet},
    ops::Range,
    path::PathBuf,
    pin::pin,
    sync::{Arc, PoisonError, RwLock},
    time::Duration,
};

use bytes::Bytes;
use futures::{Stream, StreamExt, TryStreamExt};
use tokio::io::AsyncWriteExt;
use tokio_util::io::ReaderStream;

use crate::{
    BlobId, ByteStream, Error, Folder, Key, PlaceConfig, Result,
    key::random_name,
    place::{Place, Use, publish},
    seal::{self, Purpose},
};

/// What came out of storing a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stored {
    /// The name to ask for it by: the fingerprint of the sealed bytes.
    pub id: BlobId,
    /// The fingerprint of the original content, for finding duplicates. It says what the
    /// file is to anyone who has the same file, so show it only to those who may read it.
    pub content: BlobId,
    /// Size of the original content.
    pub len: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Health {
    Good,
    Damaged,
    Missing,
}

/// Whole files in one place: main storage, or a second copy. Clones are the same store.
///
/// It can move to another place while everybody goes on using it, see [`Store::move_to`].
#[derive(Clone)]
pub struct Store(Arc<Inner>);

struct Inner {
    places: RwLock<Places>,
    /// A folder on this computer for uploads in progress.
    scratch: PathBuf,
    /// Small files that were read a while ago, if there is a folder for them and they are normally far away. Sealed like
    /// all others.
    cache: Option<Place>,
    carrying: tokio::sync::Mutex<()>,
}

struct Places {
    main: Spot,
    /// Where the files were before. Some still are.
    leaving: Option<Spot>,
}

#[derive(Clone)]
struct Spot {
    place: Place,
    /// Held by everybody who is writing there.
    writers: Arc<()>,
}

impl From<Place> for Spot {
    fn from(place: Place) -> Self {
        Self { place, writers: Arc::default() }
    }
}

/// What the files here are sealed for.
const FILE: Purpose = "file";
/// Previews are smaller than this, and so are most documents.
const SMALL: u64 = 4 * 1024 * 1024;

/// How far a move is, in bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Moved {
    pub done: u64,
    pub total: u64,
}

fn path(id: &BlobId) -> String {
    let name = id.to_string();
    format!("blobs/{}/{name}", &name[..2])
}

impl Store {
    pub async fn open(config: &PlaceConfig, scratch: impl Into<PathBuf>) -> Result<Self> {
        Self::open_with(quick(config).await?, None, scratch, None).await
    }

    /// Main storage. `leaving` is where it was moving away from when the hub stopped. Small files that are far away are
    /// kept in the folder `cache` for a while.
    pub async fn open_main(
        config: &PlaceConfig,
        leaving: Option<&PlaceConfig>,
        scratch: impl Into<PathBuf>,
        cache: PathBuf,
    ) -> Result<Self> {
        // A folder that is not there is on a disk that is not connected. Making it would hide that.
        if let PlaceConfig::Folder(folder) = config
            && !folder.path.exists()
        {
            let main = Place::Disk(folder.path.clone());
            return Self::open_with(main, leaving, scratch, Some(cache)).await;
        }
        let main = quick(config).await?;
        Self::open_with(main, leaving, scratch, Some(cache)).await
    }

    async fn open_with(
        main: Place,
        leaving: Option<&PlaceConfig>,
        scratch: impl Into<PathBuf>,
        cache: Option<PathBuf>,
    ) -> Result<Self> {
        let cache = match cache {
            Some(path) => Some(Place::open(&PlaceConfig::Folder(Folder { path }), Use::Quick).await?),
            None => None,
        };
        let scratch = scratch.into();
        tokio::fs::create_dir_all(&scratch).await?;
        let main = main.into();
        let leaving = match leaving {
            Some(PlaceConfig::Folder(folder)) => Some(Place::Disk(folder.path.clone()).into()),
            Some(config) => Some(quick(config).await?.into()),
            None => None,
        };
        Ok(Self(Arc::new(Inner {
            places: RwLock::new(Places { main, leaving }),
            scratch,
            cache,
            carrying: Default::default(),
        })))
    }

    fn main(&self) -> Spot {
        self.0.places.read().unwrap_or_else(PoisonError::into_inner).main.clone()
    }

    fn leaving(&self) -> Option<Spot> {
        self.0.places.read().unwrap_or_else(PoisonError::into_inner).leaving.clone()
    }

    /// Whether reading everything again costs nothing.
    pub fn is_on_a_disk(&self) -> bool {
        matches!(self.main().place, Place::Disk(_))
    }

    /// Where a file is, and its size there.
    async fn find(&self, id: &BlobId) -> Result<(Place, u64)> {
        let path = path(id);
        // The new place twice, because a file can arrive there while this looks at the old one.
        for spot in [Some(self.main()), self.leaving(), Some(self.main())].into_iter().flatten() {
            if let Some(len) = spot.place.size(&path).await? {
                return Ok((spot.place, len));
            }
        }
        Err(Error::NotFound(*id))
    }

    /// The same, or a copy that is nearer.
    async fn find_near(&self, id: &BlobId) -> Result<(Place, u64)> {
        let path = path(id);
        let Some(cache) = &self.0.cache else { return self.find(id).await };
        if let Some(len) = cache.size(&path).await? {
            return Ok((cache.clone(), len));
        }
        let (place, len) = self.find(id).await?;
        if len > SMALL || matches!(place, Place::Disk(_)) {
            return Ok((place, len));
        }
        let content = verified(place.read(&path, 0..len).await?, *id);
        match cache.write(&path, len, content).await {
            Ok(()) => Ok((cache.clone(), len)),
            // A full disk is no reason not to show a photo.
            Err(Error::Io(_)) => Ok((place, len)),
            Err(error) => Err(error),
        }
    }

    /// Forgets the oldest nearby copies until there are no more than so many bytes.
    pub async fn tidy_cache(&self, most: u64) -> Result<()> {
        match &self.0.cache {
            Some(Place::Disk(root)) => crate::place::thin_out(root.clone(), most).await,
            _ => Ok(()),
        }
    }

    // Moving

    /// From now on everything new goes to another place. What there is follows with [`Store::carry_over`], and can be
    /// read all the time. While that is going on, the only other place to move to is back.
    pub async fn move_to(&self, config: &PlaceConfig) -> Result<()> {
        let main = quick(config).await?.into();
        let mut places = self.0.places.write().unwrap_or_else(PoisonError::into_inner);
        let before = std::mem::replace(&mut places.main, main);
        places.leaving = Some(before);
        Ok(())
    }

    /// Brings over what is still in the old place, and removes it there once all of it has arrived. Can be interrupted
    /// at any time and started again, and ends early if the store moves again. Returns how many files could not come
    /// along because they are damaged. Those stay where they are.
    pub async fn carry_over(&self, told: impl Fn(Moved)) -> Result<usize> {
        // One that a new move has made pointless must be over before the next begins.
        let _only_one = self.0.carrying.lock().await;
        let (old, new) = {
            let places = self.0.places.read().unwrap_or_else(PoisonError::into_inner);
            let Some(old) = places.leaving.clone() else { return Ok(0) };
            (old, places.main.clone())
        };
        let mut damaged = HashSet::new();
        loop {
            // Whoever began to write before the move still writes to the old place.
            let complete = Arc::strong_count(&old.writers) <= 2;
            let there: HashMap<BlobId, u64> = list(&new.place).await?.into_iter().collect();
            let here = list(&old.place).await?;
            let mut moved = Moved { done: 0, total: here.iter().map(|(_, len)| len).sum() };
            told(moved);
            for (id, len) in &here {
                if !self.is_leaving(&old) {
                    return Ok(0);
                }
                if there.get(id) != Some(len)
                    && !damaged.contains(id)
                    && !carry(&old.place, &new.place, id, *len).await?
                {
                    damaged.insert(*id);
                }
                moved.done += len;
                told(moved);
            }
            if !complete {
                tokio::time::sleep(Duration::from_millis(500)).await;
                continue;
            }
            // Nothing is taken away before everything is seen to be in the new place.
            let arrived: HashMap<BlobId, u64> = list(&new.place).await?.into_iter().collect();
            let here = list(&old.place).await?;
            if here.iter().any(|(id, len)| arrived.get(id) != Some(len) && !damaged.contains(id)) {
                continue;
            }
            for (id, _) in here.iter().filter(|(id, _)| !damaged.contains(id)) {
                if !self.is_leaving(&old) {
                    return Ok(0);
                }
                old.place.delete(&path(id)).await?;
            }
            let mut places = self.0.places.write().unwrap_or_else(PoisonError::into_inner);
            places.leaving.take_if(|leaving| Arc::ptr_eq(&leaving.writers, &old.writers));
            return Ok(damaged.len());
        }
    }

    /// Whether some files are still where they were before.
    pub fn is_moving(&self) -> bool {
        self.leaving().is_some()
    }

    fn is_leaving(&self, old: &Spot) -> bool {
        self.leaving().is_some_and(|leaving| Arc::ptr_eq(&leaving.writers, &old.writers))
    }

    // Uploads that survive a lost connection or a restart.

    /// Starts an upload and returns its name.
    pub async fn begin_upload(&self) -> Result<String> {
        let name = random_name()?;
        tokio::fs::File::create_new(self.upload_path(&name)?).await?;
        Ok(name)
    }

    /// How many bytes have arrived. An app that lost its connection continues from here.
    pub async fn upload_len(&self, upload: &str) -> Result<u64> {
        match tokio::fs::metadata(self.upload_path(upload)?).await {
            Ok(meta) => Ok(meta.len()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(Error::NoSuchUpload(upload.into())),
            Err(e) => Err(e.into()),
        }
    }

    /// Adds the next piece and returns the new length. What arrived before an error is
    /// kept. Calls for the same upload must not overlap.
    pub async fn append<E: Into<Error>>(
        &self,
        upload: &str,
        offset: u64,
        piece: impl Stream<Item = Result<Bytes, E>>,
    ) -> Result<u64> {
        let have = self.upload_len(upload).await?;
        if have != offset {
            return Err(Error::WrongOffset { have, offset });
        }
        let mut file = tokio::fs::OpenOptions::new().append(true).open(self.upload_path(upload)?).await?;
        let mut piece = pin!(piece);
        let received: Result<()> = async {
            while let Some(bytes) = piece.try_next().await.map_err(Into::into)? {
                file.write_all(&bytes).await?;
            }
            Ok(())
        }
        .await;
        file.flush().await?;
        received?;
        self.upload_len(upload).await
    }

    /// Seals a finished upload and stores it. If `expected` is given, content that
    /// changed on the way is refused.
    pub async fn finish_upload(&self, upload: &str, key: &Key, expected: Option<BlobId>) -> Result<Stored> {
        self.upload_len(upload).await?;
        let path = self.upload_path(upload)?;
        let file = tokio::fs::File::open(&path).await?;
        let content = ReaderStream::with_capacity(file, 256 * 1024).map_err(Error::from).boxed();
        let stored = self.put_expecting(key, content, expected).await?;
        self.cancel_upload(upload).await?;
        Ok(stored)
    }

    /// Where the content of an upload lies until it is finished, to look inside.
    pub async fn upload_file(&self, upload: &str) -> Result<PathBuf> {
        self.upload_len(upload).await?;
        self.upload_path(upload)
    }

    pub async fn cancel_upload(&self, upload: &str) -> Result<()> {
        match tokio::fs::remove_file(self.upload_path(upload)?).await {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        }
    }

    fn upload_path(&self, upload: &str) -> Result<PathBuf> {
        // The name comes from the network and must not point anywhere else.
        if upload.len() != 32 || !upload.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(Error::NoSuchUpload(upload.chars().take(40).collect()));
        }
        Ok(self.0.scratch.join(format!("{upload}.upload")))
    }

    // Files

    /// Seals and stores a file.
    pub async fn put(&self, key: &Key, content: ByteStream) -> Result<Stored> {
        self.put_expecting(key, content, None).await
    }

    async fn put_expecting(&self, key: &Key, content: ByteStream, expected: Option<BlobId>) -> Result<Stored> {
        let mut hasher = blake3::Hasher::new();
        let (sender, receiver) = tokio::sync::oneshot::channel();
        let mut sender = Some(sender);
        let mut content = content;
        let counted = async_stream::try_stream! {
            while let Some(bytes) = content.try_next().await? {
                hasher.update(&bytes);
                yield bytes;
            }
            let actual = BlobId::from(hasher.finalize());
            if let Some(expected) = expected && expected != actual {
                Err(Error::Mismatch { expected, actual })?;
            }
            if let Some(sender) = sender.take() {
                let _ = sender.send((actual, hasher.count()));
            }
        };
        let mut sealed = seal::seal(key, FILE, counted.boxed())?;

        let main = self.main();
        // The name is only known once everything is sealed, so it goes to a file first.
        let folder = match &main.place {
            Place::Disk(root) => root.join(crate::place::PARTIAL),
            Place::Remote(..) => self.0.scratch.clone(),
        };
        let partial = folder.join(format!("{}.sealed", random_name()?));
        let result = async {
            let mut hasher = blake3::Hasher::new();
            let mut file = tokio::fs::File::create_new(&partial).await?;
            while let Some(bytes) = sealed.try_next().await? {
                hasher.update(&bytes);
                file.write_all(&bytes).await?;
            }
            file.flush().await?;
            file.sync_all().await?;
            drop(file);

            let id = BlobId::from(hasher.finalize());
            match &main.place {
                Place::Disk(root) => publish(root, &partial, &path(&id)).await?,
                Place::Remote(..) => {
                    let open = async || -> Result<ByteStream> {
                        let file = tokio::fs::File::open(&partial).await?;
                        Ok(ReaderStream::with_capacity(file, 1024 * 1024).map_err(Error::from).boxed())
                    };
                    main.place.write(&path(&id), hasher.count(), open().await?).await?;
                    // What is new is looked at soon.
                    if let Some(cache) = self.0.cache.as_ref().filter(|_| hasher.count() <= SMALL) {
                        let _ = cache.write(&path(&id), hasher.count(), open().await?).await;
                    }
                }
            }
            let (content, len) = receiver.await.map_err(|_| Error::Unsealable)?;
            Ok(Stored { id, content, len })
        }
        .await;
        if result.is_err() || matches!(main.place, Place::Remote(..)) {
            let _ = tokio::fs::remove_file(&partial).await;
        }
        result
    }

    /// Reads part of a file, for example to play a video from the middle.
    pub async fn read(&self, id: &BlobId, key: &Key, range: Range<u64>) -> Result<ByteStream> {
        let (place, size) = self.find_near(id).await?;
        read_sealed(&place, &path(id), size, key, FILE, range).await
    }

    pub async fn contains(&self, id: &BlobId) -> Result<bool> {
        match self.find(id).await {
            Ok(_) => Ok(true),
            Err(Error::NotFound(_)) => Ok(false),
            Err(error) => Err(error),
        }
    }

    /// Everything stored here, with sealed sizes.
    pub async fn list(&self) -> Result<Vec<(BlobId, u64)>> {
        let mut all = HashMap::new();
        // The old place first. The other way round, a file that moves in between would be in neither.
        for spot in [self.leaving(), Some(self.main())].into_iter().flatten() {
            all.extend(list(&spot.place).await?);
        }
        Ok(all.into_iter().collect())
    }

    /// Removes a file for good. Deciding that nobody needs it any more, including the
    /// restore points of the database, is up to the caller.
    pub async fn delete(&self, id: &BlobId) -> Result<()> {
        let path = path(id);
        // The old place first, so that a file on its way notices that it is not wanted any more.
        for spot in [self.leaving(), Some(self.main())].into_iter().flatten() {
            spot.place.delete(&path).await?;
        }
        if let Some(cache) = &self.0.cache {
            cache.delete(&path).await?;
        }
        Ok(())
    }

    // Copies. None of this needs a key.

    /// Copies a file from another place, unless it is already here. The copy only
    /// appears if it is identical to what was first stored. Returns whether it copied.
    pub async fn copy_from(&self, source: &Store, id: &BlobId) -> Result<bool> {
        if self.contains(id).await? {
            return Ok(false);
        }
        let (len, sealed) = source.sealed(id).await?;
        self.main().write(id, len, sealed).await?;
        Ok(true)
    }

    /// Reads a whole file to see if the disk still returns what was written.
    pub async fn check(&self, id: &BlobId) -> Result<Health> {
        let mut sealed = match self.sealed(id).await {
            Ok((_, sealed)) => sealed,
            Err(Error::NotFound(_)) => return Ok(Health::Missing),
            Err(e) => return Err(e),
        };
        loop {
            match sealed.try_next().await {
                Ok(Some(_)) => {}
                Ok(None) => return Ok(Health::Good),
                Err(Error::Mismatch { .. }) => return Ok(Health::Damaged),
                Err(e) => return Err(e),
            }
        }
    }

    /// Replaces a damaged or missing file with a good copy from another place.
    pub async fn repair_from(&self, source: &Store, id: &BlobId) -> Result<()> {
        let (len, sealed) = source.sealed(id).await?;
        self.main().write(id, len, sealed).await
    }

    /// How much space a file takes here.
    pub async fn sealed_len(&self, id: &BlobId) -> Result<u64> {
        Ok(self.find(id).await?.1)
    }

    /// The bytes as stored. The stream ends in an error if they are not what they were.
    pub(crate) async fn sealed(&self, id: &BlobId) -> Result<(u64, ByteStream)> {
        let (place, len) = self.find(id).await?;
        Ok((len, verified(place.read(&path(id), 0..len).await?, *id)))
    }

    /// Stores bytes that are already sealed, for example from an archive.
    pub(crate) async fn put_sealed(&self, id: &BlobId, len: u64, sealed: ByteStream) -> Result<()> {
        self.main().write(id, len, verified(sealed, *id)).await
    }
}

impl Spot {
    /// Counts as a writer until it is done.
    async fn write(self, id: &BlobId, len: u64, sealed: ByteStream) -> Result<()> {
        self.place.write(&path(id), len, sealed).await
    }
}

/// Copies one file on a move. Returns false if it is damaged.
async fn carry(old: &Place, new: &Place, id: &BlobId, len: u64) -> Result<bool> {
    let path = path(id);
    let copied = match old.read(&path, 0..len).await {
        Ok(content) => new.write(&path, len, verified(content, *id)).await,
        Err(error) => Err(error),
    };
    if old.size(&path).await?.is_none() {
        // Somebody deleted it in the meantime, and meant it.
        new.delete(&path).await?;
        return Ok(true);
    }
    match copied {
        Ok(()) => Ok(true),
        Err(Error::Mismatch { .. }) => Ok(false),
        Err(error) => Err(error),
    }
}

/// A place that files can be read from at any time.
async fn quick(config: &PlaceConfig) -> Result<Place> {
    if config.is_frozen() {
        return Err(Error::TooSlow);
    }
    Place::open(config, Use::AsConfigured).await
}

async fn list(place: &Place) -> Result<Vec<(BlobId, u64)>> {
    let files = place.list("blobs/").await?;
    Ok(files.into_iter().filter_map(|(name, len)| Some((name.parse().ok()?, len))).collect())
}

/// Opens part of a sealed file that is `size` bytes large.
pub(crate) async fn read_sealed(
    place: &Place,
    path: &str,
    size: u64,
    key: &Key,
    purpose: Purpose<'_>,
    range: Range<u64>,
) -> Result<ByteStream> {
    let within = |len: u64| range.start.min(len)..range.end.min(len);
    // One request instead of three.
    if size <= seal::CHUNK {
        let content = Bytes::from(seal::open_small(key, purpose, &place.read_all(path).await?)?);
        let Range { start, end } = within(content.len() as u64);
        return Ok(futures::stream::iter([Ok(content.slice(start as usize..end.max(start) as usize))]).boxed());
    }
    let part = async |range| -> Result<Vec<u8>> {
        place.read(path, range).await?.map_ok(|bytes| bytes.to_vec()).try_concat().await
    };
    let (start, end) = tokio::try_join!(part(0..seal::HEADER), part(size - seal::LENGTH..size))?;
    let opener = seal::Opener::new(key, purpose, size, &start, &end)?;
    let range = within(opener.len);
    if range.is_empty() {
        return Ok(futures::stream::empty().boxed());
    }
    let sealed = place.read(path, opener.sealed_range(&range)).await?;
    Ok(opener.open(range, sealed))
}

fn verified(mut stream: ByteStream, expected: BlobId) -> ByteStream {
    async_stream::try_stream! {
        let mut hasher = blake3::Hasher::new();
        while let Some(bytes) = stream.try_next().await? {
            hasher.update(&bytes);
            yield bytes;
        }
        let actual = BlobId::from(hasher.finalize());
        if actual != expected {
            Err(Error::Mismatch { expected, actual })?;
        }
    }
    .boxed()
}
