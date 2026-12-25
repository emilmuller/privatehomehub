//! What a browser remembers for one person on one website, so that they stay signed in there.
//!
//! While the browser runs, this is a folder in the form that the browser wants. Afterwards it is one encrypted file, and
//! the folder is gone. Whoever has the key can use the website as that person, so the key belongs in the hub's safe.
//!
//! Where the person has been is not kept.

use std::{
    fs, io,
    io::Write,
    path::{Path, PathBuf},
    time::Duration,
};

use hub_crypto::locker::Locker;
use serde_json::{Value, json};
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::cdp::Connection;

/// Cheap enough to clone.
#[derive(Clone)]
pub struct Profile {
    pub id: Uuid,
    /// Whose website it is, such as `example.com`. The AI uses it nowhere else.
    pub site: String,
    /// Where it is kept while no browser uses it. It need not be there yet.
    pub file: PathBuf,
    pub key: Zeroizing<[u8; 32]>,
}

/// Which browser has made it.
const PROGRAM: &str = "hub-program.txt";
/// Cookies that browsers forget when they end. For many websites, that is what somebody is signed in with.
const COOKIES: &str = "hub-cookies.json";

/// Parts of names of what is not kept: what the browser can load again, where somebody has been, and what only counts
/// while it runs.
const LEFT_OUT: &[&str] = &[
    "cache",
    "history",
    "favicons",
    "top sites",
    "shortcuts",
    "visited links",
    "network action predictor",
    "singleton",
    "sessions",
    "devtoolsactiveport",
    "lockfile",
    "crashpad",
    "safe browsing",
    "segmentation",
    "optguide",
    "optimization",
    "annotated_page",
    "download",
    "blob_storage",
    "component",
    "dictionaries",
];

const FOLDER: &str = "kept-";

/// Where the folder of a profile is while it is used.
pub fn folder(all: &Path, id: Uuid) -> PathBuf {
    all.join(format!("{FOLDER}{}", id.simple()))
}

pub fn is_folder(name: &str) -> bool {
    name.starts_with(FOLDER)
}

fn is_left_out(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    // Not the sign-ins that are bound to this computer, which Chrome calls sessions too.
    LEFT_OUT.iter().any(|part| name.contains(part)) && !name.contains("bound")
}

/// Makes the folder ready for a browser, and says which one has used it before.
pub fn open(profile: &Profile, folder: &Path) -> io::Result<Option<PathBuf>> {
    // One that is still there is from a hub that stopped at a bad moment, and newer than the file.
    if !folder.exists() {
        match fs::read(&profile.file) {
            Ok(sealed) => {
                let opened = Locker::new(&profile.key).open(profile.id.as_bytes(), &sealed);
                let opened = Zeroizing::new(opened.map_err(io::Error::other)?);
                make_private(folder)?;
                let done = tar::Archive::new(opened.as_slice()).unpack(folder);
                if done.is_err() {
                    let _ = fs::remove_dir_all(folder);
                }
                done?;
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => make_private(folder)?,
            Err(error) => return Err(error),
        }
    }
    for lock in ["SingletonLock", "SingletonSocket", "SingletonCookie", "lockfile"] {
        let _ = fs::remove_file(folder.join(lock));
    }
    Ok(fs::read_to_string(folder.join(PROGRAM)).ok().map(PathBuf::from))
}

/// Turns the folder into the encrypted file again.
pub fn close(profile: &Profile, folder: &Path) -> io::Result<()> {
    patiently(|| seal(profile, folder))?;
    patiently(|| match fs::remove_dir_all(folder) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    })
}

/// On Windows, the helpers of a browser hold on to its files for a moment longer than the browser itself.
fn patiently(mut work: impl FnMut() -> io::Result<()>) -> io::Result<()> {
    for pause in [100, 400, 1500] {
        if work().is_ok() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(pause));
    }
    work()
}

fn seal(profile: &Profile, folder: &Path) -> io::Result<()> {
    let mut all = tar::Builder::new(Vec::new());
    all.follow_symlinks(false);
    add(&mut all, folder, Path::new(""))?;
    let all = Zeroizing::new(all.into_inner()?);
    let sealed = Locker::new(&profile.key).seal(profile.id.as_bytes(), &all);
    let place = profile.file.parent().ok_or_else(|| io::Error::other("the file is in no folder"))?;
    make_private(place)?;
    let mut new = tempfile::NamedTempFile::new_in(place)?;
    new.write_all(&sealed)?;
    new.as_file().sync_all()?;
    new.persist(&profile.file)?;
    Ok(())
}

