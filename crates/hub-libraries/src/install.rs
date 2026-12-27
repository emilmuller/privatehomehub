//! Puts libraries and everything they need into a folder, the way npm does it: at the top if there is room, and next to
//! whoever needs it if there is another version at the top.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, VecDeque},
    path::{Path, PathBuf},
};

use futures::{StreamExt, TryStreamExt, stream};
use hub_sealed::Import;
use nodejs_semver::{Range, Version};

use crate::{
    LibraryError, Result,
    npm::{self, Dist, Library, Release},
};

/// What a page uses rarely needs more than thirty others.
const MOST: usize = 250;
const AT_ONCE: usize = 8;

/// Something that has to be there for whoever is at `place`.
struct Need {
    /// Such as `node_modules/three`, or nothing for the program itself.
    place: String,
    name: String,
    range: String,
}

/// Returns the versions of those that are wanted.
pub async fn install(
    web: &reqwest::Client,
    wanted: &BTreeSet<Import>,
    folder: &Path,
) -> Result<BTreeMap<String, String>> {
    let ask = |name: String| {
        let web = web.clone();
        async move { npm::library(&web, &name).await }
    };
    let found = choose(wanted, ask).await?;
    let mut all = Vec::with_capacity(found.len());
    for (place, (name, _, dist)) in &found {
        all.push(bring(web.clone(), name.clone(), dist.clone(), folder.join(place)));
    }
    stream::iter(all).buffer_unordered(AT_ONCE).try_collect::<()>().await?;
    let version = |name: &str| found.get(&format!("node_modules/{name}")).map(|(_, version, _)| version.to_string());
    Ok(wanted.iter().filter_map(|one| Some((one.name.clone(), version(&one.name)?))).collect())
}

/// Downloads one and puts it where it belongs.
async fn bring(web: reqwest::Client, name: String, dist: Dist, to: PathBuf) -> Result<()> {
    let packed = npm::download(&web, &name, &dist).await?;
    tokio::task::spawn_blocking(move || npm::unpack(&packed, &name, &to)).await.map_err(std::io::Error::other)?
}

type Found = BTreeMap<String, (String, Version, Dist)>;

/// Which version of what goes where.
async fn choose<A: Future<Output = Result<Library>>>(
    wanted: &BTreeSet<Import>,
    ask: impl Fn(String) -> A,
) -> Result<Found> {
    let mut found = Found::new();
    let mut known: HashMap<String, Library> = HashMap::new();
    let mut needs: VecDeque<Need> = VecDeque::new();
    for one in wanted {
        let range = one.version.clone().unwrap_or_else(|| "latest".into());
        needs.push_back(Need { place: String::new(), name: one.name.clone(), range });
    }
    while let Some(Need { place, name, range }) = needs.pop_front() {
        // Some have another library under this name.
        let (real, range) = match range.strip_prefix("npm:").and_then(|other| other.rsplit_once('@')) {
            Some((real, range)) if !real.is_empty() => (real.to_owned(), range.to_owned()),
            _ => (name.clone(), range),
        };
        if !known.contains_key(&real) {
            known.insert(real.clone(), ask(real.clone()).await?);
        }
        let library = &known[&real];
        let there = nearest(&found, &place, &name);
        if there.is_some_and(|(_, version, _)| fits(library, &range, version)) {
            continue;
        }
        let Some((version, release)) = best(library, &range) else {
            let newest = library.tags.get("latest").cloned().unwrap_or_default();
            return Err(LibraryError::NoVersion { name, version: range, newest });
        };
        if found.len() == MOST {
            return Err(LibraryError::TooLarge(name));
        }
        let at_the_top = format!("node_modules/{name}");
        let at = match found.contains_key(&at_the_top) {
            true if place.is_empty() => {
                let first = found[&at_the_top].1.to_string();
                let newest = format!("{version}, but it uses {first} as well. Write the same version everywhere");
                return Err(LibraryError::NoVersion { name, version: range, newest });
            }
            true => format!("{place}/{at_the_top}"),
            false => at_the_top,
        };
        let peers = release.peer_dependencies.iter();
        let peers =
            peers.filter(|(name, _)| !release.peer_dependencies_meta.get(*name).is_some_and(|peer| peer.optional));
        for (name, range) in release.dependencies.iter().chain(peers) {
            needs.push_back(Need { place: at.clone(), name: name.clone(), range: range.clone() });
        }
        found.insert(at, (real, version, release.dist.clone()));
    }
    Ok(found)
}

