use std::{
    fs,
    io::{BufWriter, Write},
    path::{Path, PathBuf},
    pin::pin,
    str::FromStr,
    time::Duration,
};

use bytes::Bytes;
use futures::{Stream, StreamExt};
use reqwest::{Client, Response, StatusCode};
use semver::Version;
use tokio_util::io::ReaderStream;
use url::Url;

use crate::{Error, Package, Release, Result, Sealed, package::Check};

/// The name of the file that says what is in a release.
pub const RELEASE_FILE: &str = "release.json";

/// A release is a few kilobytes. Whoever sends more has something else in mind.
const MOST: u64 = 1 << 20;

/// Where new versions come from. Nobody has to trust it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// The releases of a project on GitHub, which keeps all of them.
    GitHub(Url),
    /// Any web server with `release.json` and the packages in one place.
    Web(Url),
    /// The same on a disk or a memory stick.
    Folder(PathBuf),
}

/// The app under the name that people download it by. It puts itself in place when they open it.
const SETUP_FILE: &str = "PrivateHomeHubSetup.exe";
const HELPER_SCRIPT: &str = "helper.sh";

impl FromStr for Source {
    type Err = Error;

    fn from_str(place: &str) -> Result<Self> {
        match Url::parse(place) {
            Ok(mut url) if matches!(url.scheme(), "http" | "https") => {
                if !url.path().ends_with('/') {
                    url.set_path(&format!("{}/", url.path()));
                }
                let is_project = url.path_segments().is_some_and(|parts| parts.count() == 3);
                Ok(if url.host_str() == Some("github.com") && is_project { Self::GitHub(url) } else { Self::Web(url) })
            }
            // `C:\` looks like an address too.
            _ => Ok(Self::Folder(std::path::absolute(place)?)),
        }
    }
}

impl Source {
    /// Where people get the app who do not have it yet. Nothing if that is not a place that others can go to.
    pub fn app(&self) -> Option<Url> {
        match self {
            Self::GitHub(url) => at(url, &format!("releases/latest/download/{SETUP_FILE}")).ok(),
            Self::Web(url) => at(url, SETUP_FILE).ok(),
            Self::Folder(_) => None,
        }
    }

    /// The script that lets the AI work on a computer without the app.
    pub fn helper(&self) -> Option<Url> {
        match self {
            Self::GitHub(url) => at(url, &format!("releases/latest/download/{HELPER_SCRIPT}")).ok(),
            Self::Web(url) => at(url, HELPER_SCRIPT).ok(),
            Self::Folder(_) => None,
        }
    }

    /// Who hears that somebody asks. `None` for a folder.
    pub fn host(&self) -> Option<&str> {
        match self {
            Self::GitHub(url) | Self::Web(url) => url.host_str(),
            Self::Folder(_) => None,
        }
    }

    /// The newest release, still sealed.
    pub async fn newest(&self) -> Result<Sealed> {
        self.sealed(None).await
    }

    /// The release of a certain version. Only GitHub has more than the newest.
    pub async fn of(&self, version: &Version) -> Result<Sealed> {
        self.sealed(Some(version)).await
    }

    async fn sealed(&self, version: Option<&Version>) -> Result<Sealed> {
        let url = match (self, version) {
            (Self::Folder(folder), _) => {
                let text = match fs::read(folder.join(RELEASE_FILE)) {
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Err(Error::Nothing),
                    text => text?,
                };
                return serde_json::from_slice(&text).map_err(|_| Error::Damaged);
            }
            (Self::Web(url), _) => at(url, RELEASE_FILE)?,
            (Self::GitHub(url), None) => at(url, &format!("releases/latest/download/{RELEASE_FILE}"))?,
            (Self::GitHub(url), Some(version)) => at(url, &format!("releases/download/v{version}/{RELEASE_FILE}"))?,
        };
        let mut reply = get(url).await?;
        let mut text = Vec::new();
        while let Some(piece) = reply.chunk().await? {
            text.extend_from_slice(&piece);
            if text.len() as u64 > MOST {
                return Err(Error::Damaged);
            }
        }
        serde_json::from_slice(&text).map_err(|_| Error::Damaged)
    }

    /// Gets a package, see [`save`].
    pub async fn fetch(
        &self,
        release: &Release,
        package: &Package,
        file: &Path,
        heard: impl FnMut(u64) + Send,
    ) -> Result<()> {
        let url = match self {
            Self::Folder(folder) => {
                // Only a file that is really in there, whatever the name says.
                let name = Path::new(&package.file).file_name().ok_or(Error::Damaged)?;
                let from = tokio::fs::File::open(folder.join(name)).await?;
                return save(package, file, ReaderStream::with_capacity(from, 1 << 20), heard).await;
            }
            Self::Web(url) => at(url, &package.file)?,
            Self::GitHub(url) => at(url, &format!("releases/download/v{}/{}", release.version, package.file))?,
        };
        save(package, file, get(url).await?.bytes_stream(), heard).await
    }
}

