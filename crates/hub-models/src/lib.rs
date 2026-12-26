//! What all models that run on the hub have in common: they are downloaded once, and leave memory when nobody needs them.

use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use aws_lc_rs::digest;
use futures::StreamExt;
use tokio::io::AsyncWriteExt;

#[derive(Debug, thiserror::Error)]
pub enum ModelError {
    #[error("the model's file cannot be read or written: {0}")]
    File(#[from] std::io::Error),
    #[error("the model cannot be downloaded: {0}")]
    Download(#[from] reqwest::Error),
    #[error("{0} is damaged or not what it should be")]
    Damaged(&'static str),
}

pub type Result<T, E = ModelError> = std::result::Result<T, E>;

/// A file that has to be there, and what must be in it.
pub struct Download {
    pub name: &'static str,
    pub url: &'static str,
    pub sha256: &'static str,
}

impl Download {
    /// Gets the file if it is not in the folder yet. The name only appears once the content is complete and checked, so
    /// whatever has it can be trusted.
    pub async fn fetch(&self, folder: &Path) -> Result<()> {
        let path = folder.join(self.name);
        if tokio::fs::try_exists(&path).await? {
            return Ok(());
        }
        tokio::fs::create_dir_all(folder).await?;
        let partial = self.partial(folder);
        let mut out = tokio::fs::File::create(&partial).await?;
        let mut hash = digest::Context::new(&digest::SHA256);
        let answer = reqwest::get(self.url).await?.error_for_status()?;
        let (whole, mut there, mut tenths) = (answer.content_length().unwrap_or(0), 0, 0);
        tracing::info!("Downloading {} ({} MB)", self.name, whole.div_ceil(1_000_000));
        let mut content = answer.bytes_stream();
        while let Some(bytes) = content.next().await {
            let bytes = bytes?;
            hash.update(&bytes);
            out.write_all(&bytes).await?;
            there += bytes.len() as u64;
            let now = (there * 10).checked_div(whole).unwrap_or(0);
            if now > tenths {
                tenths = now;
                tracing::info!("Downloading {}: {} %", self.name, tenths * 10);
            }
        }
        out.sync_all().await?;
        drop(out);
        if !self.is(hash.finish()) {
            tokio::fs::remove_file(&partial).await?;
            return Err(ModelError::Damaged(self.name));
        }
        tokio::fs::rename(&partial, &path).await?;
        Ok(())
    }

    /// Where the file is until all of it has arrived.
    pub fn partial(&self, folder: &Path) -> PathBuf {
        folder.join(format!("{}.part", self.name))
    }

    /// The content of a small file, checked again, because some of it may have changed on the disk since the download.
    pub async fn read(&self, folder: &Path) -> Result<Vec<u8>> {
        self.fetch(folder).await?;
        let content = tokio::fs::read(folder.join(self.name)).await?;
        if self.is(digest::digest(&digest::SHA256, &content)) {
            Ok(content)
        } else {
            Err(ModelError::Damaged(self.name))
        }
    }

    fn is(&self, found: digest::Digest) -> bool {
        data_encoding::HEXLOWER.encode(found.as_ref()) == self.sha256
    }
}

/// Something large that is loaded when needed and leaves memory again when nobody has used it for a while.
pub struct Loaded<T>(Mutex<Option<(Arc<T>, Instant)>>);

impl<T> Default for Loaded<T> {
    fn default() -> Self {
        Self(Mutex::default())
    }
}

impl<T> Loaded<T> {
    pub fn get<E>(&self, load: impl FnOnce() -> Result<T, E>) -> Result<Arc<T>, E> {
        let mut loaded = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let value = match loaded.take() {
            Some((value, _)) => value,
            None => Arc::new(load()?),
        };
        *loaded = Some((value.clone(), Instant::now()));
        Ok(value)
    }

    /// Lets go of it if nobody has asked for it for this long.
    pub fn release(&self, unused: Duration) {
        let mut loaded = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if loaded.as_ref().is_some_and(|(_, used)| used.elapsed() >= unused) {
            *loaded = None;
        }
    }
}
