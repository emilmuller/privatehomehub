use std::{
    fmt, fs,
    io::{self, Read},
    path::{Path, PathBuf},
    str::FromStr,
};

use anyhow::{Context, ensure};
use hub_blobs::{Catalogue, Key};
use hub_postgres::Snapshots;
use hub_protocol::Era;
use hub_release::Version;
use jiff::{Timestamp, civil::DateTime, tz::TimeZone};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::smart_home;

/// The same rows stand in more than one place, such as in their table and among the last changes. A window this large
/// notices that.
const WINDOW_LOG: u32 = 27;

const ABOUT: &str = "about.json";
const SECRETS: &str = "secrets";
/// What else belongs to the home, and not to this computer.
///
/// - Which device of the Tailscale network the hub is, and the certificates for its address. With them a restored hub has
///   the same address on the internet, and links that people have sent go on working. The rest of that folder is a log.
/// - Whether the hub installs updates by itself. The rest of that folder is programs.
const ALSO: &[&str] = &["tailscale/tailscaled.state", "tailscale/certs", "updates/book.json"];
/// How a snapshot's name says when it was made, in UTC. The names sort by it.
const TIME: &str = "%Y-%m-%dT%H-%M-%S";

/// What a snapshot is called in a backup.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Name {
    pub made: Timestamp,
    /// Which era of the hub it is from. Two hubs that were restored from the same backup can tell by this who wrote it.
    pub era: Uuid,
}

impl fmt::Display for Name {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}_{}", self.made.strftime(TIME), self.era.simple())
    }
}

impl FromStr for Name {
    type Err = anyhow::Error;

    fn from_str(name: &str) -> anyhow::Result<Self> {
        let (made, era) = name.split_once('_').context("this isn't the name of a snapshot")?;
        let made = TimeZone::UTC.to_timestamp(DateTime::strptime(TIME, made)?)?;
        Ok(Self { made, era: era.parse()? })
    }
}

/// All snapshots in a place, the oldest first. Anything else there is left alone.
pub async fn names(catalogue: &Catalogue) -> anyhow::Result<Vec<Name>> {
    let mut names: Vec<Name> = catalogue.names().await?.iter().filter_map(|name| name.parse().ok()).collect();
    names.sort();
    Ok(names)
}

/// What a snapshot says about itself. This comes first in it.
#[derive(Serialize, Deserialize)]
pub struct About {
    /// Of the hub that made it. An older one does not understand its databases.
    pub version: Version,
    /// Whatever happened later may be missing.
    pub made: Timestamp,
    pub era: Era,
}

/// Puts the hub's secrets and all databases into one compressed file.
pub async fn make(
    data: &Path,
    era: &Era,
    snapshots: Option<&Snapshots>,
    key: &Key,
) -> anyhow::Result<(Name, tempfile::TempPath)> {
    // As exact as its name.
    let made = Timestamp::from_second(Timestamp::now().as_second())?;
    let about = About { version: hub_release::version(), made, era: era.clone() };
    let folder = data.join("backup");
    fs::create_dir_all(&folder)?;
    let (file, path) = tempfile::NamedTempFile::new_in(&folder)?.into_parts();
    let mut encoder = zstd::Encoder::new(file, 3)?;
    encoder.long_distance_matching(true)?;
    encoder.window_log(WINDOW_LOG)?;
    let mut archive = tar::Builder::new(encoder);
    add(&mut archive, Path::new(ABOUT), &serde_json::to_vec(&about)?)?;
    ensure!(data.join(SECRETS).is_dir(), "the folder with the hub's secrets is missing");
    keep(&mut archive, data, Path::new(SECRETS))?;
    for part in ALSO {
        // Somebody can set this up again, but not what is in the databases.
        if let Err(error) = keep(&mut archive, data, Path::new(part)) {
            tracing::error!("The snapshot doesn't have {part}: {error}");
        }
    }
    // What protects the key of the safe here means nothing on another computer, so it comes along sealed with the
    // recovery key. A safe that does not open must not keep the rest from being saved.
    match hub_safe::key_for_snapshot(&data.join("secrets/safe"), key) {
        Ok(Some((name, sealed))) => add(&mut archive, &Path::new("secrets/safe").join(name), &sealed)?,
        Ok(None) => {}
        Err(error) => tracing::error!("The snapshot has no key for the safe: {error}"),
    }
    // Nor must a smart home that has trouble. A test of the backup says so.
    let added = match smart_home::copy(data).await {
        Ok(Some(copy)) => smart_home::add(&mut archive, data, copy.path(), key),
        Ok(None) => Ok(()),
        Err(error) => Err(error),
    };
    if let Err(error) = added {
        tracing::error!("The snapshot doesn't have all of the smart home: {error:#}");
    }
    if let Some(snapshots) = snapshots {
        archive = snapshots.add_to(archive, Path::new("postgres")).await?;
    }
    tokio::task::spawn_blocking(move || archive.into_inner()?.finish()?.sync_all()).await??;
    Ok((Name { made, era: era.id }, path))
}

