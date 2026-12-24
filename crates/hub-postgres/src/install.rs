use std::{
    io::{Cursor, Read},
    path::{Path, PathBuf},
};

use anyhow::{Context, bail, ensure};
use aws_lc_rs::digest;
use data_encoding::HEXLOWER;

pub(crate) const VERSION: &str = "19.0.0";

/// A PostgreSQL build on Maven Central, repackaged from the official installers by the zonky.io project.
struct Build {
    platform: &'static str,
    sha256: &'static str,
}

/// The fingerprints are fixed here on purpose: a tampered download is refused even if the download site is not.
fn build() -> anyhow::Result<Build> {
    let (platform, sha256) = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => ("windows-amd64", "538f61803fb19e959f57831af9e81102ba0e41f782387cfc60a8e55e2fec1bb1"),
        ("linux", "x86_64") => ("linux-amd64", "61dda90676c519d27ad2e0fa080e1ff94b16b01871337cbaf5eb446e16bda147"),
        // A Raspberry Pi and most other small devices.
        ("linux", "aarch64") => ("linux-arm64v8", "2550ff0550957ba530ae638f77d32444883d5e3fcdfc54ea315c8014b5c87534"),
        ("macos", "x86_64") => ("darwin-amd64", "99a17c697cd3be22e3ea40fcabc5a1453c79889bef4620f4f3a85dcb3de12e2c"),
        (os, arch) => bail!("there is no PostgreSQL build for {os} on {arch} yet, please use --database-url"),
    };
    Ok(Build { platform, sha256 })
}

/// Maven Central, and the copy of it that Google keeps for whoever Maven Central is too busy for.
const SITES: [&str; 2] =
    ["https://repo1.maven.org/maven2", "https://maven-central.storage-download.googleapis.com/maven2"];

async fn download(client: &reqwest::Client, url: &str) -> anyhow::Result<Vec<u8>> {
    let reply = client.get(url).send().await.and_then(|reply| reply.error_for_status());
    let reply = reply.map_err(reqwest::Error::without_url);
    let reply = reply.with_context(|| format!("PostgreSQL could not be downloaded from {url}"))?;
    Ok(reply.bytes().await.context("the PostgreSQL download was interrupted")?.into())
}

/// Makes sure PostgreSQL is on disk and returns its folder.
pub(crate) async fn ensure_installed(root: &Path) -> anyhow::Result<PathBuf> {
    let home = root.join(VERSION);
    if home.is_dir() {
        return Ok(home);
    }
    let build = build()?;
    let name = format!("embedded-postgres-binaries-{}", build.platform);
    let path = format!("io/zonky/test/postgres/{name}/{VERSION}/{name}-{VERSION}.jar");
    tracing::info!("Downloading PostgreSQL {VERSION}. This happens only once.");
    // Maven Central refuses programs that do not say what they are.
    let client = reqwest::Client::builder().user_agent("PrivateHomeHub").build()?;
    let mut archive = Err(anyhow::anyhow!("there is nowhere to get PostgreSQL from"));
    for site in SITES {
        archive = download(&client, &format!("{site}/{path}")).await;
        match &archive {
            Ok(_) => break,
            Err(error) => tracing::warn!("{error:#}"),
        }
    }
    let archive = archive?;
    let found = HEXLOWER.encode(digest::digest(&digest::SHA256, &archive).as_ref());
    ensure!(found == build.sha256, "the PostgreSQL download does not have the expected fingerprint, so it was refused");

    let root = root.to_owned();
    tokio::task::spawn_blocking(move || unpack(&archive, &root)).await??;
    Ok(home)
}

/// A PostgreSQL of this major version that is on disk.
pub(crate) fn installed(root: &Path, major: &str) -> Option<PathBuf> {
    let folders = std::fs::read_dir(root).ok()?.flatten().map(|entry| entry.path());
    folders.filter(|path| path.is_dir()).find(|path| {
        path.file_name().and_then(|name| name.to_str()).and_then(|name| name.split('.').next()) == Some(major)
    })
}

fn unpack(archive: &[u8], root: &Path) -> anyhow::Result<()> {
    let mut outer = zip::ZipArchive::new(Cursor::new(archive))?;
    let mut packed = Vec::new();
    for index in 0..outer.len() {
        let mut file = outer.by_index(index)?;
        if file.name()?.ends_with(".txz") {
            file.read_to_end(&mut packed)?;
        }
    }
    ensure!(!packed.is_empty(), "the PostgreSQL download is empty");

    // Unpacked next to its final place and then renamed, so an interrupted start never leaves half an installation.
    std::fs::create_dir_all(root)?;
    let folder = tempfile::Builder::new().prefix("unpacking-").tempdir_in(root)?;
    tar::Archive::new(liblzma::read::XzDecoder::new(packed.as_slice())).unpack(folder.path())?;
    std::fs::rename(folder.keep(), root.join(VERSION))?;
    Ok(())
}
