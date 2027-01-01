//! What npm knows about a library, and the library itself.

use std::{
    collections::BTreeMap,
    io::Read,
    path::{Component, Path},
};

use aws_lc_rs::digest;
use data_encoding::BASE64;
use flate2::read::GzDecoder;
use serde::Deserialize;

use crate::{LibraryError, Result};

const REGISTRY: &str = "https://registry.npmjs.org";
/// The largest ones for 3D have about 20 MB in them, most of which are examples.
const LARGEST: u64 = 80 * 1024 * 1024;

/// All versions of a library.
#[derive(Debug, Deserialize)]
pub struct Library {
    #[serde(rename = "dist-tags", default)]
    pub tags: BTreeMap<String, String>,
    #[serde(default)]
    pub versions: BTreeMap<String, Release>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Release {
    pub dependencies: BTreeMap<String, String>,
    pub peer_dependencies: BTreeMap<String, String>,
    pub peer_dependencies_meta: BTreeMap<String, Peer>,
    pub dist: Dist,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Peer {
    pub optional: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Dist {
    pub tarball: String,
    pub integrity: String,
}

pub async fn library(web: &reqwest::Client, name: &str) -> Result<Library> {
    let address = format!("{REGISTRY}/{}", name.replace('/', "%2f"));
    // Without descriptions and everything else that only people read.
    let asked = web.get(address).header("accept", "application/vnd.npm.install-v1+json").send().await?;
    if asked.status() == reqwest::StatusCode::NOT_FOUND {
        return Err(LibraryError::Unknown(name.into()));
    }
    Ok(asked.error_for_status()?.json().await?)
}

/// What was published, checked against what npm says it is.
pub async fn download(web: &reqwest::Client, name: &str, dist: &Dist) -> Result<Vec<u8>> {
    if !dist.tarball.starts_with(&format!("{REGISTRY}/")) {
        return Err(LibraryError::Damaged(name.into()));
    }
    let answer = web.get(&dist.tarball).send().await?.error_for_status()?;
    if answer.content_length().is_some_and(|length| length > LARGEST) {
        return Err(LibraryError::TooLarge(name.into()));
    }
    let content = answer.bytes().await?.to_vec();
    if is(&content, &dist.integrity) { Ok(content) } else { Err(LibraryError::Damaged(name.into())) }
}

fn is(content: &[u8], integrity: &str) -> bool {
    let sum = BASE64.encode(digest::digest(&digest::SHA512, content).as_ref());
    integrity.split_whitespace().any(|one| one.strip_prefix("sha512-") == Some(&*sum))
}

/// Puts the files of a library into a folder, without what no page needs.
pub fn unpack(packed: &[u8], name: &str, folder: &Path) -> Result<()> {
    let mut files = tar::Archive::new(GzDecoder::new(packed).take(LARGEST * 4));
    for file in files.entries()? {
        let mut file = file?;
        let path = file.path()?.into_owned();
        // Everything is in a folder that mostly is called `package`.
        let path: std::path::PathBuf = path.components().skip(1).collect();
        let stays_inside = path.components().all(|part| matches!(part, Component::Normal(_)));
        let shown = path.to_string_lossy();
        let is_needed = ![".map", ".md", ".d.ts", ".d.mts", ".d.cts"].iter().any(|end| shown.ends_with(end));
        if !file.header().entry_type().is_file() || !stays_inside || shown.is_empty() || !is_needed {
            continue;
        }
        if file.size() > LARGEST {
            return Err(LibraryError::TooLarge(name.into()));
        }
        let to = folder.join(&path);
        if let Some(around) = to.parent() {
            std::fs::create_dir_all(around)?;
        }
        std::io::copy(&mut file, &mut std::fs::File::create(to)?)?;
    }
    Ok(())
}

/// One file out of a library.
pub fn one_file(packed: &[u8], path: &str) -> Result<Option<Vec<u8>>> {
    Ok(files(packed, |known| known == path)?.pop().map(|(_, content)| content))
}

/// Those files out of a library that somebody wants, with their whole paths.
pub fn files(packed: &[u8], is_wanted: impl Fn(&str) -> bool) -> Result<Vec<(String, Vec<u8>)>> {
    let mut found = Vec::new();
    for file in tar::Archive::new(GzDecoder::new(packed)).entries()? {
        let mut file = file?;
        let path = file.path()?.to_string_lossy().into_owned();
        if is_wanted(&path) {
            let mut content = Vec::with_capacity(file.size() as usize);
            file.read_to_end(&mut content)?;
            found.push((path, content));
        }
    }
    Ok(found)
}
