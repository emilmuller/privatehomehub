//! Downloads what a link leads to, and nothing before somebody has asked for it.

use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

use axum::http::{HeaderMap, StatusCode};
use data_encoding::HEXLOWER_PERMISSIVE;
use futures::{StreamExt, stream};
use hub_agent_files::skill;
use hub_internet::Internet;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use url::Url;

use crate::{
    Error,
    link::Repository,
    read::{self, Contents},
    unpack::{Archive, Folder, leading},
};

/// The archive of a whole repository. Larger ones have a zip file of the skill, or nobody would use them.
const LARGEST_ARCHIVE: usize = 160 * 1024 * 1024;
/// A file, or everything of one skill.
const LARGEST_FILE: usize = 24 * 1024 * 1024;
const LARGEST_LIST: usize = 2 * 1024 * 1024;
/// A text with instructions.
const LARGEST_TEXT: usize = 512 * 1024;
/// How many files one with instructions may refer to, together with those that these refer to.
const MOST_REFERRED: usize = 40;
/// How many skills of a website somebody sees at once.
const MOST_SKILLS: usize = 60;
const MOST_FILES: usize = 200;
const AT_ONCE: usize = 6;
/// Before the hub asks a website again that has a problem of its own.
const PAUSE: Duration = Duration::from_secs(1);
/// How many slashes the name of a branch may have.
const SLASHES: usize = 3;
/// Where websites say which skills they have, the newest place first. The second one is from before there was a standard.
const LISTS: [&str; 2] = [".well-known/agent-skills/index.json", ".well-known/skills/index.json"];
const NEWEST: &str = "https://schemas.agentskills.io/discovery/0.2.0/";

/// What was in a repository.
pub struct Fetched {
    pub contents: Contents,
    /// The branch or the tag that somebody asked for.
    pub branch: Option<String>,
    /// What the repository was like at that time.
    pub commit: Option<String>,
    /// Where the paths begin.
    pub within: String,
}

async fn get(internet: &Internet, address: &str, most: usize) -> Result<Option<(HeaderMap, Vec<u8>)>, Error> {
    let ask = async || internet.get(address, HeaderMap::new()).await.map_err(unreachable);
    let mut answer = ask().await?;
    if is_for_now(answer.status()) {
        tokio::time::sleep(PAUSE).await;
        answer = ask().await?;
    }
    let status = answer.status();
    // Websites say this about pages that only some people may see.
    if matches!(status, StatusCode::NOT_FOUND | StatusCode::GONE | StatusCode::FORBIDDEN | StatusCode::UNAUTHORIZED) {
        return Ok(None);
    }
    if !status.is_success() {
        return Err(Error::Later(refusal(status)));
    }
    let headers = answer.headers().clone();
    let bytes = hub_internet::read(answer, most).await.map_err(|error| match error {
        hub_internet::Problem::TooLarge => Error::Invalid(
            "This is too large for the hub to open. If you only want one file, paste the link to that file".into(),
        ),
        error => unreachable(error),
    })?;
    Ok(Some((headers, bytes)))
}

/// It has nothing to do with what somebody asked for, and is mostly over soon.
fn is_for_now(status: StatusCode) -> bool {
    status.is_server_error() || status == StatusCode::TOO_MANY_REQUESTS
}

fn refusal(status: StatusCode) -> String {
    let code = status.as_u16();
    let why = match status {
        StatusCode::TOO_MANY_REQUESTS => "is getting too many requests",
        status if status.is_server_error() => "has a problem of its own",
        _ => return format!("The website answered with an error ({code})"),
    };
    format!("The website {why} right now (error {code}). Try again in a few minutes")
}

fn unreachable(error: hub_internet::Problem) -> Error {
    Error::Later(error.to_string())
}

/// Reading archives takes a while, and nothing else should wait for that.
pub async fn unpacked(archive: Archive, within: String) -> Result<(Contents, Option<String>), Error> {
    let work = tokio::task::spawn_blocking(move || read::archive(&archive, &within));
    work.await.map_err(|error| Error::Later(error.to_string()))?
}

