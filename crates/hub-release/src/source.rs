use std::{
    fs::{self, File},
    io::{BufWriter, Write},
    path::{Path, PathBuf},
    pin::pin,
    str::FromStr,
    time::Duration,
};

use bytes::Bytes;
use futures::{Stream, StreamExt, TryStreamExt, stream::BoxStream};
use reqwest::{Client, Response, StatusCode};
use semver::Version;
use tempfile::TempPath;
use tokio_util::io::ReaderStream;
use url::Url;

use crate::{Download, Error, Release, Result, Sealed, package::Check};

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

    /// The release that a hub of a version installs next. It is the newest, or the one that has to come before that, see
    /// [`Release::from`].
    pub async fn next(&self, hub: &Version, open: impl Fn(&Sealed) -> Result<Release>) -> Result<(Sealed, Release)> {
        let mut sealed = self.newest().await?;
        let mut release = open(&sealed)?;
        while let Some(first) = release.from.clone().filter(|first| hub < first) {
            sealed = match self.of(&first).await {
                Err(Error::Nothing) => return Err(Error::First(first)),
                sealed => sealed?,
            };
            let earlier = open(&sealed)?;
            // A folder and a website only have the newest. It also has to come to an end.
            if earlier.version != first || first >= release.version {
                return Err(Error::First(first));
            }
            release = earlier;
        }
        Ok((sealed, release))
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

    /// Gets a file of the release of a certain version, see [`save`].
    pub async fn fetch(
        &self,
        version: &Version,
        download: &Download,
        file: &Path,
        heard: impl FnMut(u64) + Send,
    ) -> Result<()> {
        save(download, file, self.open(version, download).await?, heard).await
    }

    /// The pieces of a download as they come. Nobody has checked them, see [`save`].
    pub async fn open(&self, version: &Version, download: &Download) -> Result<BoxStream<'static, Result<Bytes>>> {
        let url = match self {
            Self::Folder(folder) => {
                // Only a file that is really in there, whatever the name says.
                let name = Path::new(&download.file).file_name().ok_or(Error::Damaged)?;
                let file = tokio::fs::File::open(folder.join(name)).await?;
                return Ok(ReaderStream::with_capacity(file, 1 << 20).err_into().boxed());
            }
            Self::Web(url) => at(url, &download.file)?,
            Self::GitHub(url) => at(url, &format!("releases/download/v{version}/{}", download.file))?,
        };
        Ok(get(url).await?.bytes_stream().err_into().boxed())
    }
}

/// Writes a download into `file` and checks that it is the one that the release means. The file is there only if it is.
/// `heard` hears how many bytes have come.
pub async fn save<E>(
    download: &Download,
    file: &Path,
    pieces: impl Stream<Item = Result<Bytes, E>>,
    heard: impl FnMut(u64) + Send,
) -> Result<()>
where
    Error: From<E>,
{
    Saving::begin(download, file)?.all(pieces, heard).await
}

/// A download on its way into its file, for those who want to see what has come so far.
pub struct Saving<'a> {
    download: &'a Download,
    file: &'a Path,
    part: TempPath,
    check: Check<BufWriter<File>>,
}

impl<'a> Saving<'a> {
    pub fn begin(download: &'a Download, file: &'a Path) -> Result<Self> {
        let folder = file.parent().ok_or_else(|| std::io::Error::other("a download needs a folder"))?;
        fs::create_dir_all(folder)?;
        let (into, part) = tempfile::Builder::new().prefix("download-").tempfile_in(folder)?.into_parts();
        Ok(Self { download, file, part, check: Check::new(BufWriter::new(into)) })
    }

    /// Where it is until all of it has come.
    pub fn part(&self) -> &Path {
        &self.part
    }

    pub async fn all<E>(
        self,
        pieces: impl Stream<Item = Result<Bytes, E>>,
        mut heard: impl FnMut(u64) + Send,
    ) -> Result<()>
    where
        Error: From<E>,
    {
        let Self { download, file, part, mut check } = self;
        let mut pieces = pin!(pieces);
        while let Some(piece) = pieces.next().await {
            check.write_all(&piece?)?;
            heard(check.written);
            if check.written > download.size {
                return Err(Error::Damaged);
            }
        }
        check.flush()?;
        if check.finish() != (download.fingerprint.clone(), download.size) {
            return Err(Error::Damaged);
        }
        part.persist(file).map_err(|error| error.error)?;
        Ok(())
    }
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
    use crate::{Package, Part, ReleaseKey, TARGET, fingerprint, pack};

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
        let download = Download { file: "hub.tar.zst".into(), size, fingerprint: print };
        let package = Package { part: Part::Hub, target: TARGET.into(), download };
        let (version, made) = (Version::new(2, 0, 0), jiff::Timestamp::now());
        let release = Release { version, made, from: None, news: vec![], packages: vec![package], extras: vec![] };
        let key = ReleaseKey::new(&[3; 32]).unwrap();
        fs::write(here.join(RELEASE_FILE), serde_json::to_vec(&release.seal(&key).unwrap()).unwrap()).unwrap();

