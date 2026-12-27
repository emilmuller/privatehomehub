//! The apps that belong to this version of the hub.

use std::{io, sync::Arc};

use axum::body::Bytes;
use futures::{StreamExt, stream::BoxStream};
use hub_release::{Download, Error, Part, Release, Result, Sealed, version};

use crate::Updates;

/// A file on its way to a device.
pub struct File {
    pub size: u64,
    pub pieces: BoxStream<'static, io::Result<Bytes>>,
}

impl Updates {
    /// The release this hub comes from, sealed as it was published, so that apps can check it themselves. A hub that was
    /// installed and never updated has to ask for it once.
    pub async fn for_apps(&self) -> Result<Sealed> {
        if let Some(sealed) = self.0.books.this_sealed() {
            return Ok(sealed);
        }
        let _alone = self.0.apps.lock().await;
        if let Some(sealed) = self.0.books.this_sealed() {
            return Ok(sealed);
        }
        let sealed = self.0.setup.source.of(&version()).await?;
        if sealed.open()?.version != version() {
            return Err(Error::Nothing);
        }
        self.0.books.set_this(&sealed)?;
        Ok(sealed)
    }

    /// The app or the helper for a system.
    pub async fn package_for(&self, part: Part, target: &str) -> Result<File, Arc<Error>> {
        let release = self.for_apps().await?.open()?;
        self.file(&release, &release.package_for(part, target)?.download).await
    }

    /// Something that apps left out until somebody needs it, by the fingerprint that the app knows. An app of another
    /// version may need one that this hub has never heard of.
    pub async fn extra_for(&self, fingerprint: &str) -> Result<File, Arc<Error>> {
        let release = self.for_apps().await?.open()?;
        let extra = release.extras.iter().find(|extra| extra.fingerprint == fingerprint).ok_or(Error::Nothing)?;
        self.file(&release, extra).await
    }

    async fn file(&self, release: &Release, download: &Download) -> Result<File, Arc<Error>> {
        let (source, packages) = (&self.0.setup.source, self.0.books.packages());
        let pieces = self.0.passing.pass(source, release, download, &packages).await?;
        Ok(File { size: download.size, pieces: pieces.boxed() })
    }
}
