//! The apps that belong to this version of the hub.

use std::path::PathBuf;

use hub_release::{Error, Part, Release, Result, Sealed, version};

use crate::Updates;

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

    /// The file with the app or the helper for a system. The first device that asks waits until the hub has it.
    pub async fn package_for(&self, part: Part, target: &str) -> Result<PathBuf> {
        let release = self.for_apps().await?.open()?;
        let package = release.package_for(part, target)?;
        let packages = self.0.books.packages();
        let file = packages.join(&package.fingerprint);
        let _alone = self.0.apps.lock().await;
        if !file.exists() {
            forget_others(&packages, &release);
            self.0.setup.source.fetch(&release, package, &file, |_| {}).await?;
        }
        Ok(file)
    }
}

/// Apps of other versions are only in the way.
fn forget_others(packages: &std::path::Path, release: &Release) {
    let Ok(files) = std::fs::read_dir(packages) else { return };
    for file in files.flatten() {
        if release.packages.iter().all(|package| file.file_name() != *package.fingerprint) {
            let _ = std::fs::remove_file(file.path());
        }
    }
}