        let source = Source::Folder(here.to_owned());
        let release = source.newest().await.unwrap().open_from(&[key.fingerprint()]).unwrap();
        let package = &release.package(Part::Hub).unwrap().download;
        let mut last = 0;
        source.fetch(&release.version, package, &here.join("got/hub"), |bytes| last = bytes).await.unwrap();
        assert_eq!(last, size);

        let mut bytes = fs::read(here.join("hub.tar.zst")).unwrap();
        *bytes.last_mut().unwrap() ^= 1;
        fs::write(here.join("hub.tar.zst"), bytes).unwrap();
        let again = source.fetch(&release.version, package, &here.join("got/again"), |_| {}).await;
        assert!(matches!(again, Err(Error::Damaged)));
        assert!(!here.join("got/again").exists());
        assert_eq!(fs::read_dir(here.join("got")).unwrap().count(), 1, "nothing half is left");
    }

    fn sealed(version: &str, from: Option<&str>, key: &ReleaseKey) -> String {
        let (version, made) = (version.parse().unwrap(), jiff::Timestamp::now());
        let from = from.map(|from| from.parse().unwrap());
        let release = Release { version, made, from, news: vec![], packages: vec![], extras: vec![] };
        serde_json::to_string(&release.seal(key).unwrap()).unwrap()
    }

    /// A place like GitHub with these releases, each with the oldest version that it can replace. The last is the newest.
    async fn github(releases: &[(&str, Option<&str>)], key: &ReleaseKey) -> Source {
        let mut router = axum::Router::new();
        for (number, (version, from)) in releases.iter().enumerate() {
            let sealed = sealed(version, *from, key);
            let mut serve = |place: &str| {
                let sealed = sealed.clone();
                let reply = axum::routing::get(async move || sealed);
                router =
                    std::mem::take(&mut router).route(&format!("/home/hub/releases/{place}/{RELEASE_FILE}"), reply);
            };
            serve(&format!("download/v{version}"));
            if number + 1 == releases.len() {
                serve("latest/download");
            }
        }
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, router).await });
        Source::GitHub(format!("http://{address}/home/hub/").parse().unwrap())
    }

    #[tokio::test]
    async fn an_old_hub_takes_the_versions_in_between_that_it_needs() {
        let key = ReleaseKey::new(&[3; 32]).unwrap();
        let open = |sealed: &Sealed| sealed.open_from(&[key.fingerprint()]);
        let next = async |source: &Source, hub: &str| {
            let next = source.next(&hub.parse().unwrap(), open).await;
            next.map(|(sealed, release)| {
                assert_eq!(open(&sealed).unwrap().version, release.version);
                release.version.to_string()
            })
        };
        let first = |next: Result<String>| match next {
            Err(Error::First(version)) => version.to_string(),
            next => panic!("{next:?}"),
        };
        let releases =
            [("0.4.0", None), ("0.9.0", None), ("1.5.0", Some("0.9.0")), ("2.0.0", None), ("3.0.0", Some("1.5.0"))];
        let source = github(&releases, &key).await;
        for (hub, takes) in [("0.4.0", "0.9.0"), ("0.9.0", "1.5.0"), ("1.4.9", "1.5.0"), ("1.5.0", "3.0.0")] {
            assert_eq!(next(&source, hub).await.unwrap(), takes, "{hub}");
        }
        assert_eq!(next(&source, "3.0.0").await.unwrap(), "3.0.0");

        // One that was taken away, and one that needs a later one.
        let source = github(&[("3.0.0", Some("1.5.0"))], &key).await;
        assert_eq!(first(next(&source, "0.4.0").await), "1.5.0");
        let source = github(&[("4.0.0", Some("5.0.0")), ("5.0.0", Some("4.0.0"))], &key).await;
        assert_eq!(first(next(&source, "0.4.0").await), "5.0.0");

        // A folder has only one.
        let folder = tempfile::tempdir().unwrap();
        fs::write(folder.path().join(RELEASE_FILE), sealed("3.0.0", Some("1.5.0"), &key)).unwrap();
        let source = Source::Folder(folder.path().to_owned());
        assert_eq!(first(next(&source, "0.4.0").await), "1.5.0");
        assert_eq!(next(&source, "1.5.0").await.unwrap(), "3.0.0");
    }
}