/// What somebody at this place would get, which is how every tool looks for it.
fn nearest<'f>(found: &'f Found, place: &str, name: &str) -> Option<&'f (String, Version, Dist)> {
    let mut place = place;
    loop {
        let here =
            if place.is_empty() { format!("node_modules/{name}") } else { format!("{place}/node_modules/{name}") };
        if let Some(there) = found.get(&here) {
            return Some(there);
        }
        if place.is_empty() {
            return None;
        }
        place = place.rfind("/node_modules/").map_or("", |end| &place[..end]);
    }
}

fn fits(library: &Library, range: &str, version: &Version) -> bool {
    match library.tags.get(range) {
        // Whoever wants the newest one is fine with one that somebody else has chosen.
        Some(_) => true,
        None => Range::parse(range).is_ok_and(|range| range.satisfies(version)),
    }
}

/// The newest one if it fits, and otherwise the highest that does.
fn best<'l>(library: &'l Library, range: &str) -> Option<(Version, &'l Release)> {
    let release = |version: &str| Some((Version::parse(version).ok()?, library.versions.get(version)?));
    if let Some(tagged) = library.tags.get(range) {
        return release(tagged);
    }
    let range = Range::parse(range).ok()?;
    let newest = library.tags.get("latest").and_then(|newest| release(newest));
    if let Some(newest) = newest.filter(|(version, _)| range.satisfies(version)) {
        return Some(newest);
    }
    let all = library.versions.keys().filter_map(|version| release(version));
    all.filter(|(version, _)| range.satisfies(version)).max_by(|(a, _), (b, _)| a.cmp(b))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn library(newest: &str, versions: &[(&str, &[(&str, &str)])]) -> Library {
        let versions: BTreeMap<_, _> = versions
            .iter()
            .map(|(version, needs)| {
                let needs: BTreeMap<_, _> = needs.iter().copied().collect();
                (version, json!({ "dependencies": needs }))
            })
            .collect();
        serde_json::from_value(json!({ "dist-tags": { "latest": newest }, "versions": versions })).unwrap()
    }

    async fn chosen(wanted: &[(&str, Option<&str>)]) -> Result<Vec<String>> {
        let wanted = wanted.iter().map(|(name, version)| Import {
            written: (*name).into(),
            name: (*name).into(),
            version: version.map(Into::into),
            file: None,
        });
        let ask = async |name: String| {
            Ok(match &*name {
                "scene" => library("2.0.0", &[("1.4.0", &[]), ("2.0.0", &[]), ("3.0.0-beta.1", &[])]),
                "controls" => library("1.0.0", &[("1.0.0", &[("scene", ">=1.2 <2")])]),
                "map" => library("5.1.0", &[("5.1.0", &[("scene", "^2.0.0"), ("controls", "*")])]),
                name => return Err(LibraryError::Unknown(name.into())),
            })
        };
        let found = choose(&wanted.collect(), ask).await?;
        Ok(found.into_iter().map(|(place, (_, version, _))| format!("{place} {version}")).collect())
    }

    #[tokio::test]
    async fn everybody_gets_a_version_that_fits() {
        assert_eq!(chosen(&[("scene", None)]).await.unwrap(), ["node_modules/scene 2.0.0"]);
        // The first one is at the top, and whoever needs another one has it for itself.
        assert_eq!(
            chosen(&[("map", None)]).await.unwrap(),
            [
                "node_modules/controls 1.0.0",
                "node_modules/controls/node_modules/scene 1.4.0",
                "node_modules/map 5.1.0",
                "node_modules/scene 2.0.0"
            ]
        );
        // One that fits everybody is there once.
        assert_eq!(
            chosen(&[("controls", None), ("scene", Some("1"))]).await.unwrap(),
            ["node_modules/controls 1.0.0", "node_modules/scene 1.4.0"]
        );
        let missing = chosen(&[("scene", Some("7"))]).await.unwrap_err().to_string();
        assert_eq!(missing, "There is no version 7 of scene. The newest is 2.0.0");
        assert!(matches!(chosen(&[("nothing", None)]).await, Err(LibraryError::Unknown(_))));
    }
}