pub async fn repository(internet: &Internet, at: &Repository) -> Result<Fetched, Error> {
    // The first part is the version, and if there is none like that, it is a longer one.
    let most = at.within.len().min(SLASHES);
    let splits = if most == 0 { 0..=0 } else { 1..=most };
    for split in splits {
        let (version, within) = at.within.split_at(split);
        let branch = (split > 0).then(|| version.join("/"));
        let within = within.join("/");
        if let Some(branch) = &branch
            && let Some(contents) = one_file(internet, at, branch, &within).await?
        {
            return Ok(Fetched { contents, branch: Some(branch.clone()), commit: None, within });
        }
        let address = at.archive(branch.as_deref());
        let Some((_, bytes)) = get(internet, &address, LARGEST_ARCHIVE).await? else { continue };
        let Ok(archive) = Archive::new(bytes) else { continue };
        let (contents, commit) = unpacked(archive, within.clone()).await?;
        return Ok(Fetched { contents, branch, commit, within });
    }
    Err(Error::NotFound(format!(
        "There's no public repository “{}” on {}. If it's private, download it as a zip file and choose that instead",
        at.name,
        at.site.name(),
    )))
}

/// The rules in a file, without everything around it, which can be thousands of times as large. `None` if the link leads
/// to something else.
async fn one_file(internet: &Internet, at: &Repository, version: &str, path: &str) -> Result<Option<Contents>, Error> {
    let name = path.rsplit('/').next().unwrap_or(path);
    // The other files of a skill are beside its text.
    if !name.contains('.') || name.eq_ignore_ascii_case(skill::FILE) {
        return Ok(None);
    }
    let get = async |path: &str| -> Result<Option<Vec<u8>>, Error> {
        let get = async |path: &str| get(internet, &at.file(version, path), LARGEST_TEXT).await;
        let Some((_, bytes)) = get(path).await? else { return Ok(None) };
        let Some(to) = stands_for(path, &bytes) else { return Ok(Some(bytes)) };
        Ok(Some(get(&to).await?.map_or(bytes, |(_, bytes)| bytes)))
    };
    let Some(bytes) = get(path).await? else { return Ok(None) };
    let mut files = Folder::from([(path.to_owned(), bytes)]);
    let mut asked = BTreeSet::new();
    loop {
        let (contents, missing) = read::rules_in(&files, path)?;
        let missing: Vec<_> = missing.into_iter().filter(|path| !asked.contains(path)).collect();
        if missing.is_empty() || asked.len() + missing.len() > MOST_REFERRED {
            return Ok(Some(contents));
        }
        let get = &get;
        let found = missing.iter().cloned().map(|path| async move {
            let found = get(&path).await;
            (path, found)
        });
        let found: Vec<_> = stream::iter(found).buffered(AT_ONCE).collect().await;
        for (path, found) in found {
            // What isn't there stays a word in the text, as in an archive.
            if let Ok(Some(bytes)) = found {
                files.insert(path, bytes);
            }
        }
        asked.extend(missing);
    }
}

/// The other file that this one is a link to. Alone, it is only the path of that file.
fn stands_for(path: &str, bytes: &[u8]) -> Option<String> {
    let to = std::str::from_utf8(bytes).ok()?;
    let is_path = to.contains('.') && !to.starts_with('@') && !to.contains(char::is_whitespace) && to.len() < 500;
    is_path.then(|| leading(path, to)).flatten()
}