fn add(all: &mut tar::Builder<Vec<u8>>, folder: &Path, inside: &Path) -> io::Result<()> {
    for entry in fs::read_dir(folder.join(inside))? {
        let entry = entry?;
        let name = entry.file_name();
        if is_left_out(&name.to_string_lossy()) {
            continue;
        }
        let path = inside.join(&name);
        let kind = entry.file_type()?;
        if kind.is_dir() {
            add(all, folder, &path)?;
        } else if kind.is_file() {
            all.append_path_with_name(entry.path(), &path)?;
        }
    }
    Ok(())
}

fn make_private(folder: &Path) -> io::Result<()> {
    fs::create_dir_all(folder)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(folder, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

pub async fn note_program(folder: &Path, program: &Path) {
    let _ = tokio::fs::write(folder.join(PROGRAM), program.to_string_lossy().as_bytes()).await;
}

pub async fn note_cookies(connection: &Connection, folder: &Path) {
    let Ok(mut all) = connection.call(None, "Storage.getCookies", json!({})).await else { return };
    let Value::Array(mut cookies) = all["cookies"].take() else { return };
    cookies.retain(|cookie| cookie["session"] == true);
    let _ = tokio::fs::write(folder.join(COOKIES), Value::Array(cookies).to_string()).await;
}

pub async fn bring_cookies(connection: &Connection, folder: &Path) {
    let Ok(text) = tokio::fs::read(folder.join(COOKIES)).await else { return };
    let Ok(cookies) = serde_json::from_slice::<Vec<Value>>(&text) else { return };
    // One by one, because the browser takes all or none.
    for cookie in cookies.iter().filter_map(as_new) {
        if let Err(error) = connection.call(None, "Storage.setCookies", json!({ "cookies": [cookie] })).await {
            tracing::debug!("A cookie could not be put back: {error}");
        }
    }
}

/// What the browser says about a cookie, in the form in which it takes a new one.
fn as_new(cookie: &Value) -> Option<Value> {
    let domain = cookie["domain"].as_str()?;
    let path = cookie["path"].as_str().unwrap_or("/");
    let scheme = if cookie["secure"] == true { "https" } else { "http" };
    let mut new = json!({ "url": format!("{scheme}://{}{path}", domain.trim_start_matches('.')), "path": path });
    // One that is only for a single host has no domain. Said with it, it would be for all hosts below as well.
    if domain.starts_with('.') {
        new["domain"] = domain.into();
    }
    for name in
        ["name", "value", "secure", "httpOnly", "sameSite", "priority", "sourceScheme", "sourcePort", "partitionKey"]
    {
        if let Some(value) = cookie.get(name) {
            new[name] = value.clone();
        }
    }
    Some(new)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_is_encrypted_and_comes_back() {
        let place = tempfile::tempdir().unwrap();
        let profile = Profile {
            id: Uuid::now_v7(),
            site: "example.com".into(),
            file: place.path().join("kept/one"),
            key: Zeroizing::new([7; 32]),
        };
        let folder = folder(place.path(), profile.id);
        assert_eq!(open(&profile, &folder).unwrap(), None);
        fs::create_dir_all(folder.join("Default/Network")).unwrap();
        for (name, text) in [
            ("Default/Network/Cookies", "signed in"),
            ("Default/History", "everywhere"),
            ("Default/Device Bound Sessions", "bound"),
            ("SingletonLock", "x"),
            (PROGRAM, "/usr/bin/chrome"),
        ] {
            fs::write(folder.join(name), text).unwrap();
        }
        close(&profile, &folder).unwrap();
        assert!(!folder.exists());
        let sealed = fs::read(&profile.file).unwrap();
        assert!(!String::from_utf8_lossy(&sealed).contains("signed in"));

        assert_eq!(open(&profile, &folder).unwrap(), Some("/usr/bin/chrome".into()));
        assert_eq!(fs::read_to_string(folder.join("Default/Network/Cookies")).unwrap(), "signed in");
        assert!(folder.join("Default/Device Bound Sessions").exists() && !folder.join("Default/History").exists());
        fs::remove_dir_all(&folder).unwrap();
        // It is of no use to another profile, and nothing half opened stays behind.
        assert!(open(&Profile { id: Uuid::now_v7(), ..profile.clone() }, &folder).is_err() && !folder.exists());
    }

    #[test]
    fn cookies_of_one_host_stay_with_it() {
        let cookie = |domain: &str| {
            as_new(&json!({ "name": "a", "value": "b", "domain": domain, "path": "/x", "secure": true }))
        };
        let one = cookie("shop.example.com").unwrap();
        assert_eq!((one["url"].as_str(), one.get("domain")), (Some("https://shop.example.com/x"), None));
        assert_eq!(cookie(".example.com").unwrap()["domain"], ".example.com");
    }
}
