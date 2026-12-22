use std::{ops::Range, path::PathBuf, pin::pin};

use bytes::Bytes;
use futures::{Stream, StreamExt, TryStreamExt};
use tokio::io::AsyncWriteExt;
use tokio_util::io::ReaderStream;

use crate::{
    BlobId, ByteStream, Error, Key, PlaceConfig, Result,
    key::random_name,
    place::{Place, Use, publish},
    seal,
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

/// Whole files in one place: main storage, or a second copy.
#[derive(Clone)]
pub struct Store {
    place: Place,
    /// A folder on this computer for uploads in progress.
    scratch: PathBuf,
}

fn path(id: &BlobId) -> String {
    let name = id.to_string();
    format!("blobs/{}/{name}", &name[..2])
}

impl Store {
    pub async fn open(config: &PlaceConfig, scratch: impl Into<PathBuf>) -> Result<Self> {
        if let PlaceConfig::S3(s3) = config
            && s3.is_frozen()
        {
            return Err(Error::TooSlow);
        }
        let scratch = scratch.into();
        tokio::fs::create_dir_all(&scratch).await?;
        Ok(Self { place: Place::open(config, Use::AsConfigured).await?, scratch })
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
        Ok(self.scratch.join(format!("{upload}.upload")))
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
        let mut sealed = seal::seal(key, counted.boxed())?;

        // The name is only known once everything is sealed, so it goes to a file first.
        let folder = match &self.place {
            Place::Disk(root) => root.join(crate::place::PARTIAL),
            Place::Remote(_) => self.scratch.clone(),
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
            match &self.place {
                Place::Disk(root) => publish(root, &partial, &path(&id)).await?,
                Place::Remote(_) => {
                    let file = tokio::fs::File::open(&partial).await?;
                    let sealed = ReaderStream::with_capacity(file, 1024 * 1024).map_err(Error::from).boxed();
                    self.place.write(&path(&id), hasher.count(), sealed).await?;
                }
            }
            let (content, len) = receiver.await.map_err(|_| Error::Unsealable)?;
            Ok(Stored { id, content, len })
        }
        .await;
        if result.is_err() || matches!(self.place, Place::Remote(_)) {
            let _ = tokio::fs::remove_file(&partial).await;
        }
        result
    }

    /// The size of the original content.
    pub async fn len(&self, id: &BlobId) -> Result<u64> {
        seal::plain_len(self.sealed_len(id).await?).ok_or(Error::Unsealable)
    }

    /// Reads part of a file, for example to play a video from the middle.
    pub async fn read(&self, id: &BlobId, key: &Key, range: Range<u64>) -> Result<ByteStream> {
        read_sealed(&self.place, &path(id), key, self.len(id).await?, range).await
    }

    pub async fn contains(&self, id: &BlobId) -> Result<bool> {
        Ok(self.place.size(&path(id)).await?.is_some())
    }

    /// Everything stored here, with sealed sizes.
    pub async fn list(&self) -> Result<Vec<(BlobId, u64)>> {
        let files = self.place.list("blobs/").await?;
        Ok(files.into_iter().filter_map(|(name, len)| Some((name.parse().ok()?, len))).collect())
    }

    /// Removes a file for good. Deciding that nobody needs it any more, including the
    /// restore points of the database, is up to the caller.
    pub async fn delete(&self, id: &BlobId) -> Result<()> {
        self.place.delete(&path(id)).await
    }

    // Copies. None of this needs a key.

    /// Copies a file from another place, unless it is already here. The copy only
    /// appears if it is identical to what was first stored. Returns whether it copied.
    pub async fn copy_from(&self, source: &Store, id: &BlobId) -> Result<bool> {
        if self.contains(id).await? {
            return Ok(false);
        }
        let (len, sealed) = source.sealed(id).await?;
        self.place.write(&path(id), len, sealed).await?;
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
        self.place.write(&path(id), len, sealed).await
    }

    /// How much space a file takes here.
    pub async fn sealed_len(&self, id: &BlobId) -> Result<u64> {
        self.place.size(&path(id)).await?.ok_or(Error::NotFound(*id))
    }

    /// The bytes as stored. The stream ends in an error if they are not what they were.
    pub(crate) async fn sealed(&self, id: &BlobId) -> Result<(u64, ByteStream)> {
        let len = self.sealed_len(id).await?;
        Ok((len, verified(self.place.read(&path(id), 0..len).await?, *id)))
    }

    /// Stores bytes that are already sealed, for example from an archive.
    pub(crate) async fn put_sealed(&self, id: &BlobId, len: u64, sealed: ByteStream) -> Result<()> {
        self.place.write(&path(id), len, verified(sealed, *id)).await
    }
}

/// Opens part of a sealed file that has `len` bytes without the seal.
pub(crate) async fn read_sealed(
    place: &Place,
    path: &str,
    key: &Key,
    len: u64,
    range: Range<u64>,
) -> Result<ByteStream> {
    let range = range.start.min(len)..range.end.min(len);
    if range.is_empty() {
        return Ok(futures::stream::empty().boxed());
    }
    let header = place.read(path, 0..seal::HEADER).await?;
    let header: Vec<u8> = header.map_ok(|bytes| bytes.to_vec()).try_concat().await?;
    let sealed = place.read(path, seal::sealed_range(len, &range)).await?;
    seal::unseal(key, &header, len, range, sealed)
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