/// Writes a package into `file` and checks that it is the one that the release means. The file is there only if it is.
/// `heard` hears how many bytes have come.
pub async fn save<E>(
    package: &Package,
    file: &Path,
    pieces: impl Stream<Item = Result<Bytes, E>>,
    mut heard: impl FnMut(u64) + Send,
) -> Result<()>
where
    Error: From<E>,
{
    let folder = file.parent().ok_or_else(|| std::io::Error::other("a download needs a folder"))?;
    fs::create_dir_all(folder)?;
    let (part, path) = tempfile::Builder::new().prefix("download-").tempfile_in(folder)?.into_parts();
    let mut check = Check::new(BufWriter::new(part));
    let mut pieces = pin!(pieces);
    while let Some(piece) = pieces.next().await {
        check.write_all(&piece?)?;
        heard(check.written);
        if check.written > package.size {
            return Err(Error::Damaged);
        }
    }
    check.flush()?;
    if check.finish() != (package.fingerprint.clone(), package.size) {
        return Err(Error::Damaged);
    }
    path.persist(file).map_err(|error| error.error)?;
    Ok(())
}

fn at(base: &Url, file: &str) -> Result<Url> {
    base.join(file).map_err(|_| Error::Nothing)
}

async fn get(url: Url) -> Result<Response> {
    // Says nothing about the home that asks.
    let client = Client::builder()
        .user_agent("PrivateHomeHub")
        .connect_timeout(Duration::from_secs(20))
        .read_timeout(Duration::from_secs(60))
        .build()?;
    let reply = client.get(url).send().await?;
    if reply.status() == StatusCode::NOT_FOUND {
        return Err(Error::Nothing);
    }
    Ok(reply.error_for_status()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Part, ReleaseKey, TARGET, fingerprint, pack};

    #[test]
    fn places_are_told_apart() {
        let source = |place: &str| place.parse::<Source>().unwrap();
        assert!(matches!(source("https://github.com/emilmuller/privatehomehub"), Source::GitHub(_)));
        assert!(matches!(source("https://github.com/emilmuller/privatehomehub/"), Source::GitHub(_)));
        assert!(matches!(source("https://example.com/hub"), Source::Web(url) if url.path() == "/hub/"));
        assert!(matches!(source("/media/stick"), Source::Folder(_)));
        assert!(matches!(source(r"C:\releases"), Source::Folder(_)));
        let app = |place: &str| source(place).app().map(String::from);
        let there = "https://github.com/emilmuller/privatehomehub/releases/latest/download/PrivateHomeHubSetup.exe";
        assert_eq!(app("https://github.com/emilmuller/privatehomehub").as_deref(), Some(there));
        assert_eq!(app("https://example.com/hub").as_deref(), Some("https://example.com/hub/PrivateHomeHubSetup.exe"));
        assert_eq!(app("/media/stick"), None);
    }

    #[tokio::test]
    async fn a_package_that_was_changed_on_the_way_is_refused() {
        let folder = tempfile::tempdir().unwrap();
        let here = folder.path();
        fs::write(here.join("homehub-server"), "new").unwrap();
        pack(&[&here.join("homehub-server")], &here.join("hub.tar.zst")).unwrap();
        let (print, size) = fingerprint(&here.join("hub.tar.zst")).unwrap();
        let package =
            Package { part: Part::Hub, target: TARGET.into(), file: "hub.tar.zst".into(), size, fingerprint: print };
        let (version, made) = (Version::new(2, 0, 0), jiff::Timestamp::now());
        let release = Release { version, made, news: vec![], packages: vec![package] };
        let key = ReleaseKey::new(&[3; 32]).unwrap();
        fs::write(here.join(RELEASE_FILE), serde_json::to_vec(&release.seal(&key).unwrap()).unwrap()).unwrap();

        let source = Source::Folder(here.to_owned());
        let release = source.newest().await.unwrap().open_from(&[key.fingerprint()]).unwrap();
        let package = release.package(Part::Hub).unwrap();
        let mut last = 0;
        source.fetch(&release, package, &here.join("got/hub"), |bytes| last = bytes).await.unwrap();
        assert_eq!(last, size);

        let mut bytes = fs::read(here.join("hub.tar.zst")).unwrap();
        *bytes.last_mut().unwrap() ^= 1;
        fs::write(here.join("hub.tar.zst"), bytes).unwrap();
        let again = source.fetch(&release, package, &here.join("got/again"), |_| {}).await;
        assert!(matches!(again, Err(Error::Damaged)));
        assert!(!here.join("got/again").exists());
        assert_eq!(fs::read_dir(here.join("got")).unwrap().count(), 1, "nothing half is left");
    }
}
