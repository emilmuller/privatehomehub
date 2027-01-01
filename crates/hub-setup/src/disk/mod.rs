//! Writes the system of a hub onto a memory card or a USB stick, see `image` in the repository. Only Windows for now: on
//! other systems, people do it with a program that they have for such things.

#[cfg(any(windows, test))]
mod copy;
#[cfg(any(windows, test))]
mod table;
#[cfg(windows)]
mod windows;

use std::path::{Path, PathBuf};

use hub_release::Source;
use serde::{Deserialize, Serialize};

use crate::{Error, Result, hub::find};

/// Whether [`disks`] finds some on this system, and [`write_disk`] works.
pub const WRITES_DISKS: bool = cfg!(windows);
/// What the app starts with when it writes onto a disk with the rights of an administrator.
pub const WRITE_DISK: &str = "--write-disk";

/// A memory card or a USB stick in this computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Disk {
    /// How the system counts it.
    number: u32,
    /// Such as "SanDisk Ultra".
    pub name: String,
    pub size: u64,
    /// Where it shows its files, such as `E:\`.
    pub places: Vec<PathBuf>,
}

/// How far it is, each from 0 to 1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Writing {
    Getting(f32),
    Writing(f32),
    /// Reading everything back.
    Checking(f32),
}

/// What the program with the rights says to the app.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Says {
    Writing(f32),
    Checking(f32),
    Done,
    Failed(String),
}

/// The cards and sticks that are in this computer. Never a disk that somebody could miss without noticing what it is,
/// such as the one of the computer or a big one for backups.
pub fn disks() -> Vec<Disk> {
    #[cfg(windows)]
    return windows::disks();
    #[cfg(not(windows))]
    Vec::new()
}

/// Downloads what belongs onto a card or a stick, for the version of this app.
pub async fn get_image(heard: impl Fn(Writing) + Send + Sync) -> Result<PathBuf> {
    let (source, sealed) = find(None).await?;
    let release = sealed.open()?;
    let name = Source::CARD_FILE;
    let image = release.extras.iter().find(|extra| extra.file == name).ok_or(hub_release::Error::Nothing)?;
    let file = std::env::temp_dir().join(format!("PrivateHomeHub-{}", release.version)).join(name);
    // It stays until it is on a disk, so that nobody has to wait again when the first disk doesn't work.
    let there = tokio::task::spawn_blocking({
        let file = file.clone();
        move || hub_release::fingerprint(&file)
    });
    if let Ok(Ok(there)) = there.await
        && there == (image.fingerprint.clone(), image.size)
    {
        return Ok(file);
    }
    let size = image.size.max(1) as f32;
    source.fetch(&release.version, image, &file, |bytes| heard(Writing::Getting(bytes as f32 / size))).await?;
    Ok(file)
}

/// Takes away what [`get_image`] has downloaded.
pub fn forget_image(image: &Path) {
    if let Some(folder) = image.parent().filter(|folder| folder.starts_with(std::env::temp_dir())) {
        let _ = std::fs::remove_dir_all(folder);
    }
}

/// Writes an image over everything on a disk and checks it. The system asks for an administrator first.
pub async fn write_disk(image: &Path, disk: &Disk, heard: impl Fn(Writing) + Send + Sync) -> Result<()> {
    if disk.places.iter().any(|place| image.starts_with(place)) {
        return Err(Error::NotSuited("this file is on the same disk".into()));
    }
    #[cfg(windows)]
    return windows::write_as_administrator(image, disk, heard).await;
    #[cfg(not(windows))]
    {
        let _ = heard;
        Err(Error::NotSuited("the app can only do this on Windows".into()))
    }
}

/// The program for [`WRITE_DISK`], with what came after that. Whoever started it hears how it goes.
pub fn write_disk_for_app(#[cfg_attr(not(windows), expect(unused_variables))] asked: &[String]) -> std::io::Result<()> {
    #[cfg(windows)]
    return windows::write_for_app(asked);
    #[cfg(not(windows))]
    Err(std::io::ErrorKind::Unsupported.into())
}

/// Hears what [`write_disk_for_app`] says until it is done.
#[cfg_attr(not(windows), allow(dead_code))]
async fn listen(said: impl tokio::io::AsyncBufRead + Unpin, heard: &impl Fn(Writing)) -> Result<()> {
    let mut lines = tokio::io::AsyncBufReadExt::lines(said);
    while let Some(line) = lines.next_line().await? {
        match serde_json::from_str(&line) {
            Ok(Says::Writing(part)) => heard(Writing::Writing(part)),
            Ok(Says::Checking(part)) => heard(Writing::Checking(part)),
            Ok(Says::Done) => return Ok(()),
            Ok(Says::Failed(why)) => return Err(Error::Hub(why)),
            Err(error) => return Err(std::io::Error::other(error).into()),
        }
    }
    Err(Error::Hub("the program that writes the disk ended without an answer".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_app_hears_how_it_goes() {
        let heard = parking_lot::Mutex::new(Vec::new());
        let hear = |writing| heard.lock().push(writing);
        let said =
            [Says::Writing(0.5), Says::Checking(1.), Says::Done].map(|says| serde_json::to_string(&says).unwrap());
        listen(said.join("\n").as_bytes(), &hear).await.unwrap();
        assert_eq!(*heard.lock(), [Writing::Writing(0.5), Writing::Checking(1.)]);
        let failed = serde_json::to_string(&Says::Failed("no".into())).unwrap();
        assert!(matches!(listen(failed.as_bytes(), &hear).await, Err(Error::Hub(why)) if why == "no"));
        assert!(matches!(listen(&b""[..], &hear).await, Err(Error::Hub(_))));
    }
}