/// A file with a skill in it, or a website that says which ones it has, with the link that leads there again. `None` if
/// there is nothing.
pub async fn web(internet: &Internet, url: &Url) -> Result<Option<(String, Contents)>, Error> {
    let fetched = |contents| (url.to_string(), contents);
    let path = url.path().to_lowercase();
    let is_file = [".md", ".mdc", ".zip", ".skill", ".tar.gz", ".tgz"].iter().any(|end| path.ends_with(end));
    if !is_file && let Some((contents, link)) = listed(internet, url).await? {
        return Ok(Some((link.to_string(), contents)));
    }
    let Some((headers, bytes)) = get(internet, url.as_str(), LARGEST_FILE).await? else {
        return if is_file { Err(Error::NotFound("There's nothing at this address".into())) } else { Ok(None) };
    };
    let bytes = match Archive::new(bytes) {
        Ok(archive) => return Ok(Some(fetched(unpacked(archive, String::new()).await?.0))),
        Err(bytes) => bytes,
    };
    let kind = headers.get("content-type").and_then(|kind| kind.to_str().ok()).unwrap_or_default();
    if kind.starts_with("text/html") {
        return Ok(None);
    }
    let Ok(text) = String::from_utf8(bytes) else { return Ok(None) };
    let name = url.path_segments().and_then(|mut parts| parts.next_back()).unwrap_or_default();
    match read::text(name, &text) {
        // Any other text is not meant for assistants.
        Ok(contents) if is_file || !contents.skills.is_empty() => Ok(Some(fetched(contents))),
        Ok(_) => Ok(None),
        Err(error) => {
            if is_file {
                Err(error)
            } else {
                Ok(None)
            }
        }
    }
}

#[derive(Deserialize)]
struct List {
    #[serde(default, rename = "$schema")]
    schema: Option<String>,
    skills: Vec<Entry>,
}

#[derive(Deserialize)]
struct Entry {
    name: String,
    /// `skill-md` or `archive`.
    #[serde(default, rename = "type")]
    kind: Option<String>,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    digest: Option<String>,
    /// How the first version said what there is.
    #[serde(default)]
    files: Vec<String>,
}

/// What a website says about its skills: below this address, or for all of it.
async fn listed(internet: &Internet, url: &Url) -> Result<Option<(Contents, Url)>, Error> {
    let mut folder = url.clone();
    folder.set_query(None);
    folder.set_fragment(None);
    if let Some(at) = folder.path().find(".well-known/") {
        let before = folder.path()[..at].to_owned();
        folder.set_path(&before);
    } else if !folder.path().ends_with('/') {
        let with_slash = format!("{}/", folder.path());
        folder.set_path(&with_slash);
    }
    let mut root = folder.clone();
    root.set_path("/");
    let mut places = vec![folder];
    if places[0] != root {
        places.push(root);
    }
    for place in places {
        for list in LISTS {
            let Ok(address) = place.join(list) else { continue };
            // Whatever goes wrong here, the page itself can still have something.
            let Ok(Some((_, bytes))) = get(internet, address.as_str(), LARGEST_LIST).await else { continue };
            // Many websites answer with their own page for everything that isn't there.
            let Ok(list) = serde_json::from_slice::<List>(&bytes) else { continue };
            if list.schema.as_deref().is_some_and(|schema| !schema.starts_with(NEWEST)) {
                return Err(Error::Invalid(
                    "This website lists its skills in a newer format than the hub knows. Please update the hub".into(),
                ));
            }
            return Ok(Some((of_list(internet, &address, list).await, place)));
        }
    }
    Ok(None)
}

async fn of_list(internet: &Internet, address: &Url, list: List) -> Contents {
    let mut whole = Contents::default();
    let more = list.skills.len().saturating_sub(MOST_SKILLS);
    let all = list.skills.into_iter().take(MOST_SKILLS).map(|entry| async move {
        let files = files_of(internet, address, &entry).await;
        (entry.name, files)
    });
    let mut all: Vec<_> = stream::iter(all).buffered(AT_ONCE).collect().await;
    let mut files = Folder::new();
    for (name, found) in &mut all {
        match found {
            // Everything in a folder of its own, because each of them has a `SKILL.md`.
            Ok(found) => {
                files.extend(std::mem::take(found).into_iter().map(|(path, bytes)| (format!("{name}/{path}"), bytes)));
            }
            Err(why) => whole.left_out.push(format!("The skill “{name}”, because {why}")),
        }
    }
    if more > 0 {
        whole.left_out.push(format!("{more} more skills. Paste the link of one of them to see it"));
    }
    match read::files(files) {
        Ok(mut contents) => {
            contents.left_out.append(&mut whole.left_out);
            // They are the website's own words about each skill, and nothing about how to work on it.
            contents.instructions.clear();
            contents
        }
        Err(_) => whole,
    }
}