/// Adds a file, or all that is in a folder. The hub replaces some of these files while this reads them, so each is read at
/// once, and one that is gone by then was only there for a moment.
pub(crate) fn keep<W: io::Write>(archive: &mut tar::Builder<W>, data: &Path, at: &Path) -> io::Result<()> {
    let path = data.join(at);
    let kept = if path.is_dir() {
        let mut names = fs::read_dir(&path)?.map(|entry| Ok(entry?.file_name())).collect::<io::Result<Vec<_>>>()?;
        // Not complete yet, see `settings::save`.
        names.retain(|name| !name.to_string_lossy().starts_with(".tmp"));
        names.sort();
        names.into_iter().try_for_each(|name| keep(archive, data, &at.join(name)))
    } else {
        fs::read(&path).and_then(|content| add(archive, at, &content))
    };
    kept.or_else(|error| if error.kind() == io::ErrorKind::NotFound { Ok(()) } else { Err(error) })
}

pub(crate) fn add<W: io::Write>(archive: &mut tar::Builder<W>, path: &Path, content: &[u8]) -> io::Result<()> {
    archive.append_data(&mut header(content.len() as u64), path, content)
}

/// The same for a file that may be too large to be read at once, and that nobody changes meanwhile.
pub(crate) fn add_file<W: io::Write>(archive: &mut tar::Builder<W>, path: &Path, file: &Path) -> io::Result<()> {
    let file = fs::File::open(file)?;
    archive.append_data(&mut header(file.metadata()?.len()), path, file)
}

fn header(size: u64) -> tar::Header {
    let mut header = tar::Header::new_gnu();
    header.set_size(size);
    header.set_mode(0o600);
    header
}

fn open(snapshot: &Path) -> anyhow::Result<tar::Archive<impl Read + use<>>> {
    let mut decoder = zstd::Decoder::new(fs::File::open(snapshot)?)?;
    decoder.window_log_max(WINDOW_LOG)?;
    let mut archive = tar::Archive::new(decoder);
    archive.set_preserve_permissions(true);
    Ok(archive)
}

/// Reads only the beginning.
pub fn about(snapshot: &Path) -> anyhow::Result<About> {
    let mut archive = open(snapshot)?;
    let first = archive.entries()?.next().context("the snapshot is empty")??;
    ensure!(first.path()? == Path::new(ABOUT), "the snapshot doesn't say what it is");
    Ok(serde_json::from_reader(first)?)
}

/// Everything ends up in `folder`, and stays there if the power goes out right after this.
pub async fn unpack(snapshot: PathBuf, folder: PathBuf) -> anyhow::Result<()> {
    // PostgreSQL gives up the rights of an administrator when it starts, and still has to write to what is in there.
    #[cfg(windows)]
    hub_service::own_what_it_creates()?;
    tokio::task::spawn_blocking(move || {
        open(&snapshot)?.unpack(&folder)?;
        fs::remove_file(folder.join(ABOUT))?;
        settle(&folder)?;
        Ok(())
    })
    .await?
}

/// Waits until everything in a folder is on the disk, and not only on its way there.
pub fn settle(folder: &Path) -> io::Result<()> {
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            settle(&entry.path())?;
        } else {
            fs::OpenOptions::new().write(true).open(entry.path())?.sync_all()?;
        }
    }
    // Windows takes care of folders by itself.
    #[cfg(unix)]
    fs::File::open(folder)?.sync_all()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_sort_by_time() {
        let at = |text: &str| Name { made: text.parse().unwrap(), era: Uuid::new_v4() };
        let (first, second) = (at("2026-12-24T21:45:42Z"), at("2026-12-25T06:00:00Z"));
        assert!(first.to_string() < second.to_string());
        assert!(first.to_string().starts_with("2026-12-24T21-45-42_"));
        assert_eq!(first.to_string().parse::<Name>().unwrap(), first);
        assert!("test".parse::<Name>().is_err());
    }
}
