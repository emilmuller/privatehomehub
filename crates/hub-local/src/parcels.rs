//! Files on their way between the hub and a folder on this computer, however large. The hub gives each one a number that
//! only this computer can use, and only until the file has arrived.

use std::{ffi::OsStr, fs, io, path::Path};

use hub_client::protocol::ai::computers::FileKnown;
use uuid::Uuid;

use crate::{
    asks::{chosen, in_words, tame},
    folders::Folders,
    line::Line,
    place::{free_name, inside},
    room,
};

/// Puts a file from the hub into a folder, or into one that is `within` it. Returns the way to it from there.
pub async fn fetch(
    worker: &dyn Line,
    folders: &Folders,
    folder: &str,
    within: &str,
    name: &str,
    parcel: Uuid,
) -> Result<String, String> {
    let folder = chosen(folders, folder)?;
    // Whatever is only half there must not look like a file that somebody can use.
    let coming = tempfile::Builder::new().prefix(".coming-").tempfile_in(&*folder).map_err(|error| in_words(&error))?;
    let mut file = tokio::fs::File::from_std(coming.reopen().map_err(|error| in_words(&error))?);
    receive(worker, folders, &folder, parcel, &mut file).await?;
    drop(file);
    let steps: Vec<String> = within.split('/').map(tame).filter(|step| !step.is_empty()).collect();
    let within = steps.join("/");
    let place = if within.is_empty() { folder.to_path_buf() } else { inside(&folder, &within)? };
    fs::create_dir_all(&place).map_err(|error| in_words(&error))?;
    let called = name_it(coming, &place, name).map_err(|error| in_words(&error))?;
    folders.has_others(&folder);
    let path = if within.is_empty() { called } else { format!("{within}/{called}") };
    if folders.is_the_hub() {
        folders.has_copy(&folder, &path);
    }
    Ok(path)
}

/// Writes down what is in a parcel, for something in this folder.
pub async fn receive(
    worker: &dyn Line,
    folders: &Folders,
    folder: &Path,
    parcel: Uuid,
    file: &mut tokio::fs::File,
) -> Result<(), String> {
    let fetched = worker.fetch(parcel, file);
    let fetched = match folders.is_the_hub() {
        true => tokio::select! {
            fetched = fetched => fetched,
            () = room::is_gone(folder) => return Err(NO_ROOM.into()),
        },
        false => fetched.await,
    };
    fetched.map_err(|error| error.to_string())
}

pub const NO_ROOM: &str = "The hub doesn't have enough storage for this";

fn name_it(coming: tempfile::NamedTempFile, folder: &Path, name: &str) -> io::Result<String> {
    let name = Some(tame(name)).filter(|name| !name.is_empty()).unwrap_or_else(|| "file".into());
    // It can have come before. Then a second one would only be in the way.
    if is_same(&folder.join(&name), coming.path()).unwrap_or(false) {
        return Ok(name);
    }
    let (called, _) = free_name(folder, OsStr::new(&name))?;
    let there = folder.join(&called);
    // Files that are only for a moment are for nobody else, and this one is an ordinary one from now on.
    let usual = fs::metadata(&there)?.permissions();
    let file = coming.persist(&there).map_err(|error| error.error)?;
    file.set_permissions(usual)?;
    Ok(called)
}

fn is_same(one: &Path, other: &Path) -> io::Result<bool> {
    if fs::metadata(one)?.len() != fs::metadata(other)?.len() {
        return Ok(false);
    }
    Ok(content_of(one)?.1 == content_of(other)?.1)
}

/// How large a file is, and the hash of what is in it.
fn content_of(place: &Path) -> io::Result<(u64, blake3::Hash)> {
    let mut content = blake3::Hasher::new();
    let size = io::copy(&mut fs::File::open(place)?, &mut content)?;
    Ok((size, content.finalize()))
}

pub fn measure(folders: &Folders, folder: &str, path: &str) -> Result<FileKnown, String> {
    let place = inside(&chosen(folders, folder)?, path)?;
    let name = place.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let (size, content) = content_of(&place).map_err(|error| format!("{path}: {}", in_words(&error)))?;
    Ok(FileKnown { name, size, content: content.as_bytes().to_vec().into() })
}

pub async fn send(worker: &dyn Line, folders: &Folders, folder: &str, path: &str, parcel: Uuid) -> Result<(), String> {
    let place = inside(&chosen(folders, folder)?, path)?;
    worker.send(parcel, &place).await.map_err(|error| error.to_string())
}
