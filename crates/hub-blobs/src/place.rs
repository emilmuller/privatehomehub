use std::{
    ops::Range,
    path::{Path, PathBuf},
    time::Duration,
};

use bytes::Bytes;
use futures::{StreamExt, TryStreamExt, stream::BoxStream};
use hub_protocol::PlaceConfig;
use opendal::{
    ErrorKind, Operator,
    layers::{RetryLayer, SimulateLayer, TimeoutLayer},
    services,
};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use tokio_util::io::ReaderStream;

use crate::{Error, Result, dav::Dav, key::random_name};

pub type ByteStream = BoxStream<'static, Result<Bytes>>;

/// Half-written files wait here until they are complete.
pub(crate) const PARTIAL: &str = ".partial";
const PIECE: usize = 16 * 1024 * 1024;

/// How the files in a place will be used.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Use {
    /// Read at any time, so never in a frozen storage class.
    Quick,
    /// In the storage class the owner chose.
    AsConfigured,
}

#[derive(Clone)]
pub(crate) enum Place {
    Disk(PathBuf),
    /// WebDAV also needs what OpenDAL cannot do.
    Remote(Operator, Option<Dav>),
}

impl Place {
    pub async fn open(config: &PlaceConfig, usage: Use) -> Result<Self> {
        let (operator, dav) = match config {
            PlaceConfig::Folder(folder) => {
                match tokio::fs::create_dir_all(folder.path.join(PARTIAL)).await {
                    // A disk that is protected can still be read.
                    Err(error) if !folder.path.is_dir() => return Err(error.into()),
                    _ => return Ok(Self::Disk(folder.path.clone())),
                }
            }
            PlaceConfig::S3(s3) => {
                let mut builder = services::S3::default()
                    .bucket(&s3.bucket)
                    .region(&s3.region)
                    .root(&s3.prefix)
                    .access_key_id(&s3.access_key_id)
                    .secret_access_key(s3.secret_access_key.expose())
                    // Only the login the owner entered, never one found on this computer.
                    .disable_config_load()
                    .disable_ec2_metadata();
                if let Some(endpoint) = &s3.endpoint {
                    builder = builder.endpoint(endpoint);
                }
                // Frozen classes only ever hold bundles. Everything else stays quick to read.
                if let Some(class) = &s3.storage_class
                    && (usage == Use::AsConfigured || !s3.is_frozen())
                {
                    builder = builder.default_storage_class(class);
                }
                (Operator::new(builder)?, None)
            }
            PlaceConfig::WebDav(dav) => {
                let builder = services::Webdav::default()
                    .endpoint(&dav.url)
                    .username(&dav.username)
                    .password(dav.password.expose())
                    .root(&dav.prefix)
                    // Many servers refuse to list everything at once, such as Apache as it is set up at first. So this
                    // goes from folder to folder.
                    .disable_depth_infinity(true);
                (Operator::new(builder)?.layer(SimulateLayer::default()), Some(Dav::new(dav)?))
            }
        };
        // Harmless to repeat. Without it, network places have nothing to connect with.
        opendal::install_default();
        Ok(Self::Remote(
            operator
                .layer(TimeoutLayer::new().with_io_timeout(Duration::from_secs(120)))
                .layer(RetryLayer::new().with_jitter()),
            dav,
        ))
    }

    /// The size of a file, or `None` if there is none.
    pub async fn size(&self, path: &str) -> Result<Option<u64>> {
        match self {
            Self::Disk(root) => match tokio::fs::metadata(root.join(path)).await {
                Ok(meta) => Ok(Some(meta.len())),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(e) => Err(e.into()),
            },
            Self::Remote(op, _) => match op.stat(path).await {
                Ok(meta) => Ok(Some(meta.content_length())),
                Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
                Err(e) => Err(e.into()),
            },
        }
    }

    pub async fn read(&self, path: &str, range: Range<u64>) -> Result<ByteStream> {
        if range.is_empty() {
            return Ok(futures::stream::empty().boxed());
        }
        match self {
            Self::Disk(root) => {
                let mut file = tokio::fs::File::open(root.join(path)).await?;
                file.seek(std::io::SeekFrom::Start(range.start)).await?;
                let reader = file.take(range.end - range.start);
                Ok(ReaderStream::with_capacity(reader, 256 * 1024).map_err(Error::from).boxed())
            }
            Self::Remote(op, _) => {
                let reader = op.reader_with(path).chunk(4 * 1024 * 1024).concurrent(2).await?;
                Ok(reader.into_bytes_stream(range).await?.map_err(Error::from).boxed())
            }
        }
    }

    pub async fn read_all(&self, path: &str) -> Result<Bytes> {
        match self {
            Self::Disk(root) => Ok(tokio::fs::read(root.join(path)).await?.into()),
            Self::Remote(op, _) => Ok(op.read(path).await?.to_bytes()),
        }
    }

