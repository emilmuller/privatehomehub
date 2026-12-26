//! Files on their way between the hub and a folder on this computer, however large. The hub gives each one a number that
//! only this computer can use, and only until the file has arrived.

use std::{ffi::OsStr, fs, io, path::Path};

use hub_client::{Worker, protocol::ai::computers::FileKnown};
use uuid::Uuid;

use crate::{
    asks::{chosen, in_words, tame},
    folders::Folders,
    place::{free_name, inside},
};

/// Puts a file from the hub into a folder. Returns what it is called there.
pub async fn fetch(
    worker: &Worker,
    folders: &Folders,
    folder: &str,
    name: &str,
    parcel: Uuid,
) -> Result<String, String> {
    let folder = chosen(folders, folder)?;
    // Whatever is only half there must not look like a file that somebody can use.
    let coming = tempfile::Builder::new().prefix(".coming-").tempfile_in(&*folder).map_err(|error| in_words(&error))?;
    let mut file = tokio::fs::File::from_std(coming.reopen().map_err(|error| in_words(&error))?);
    worker.fetch(parcel, &mut file).await.map_err(|error| error.to_string())?;
    drop(file);
    let called = name_it(coming, &folder, name).map_err(|error| in_words(&error))?;
    folders.has_others(&folder);
    Ok(called)
}

fn name_it(coming: tempfile::NamedTempFile, folder: &Path, name: &str) -> io::Result<String> {
    let name = Some(tame(name)).filter(|name| !name.is_empty()).unwrap_or_else(|| "file".into());
    let (called, _) = free_name(folder, OsStr::new(&name))?;
    let there = folder.join(&called);
    // Files that are only for a moment are for nobody else, and this one is an ordinary one from now on.
    let usual = fs::metadata(&there)?.permissions();
    let file = coming.persist(&there).map_err(|error| error.error)?;
    file.set_permissions(usual)?;
    Ok(called)
}

pub fn measure(folders: &Folders, folder: &str, path: &str) -> Result<FileKnown, String> {
    let place = inside(&chosen(folders, folder)?, path)?;
    let name = place.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let read = || {
        let mut file = fs::File::open(&place)?;
        let mut content = blake3::Hasher::new();
        let size = io::copy(&mut file, &mut content)?;
        Ok((size, content.finalize().as_bytes().to_vec().into()))
    };
    let (size, content) = read().map_err(|error: io::Error| format!("{path}: {}", in_words(&error)))?;
    Ok(FileKnown { name, size, content })
}

pub async fn send(worker: &Worker, folders: &Folders, folder: &str, path: &str, parcel: Uuid) -> Result<(), String> {
    let place = inside(&chosen(folders, folder)?, path)?;
    worker.send(parcel, &place).await.map_err(|error| error.to_string())
}
