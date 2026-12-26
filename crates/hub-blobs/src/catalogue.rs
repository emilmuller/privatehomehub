use std::path::Path;

use futures::TryStreamExt;
use tokio::io::AsyncWriteExt;
use tokio_util::io::ReaderStream;

use crate::{
    Error, Key, PlaceConfig, Result,
    place::{Place, Use},
    seal,
    store::read_sealed,
};

/// Copies of the databases, kept next to the files as `catalogue/<name>`. Without them, a backup has files but no
/// names. They are always quick to read, even where the files are frozen.
pub struct Catalogue {
    place: Place,
    key: Key,
}

impl Catalogue {
    pub async fn open(config: &PlaceConfig, key: Key) -> Result<Self> {
        Ok(Self { place: Place::open(config, Use::Quick).await?, key })
    }

    /// Seals a file and stores it. It can only be read again under this name, so nobody can pass off an old copy as a
    /// new one.
    pub async fn put(&self, name: &str, file: &Path) -> Result<()> {
        let file = tokio::fs::File::open(file).await?;
        let len = seal::sealed_len(file.metadata().await?.len());
        let path = path(name)?;
        let content = Box::pin(ReaderStream::with_capacity(file, 256 * 1024).map_err(Error::from));
        self.place.write(&path, len, seal::seal(&self.key, &path, content)?).await
    }

    /// Sorted by name.
    pub async fn names(&self) -> Result<Vec<String>> {
        let mut names: Vec<_> = self.place.list("catalogue/").await?.into_iter().map(|(name, _)| name).collect();
        names.sort();
        Ok(names)
    }

    /// How large each of them is.
    pub async fn sizes(&self) -> Result<Vec<u64>> {
        Ok(self.place.list("catalogue/").await?.into_iter().map(|(_, size)| size).collect())
    }

    /// Writes the content to a file. Fails with [`Error::WrongKey`] if nothing of it opens, and with
    /// [`Error::Unsealable`] if only a part of it is damaged.
    pub async fn get(&self, name: &str, file: &Path) -> Result<()> {
        let path = path(name)?;
        let size = self.place.size(&path).await?.ok_or_else(|| Error::Refused(format!("there is no {name}")))?;
        // Before it returns anything, this opens a piece of its own.
        let mut content = read_sealed(&self.place, &path, size, &self.key, &path, 0..u64::MAX).await.map_err(
            |error| match error {
                Error::Unsealable => Error::WrongKey,
                other => other,
            },
        )?;
        let mut file = tokio::fs::File::create(file).await?;
        while let Some(bytes) = content.try_next().await? {
            file.write_all(&bytes).await?;
        }
        Ok(file.sync_all().await?)
    }

    pub async fn delete(&self, name: &str) -> Result<()> {
        self.place.delete(&path(name)?).await
    }
}

fn path(name: &str) -> Result<String> {
    if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')) {
        return Err(Error::Refused("catalogue names may only have letters, digits, - and _".into()));
    }
    Ok(format!("catalogue/{name}"))
}