/// Everything of one skill in the list of a website. The error is the end of a sentence for people.
async fn files_of(internet: &Internet, list: &Url, entry: &Entry) -> Result<Folder, String> {
    let is_name = !entry.name.is_empty() && entry.name.chars().all(|c| c.is_alphanumeric() || matches!(c, '-' | '_'));
    if !is_name {
        return Err("its name isn't allowed".into());
    }
    let one = async |address: &Url| match get(internet, address.as_str(), LARGEST_FILE).await {
        Ok(Some((_, bytes))) => Ok(bytes),
        Ok(None) => Err("it isn't there".to_owned()),
        Err(error) => Err(format!("it can't be downloaded: {error}")),
    };
    let wrong = |_| "its address is wrong".to_owned();
    let Some(address) = &entry.url else {
        let folder = list.join(&format!("{}/", entry.name)).map_err(wrong)?;
        let mut files = BTreeMap::new();
        for path in entry.files.iter().take(MOST_FILES) {
            let address = folder.join(path).map_err(wrong)?;
            if !address.as_str().starts_with(folder.as_str()) {
                return Err("its files are somewhere else".into());
            }
            files.insert(path.trim_start_matches("./").to_owned(), one(&address).await?);
        }
        return Ok(files);
    };
    let bytes = one(&list.join(address).map_err(wrong)?).await?;
    let digest = entry.digest.as_deref().and_then(|digest| digest.strip_prefix("sha256:"));
    let digest = digest.and_then(|digest| HEXLOWER_PERMISSIVE.decode(digest.as_bytes()).ok());
    if digest.is_none_or(|digest| digest != Sha256::digest(&bytes).as_slice()) {
        return Err("it isn't what the website says it is (its checksum is different)".into());
    }
    match entry.kind.as_deref() {
        Some("skill-md") => Ok(Folder::from([(skill::FILE.to_owned(), bytes)])),
        Some("archive") => {
            let archive = Archive::new(bytes).map_err(|_| "its archive has a format that the hub doesn't know")?;
            Ok(unpacked(archive, String::new()).await.map_err(|error| error.to_string())?.0.files)
        }
        _ => Err("it has a kind that the hub doesn't know".into()),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

    use axum::{Router, routing};
    use tokio::net::TcpListener;

    use super::*;

    #[tokio::test]
    async fn a_website_with_a_short_problem_is_asked_again() {
        static ASKED: AtomicUsize = AtomicUsize::new(0);
        let short = async || match ASKED.fetch_add(1, Relaxed) {
            0 => (StatusCode::SERVICE_UNAVAILABLE, "Sorry"),
            _ => (StatusCode::OK, "Be brief."),
        };
        let pages = Router::new()
            .route("/short", routing::get(short))
            .route("/long", routing::get(async || StatusCode::BAD_GATEWAY))
            .route("/odd", routing::get(async || StatusCode::IM_A_TEAPOT));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let at = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, pages).await });
        let internet = Internet::new(false).unwrap();
        let get = async |path: &str| get(&internet, &format!("http://{at}/{path}"), LARGEST_TEXT).await;

        assert_eq!(get("short").await.unwrap().unwrap().1, b"Be brief.");
        let why = get("long").await.unwrap_err().to_string();
        assert_eq!(why, "The website has a problem of its own right now (error 502). Try again in a few minutes");
        assert_eq!(get("odd").await.unwrap_err().to_string(), "The website answered with an error (418)");
        assert!(get("nothing").await.unwrap().is_none());
    }

    #[test]
    fn a_file_can_stand_for_another_one() {
        assert_eq!(stands_for("docs/CLAUDE.md", b"../AGENTS.md").as_deref(), Some("AGENTS.md"));
        assert_eq!(stands_for("CLAUDE.md", b"AGENTS.md").as_deref(), Some("AGENTS.md"));
        for own in ["Be brief.", "@AGENTS.md\n", "@AGENTS.md", "../../secret.md", "Hi"] {
            assert_eq!(stands_for("CLAUDE.md", own.as_bytes()), None, "{own}");
        }
    }
}