    /// Writes a whole file. It appears complete or not at all.
    pub async fn write(&self, path: &str, len: u64, mut content: ByteStream) -> Result<()> {
        match self {
            Self::Disk(root) => {
                let partial = root.join(PARTIAL).join(random_name()?);
                let written = async {
                    let mut file = tokio::fs::File::create_new(&partial).await?;
                    while let Some(bytes) = content.try_next().await? {
                        file.write_all(&bytes).await?;
                    }
                    file.flush().await?;
                    file.sync_all().await?;
                    drop(file);
                    publish(root, &partial, path).await
                }
                .await;
                if written.is_err() {
                    let _ = tokio::fs::remove_file(&partial).await;
                }
                written
            }
            // A server for WebDAV may keep half a file if the connection is lost, so it gets another name first.
            Self::Remote(op, Some(dav)) => {
                let partial = format!("{PARTIAL}/{}", random_name()?);
                let written = async {
                    if len < PIECE as u64 {
                        let content: Vec<Bytes> = content.try_collect().await?;
                        op.write(&partial, content).await?;
                    } else {
                        op.create_dir(&format!("{PARTIAL}/")).await?;
                        dav.send(&partial, len, content).await?;
                    }
                    let arrived = op.stat(&partial).await?.content_length();
                    if arrived != len {
                        return Err(Error::Refused(format!("only {arrived} of {len} bytes arrived")));
                    }
                    Ok(op.rename(&partial, path).await?)
                }
                .await;
                if written.is_err() {
                    let _ = op.delete(&partial).await;
                }
                written
            }
            Self::Remote(op, None) => {
                // S3 allows 10,000 pieces per file, so very large files use larger pieces.
                let piece = PIECE.max((len / 9_000) as usize);
                let mut writer = op.writer_with(path).chunk(piece).concurrent(4).await?;
                let written = async {
                    while let Some(bytes) = content.try_next().await? {
                        writer.write(bytes).await?;
                    }
                    writer.close().await?;
                    Ok(())
                }
                .await;
                if written.is_err() {
                    // Unfinished uploads are invisible but still cost money.
                    let _ = writer.abort().await;
                }
                written
            }
        }
    }

    pub async fn delete(&self, path: &str) -> Result<()> {
        match self {
            Self::Disk(root) => match tokio::fs::remove_file(root.join(path)).await {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
                _ => Ok(()),
            },
            Self::Remote(op, _) => Ok(op.delete(path).await?),
        }
    }

    /// Names and sizes of all files below `folder` (which ends in `/`).
    pub async fn list(&self, folder: &str) -> Result<Vec<(String, u64)>> {
        match self {
            Self::Disk(root) => {
                let (root, folder) = (root.clone(), folder.to_owned());
                blocking(move || {
                    let mut found = Vec::new();
                    let mut todo = vec![root.join(&folder)];
                    while let Some(dir) = todo.pop() {
                        let entries = match std::fs::read_dir(&dir) {
                            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                            entries => entries?,
                        };
                        for entry in entries {
                            let entry = entry?;
                            let meta = entry.metadata()?;
                            if meta.is_dir() {
                                todo.push(entry.path());
                            } else if let Some(name) = entry.file_name().to_str() {
                                found.push((name.to_owned(), meta.len()));
                            }
                        }
                    }
                    Ok(found)
                })
                .await
            }
            Self::Remote(op, _) => {
                let mut entries = op.lister_with(folder).recursive(true).await?;
                let mut found = Vec::new();
                while let Some(entry) = entries.try_next().await? {
                    if entry.metadata().is_file() {
                        let size = match entry.metadata().content_length() {
                            0 => op.stat(entry.path()).await?.content_length(),
                            size => size,
                        };
                        found.push((entry.name().to_owned(), size));
                    }
                }
                Ok(found)
            }
        }
    }
}

/// Moves a complete file on the same disk to its final name, surviving a power cut.
pub(crate) async fn publish(root: &Path, from: &Path, to: &str) -> Result<()> {
    let (from, to) = (from.to_owned(), root.join(to));
    blocking(move || {
        let dir = to.parent().expect("stored files are always in a folder");
        std::fs::create_dir_all(dir)?;
        std::fs::rename(&from, &to)?;
        // Windows records the rename by itself and cannot open folders this way.
        #[cfg(unix)]
        for dir in dir.ancestors().take(3) {
            std::fs::File::open(dir)?.sync_all()?;
        }
        Ok(())
    })
    .await
}

/// Deletes the oldest files in a folder of blobs until no more than `most` bytes are left.
pub(crate) async fn thin_out(root: PathBuf, most: u64) -> Result<()> {
    blocking(move || {
        let mut files = Vec::new();
        let Ok(folders) = std::fs::read_dir(root.join("blobs")) else { return Ok(()) };
        for folder in folders {
            for file in std::fs::read_dir(folder?.path())? {
                let file = file?;
                // Gone in the meantime is fine.
                let Ok(meta) = file.metadata() else { continue };
                files.push((meta.modified()?, meta.len(), file.path()));
            }
        }
        files.sort();
        let mut bytes: u64 = files.iter().map(|(_, len, _)| len).sum();
        for (_, len, path) in files {
            if bytes <= most {
                break;
            }
            let _ = std::fs::remove_file(path);
            bytes -= len;
        }
        Ok(())
    })
    .await
}

pub(crate) async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    tokio::task::spawn_blocking(f).await.map_err(std::io::Error::other)?
}
