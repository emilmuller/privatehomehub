//! What the phone showed last, so that it can show it again before the hub answers, or when it does not.

use std::{fs, io, path::Path};

use serde::{Serialize, de::DeserializeOwned};

pub(crate) fn read<T: DeserializeOwned>(file: &Path) -> Option<T> {
    serde_json::from_slice(&fs::read(file).ok()?).ok()
}

pub(crate) fn write(file: &Path, what: &impl Serialize) {
    let write = || {
        fs::create_dir_all(file.parent().unwrap_or(file))?;
        // A phone that is switched off halfway must not lose it.
        let new = file.with_extension("new");
        fs::write(&new, serde_json::to_vec(what)?)?;
        fs::rename(new, file)
    };
    let written: io::Result<()> = write();
    if let Err(error) = written {
        tracing::warn!(%error, "{} could not be saved", file.display());
    }
}
