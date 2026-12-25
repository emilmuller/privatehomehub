//! Where the hub keeps the keys and passwords that people gave it for other services, such as the one of an AI.
//!
//! Each secret is sealed with the key of the safe and bound to its name. The key itself is protected by the system,
//! see [`protection`]. So a copy of the disk or of the hub's folder opens nothing, and neither can other users of the
//! computer. A program that runs as the same user as the hub can open the safe, as the hub does.
//!
//! What the system protects opens only on this computer. A snapshot of the hub therefore gets the key once more, sealed
//! with the recovery key ([`key_for_snapshot`]). A hub that is brought back finds it and protects it again.
//!
//! If the key does not open, for example because an administrator has reset the password of Windows, nothing is thrown
//! away: the next start may work again. Only when somebody puts in a new secret, a new safe is begun, and the old one is
//! set aside next to it.

mod protection;

use std::{
    collections::BTreeMap,
    fs, io,
    io::Write,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use data_encoding::BASE64;
use hub_blobs::Key;
use hub_crypto::locker::Locker;
use zeroize::Zeroizing;

/// The key as the system protects it.
const KEY: &str = "key";
/// The key as it is, readable only for the hub's user. For systems that offer nothing better.
const BARE_KEY: &str = "key.bare";
/// The key sealed with the recovery key. Only in snapshots, and in a hub that was just brought back.
const SEALED_KEY: &str = "key.sealed";
const CONTENT: &str = "content.json";

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("the safe of the hub does not open: {0}")]
    Locked(String),
    #[error("the safe of the hub cannot be used: {0}")]
    Io(#[from] io::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

/// Cheap to clone.
#[derive(Clone)]
pub struct Safe(Arc<Mutex<Inner>>);

struct Inner {
    folder: PathBuf,
    /// Or why it does not open.
    key: std::result::Result<Key, String>,
    /// Sealed, by name.
    content: BTreeMap<String, String>,
}

impl Safe {
    /// Opens the safe in this folder or makes a new one. One that does not open is reported in the log and by
    /// [`Self::get`], because the hub can do most things without it.
    pub fn open(folder: PathBuf, recovery: &Key) -> Result<Self> {
        make_folder(&folder)?;
        let content = read_if_there(&folder.join(CONTENT))?;
        let is_new = content.is_none() && [KEY, BARE_KEY, SEALED_KEY].iter().all(|name| !folder.join(name).exists());
        let (key, content) = if is_new {
            (Ok(new_key(&folder)?), BTreeMap::new())
        } else {
            let content = serde_json::from_slice(&content.unwrap_or_else(|| b"{}".to_vec()));
            match content {
                Ok(content) => (find_key(&folder, recovery), content),
                Err(error) => (Err(format!("{CONTENT} is damaged: {error}")), BTreeMap::new()),
            }
        };
        if let Err(why) = &key {
            tracing::error!(
                "The safe with the keys of other services does not open: {why}. It stays as it is, in case it opens at \
                 the next start. Entering a key again begins a new one."
            );
        }
        Ok(Self(Arc::new(Mutex::new(Inner { folder, key, content }))))
    }

    /// `None` if there is no such secret.
    pub fn get(&self, name: &str) -> Result<Option<Zeroizing<String>>> {
        self.lock().get(name)
    }

    /// Keeps a secret. It is written down safely when this returns.
    pub fn put(&self, name: &str, secret: &str) -> Result<()> {
        let mut inner = self.lock();
        if inner.key.is_err() {
            inner.begin_again()?;
        }
        let sealed = BASE64.encode(&inner.locker()?.seal(name.as_bytes(), secret.as_bytes()));
        let before = inner.content.insert(name.to_owned(), sealed);
        if let Err(error) = inner.write() {
            match before {
                Some(before) => inner.content.insert(name.to_owned(), before),
                None => inner.content.remove(name),
            };
            return Err(error);
        }
        Ok(())
    }

    /// All names that begin like this.
    pub fn names(&self, beginning: &str) -> Vec<String> {
        self.lock().content.keys().filter(|name| name.starts_with(beginning)).cloned().collect()
    }

    pub fn remove(&self, name: &str) -> Result<()> {
        let mut inner = self.lock();
        inner.locker()?;
        let Some(sealed) = inner.content.remove(name) else { return Ok(()) };
        inner.write().inspect_err(|_| {
            // It is still on the disk, so it is still there.
            inner.content.insert(name.to_owned(), sealed);
        })
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Inner {
    fn locker(&self) -> Result<Locker> {
        self.key.as_ref().map(|key| Locker::new(key.as_bytes())).map_err(|why| Error::Locked(why.clone()))
    }

    fn get(&self, name: &str) -> Result<Option<Zeroizing<String>>> {
        let locker = self.locker()?;
        let Some(sealed) = self.content.get(name) else { return Ok(None) };
        let damaged = || Error::Locked(format!("“{name}” is damaged"));
        let sealed = BASE64.decode(sealed.as_bytes()).map_err(|_| damaged())?;
        let secret = locker.open(name.as_bytes(), &sealed).map_err(|_| damaged())?;
        Ok(Some(Zeroizing::new(String::from_utf8(secret).map_err(|_| damaged())?)))
    }

    /// Writes the content and makes sure that it arrived.
    fn write(&self) -> Result<()> {
        let json = serde_json::to_vec_pretty(&self.content).map_err(io::Error::from)?;
        let file = self.folder.join(CONTENT);
        write_file(&file, &json)?;
        if fs::read(&file)? != json {
            return Err(io::Error::other("what was written is not what is there now").into());
        }
        Ok(())
    }

    /// Sets a safe that does not open aside and begins a new one.
    fn begin_again(&mut self) -> Result<()> {
        let aside = self.folder.join(format!("does-not-open-{}", jiff::Timestamp::now().as_millisecond()));
        make_folder(&aside)?;
        // The content goes last: a key without content is a safe that opens, content without a key is one that does not.
        for name in [CONTENT, SEALED_KEY, KEY, BARE_KEY] {
            match fs::rename(self.folder.join(name), aside.join(name)) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error.into()),
                _ => {}
            }
        }
        self.content.clear();
        self.key = Ok(new_key(&self.folder)?);
        tracing::warn!("The hub has a new safe now. The old one is in {}", aside.display());
        Ok(())
    }
}

/// The key of the safe in this folder for a snapshot, with the name of its file. It is sealed with the recovery key.
/// `None` if there is no safe.
pub fn key_for_snapshot(folder: &Path, recovery: &Key) -> Result<Option<(&'static str, Vec<u8>)>> {
    if [KEY, BARE_KEY, SEALED_KEY].iter().all(|name| !folder.join(name).exists()) {
        return Ok(None);
    }
    let key = find_key(folder, recovery).map_err(Error::Locked)?;
    Ok(Some((SEALED_KEY, recovery.wrap(&key).map_err(io::Error::other)?)))
}

fn find_key(folder: &Path, recovery: &Key) -> std::result::Result<Key, String> {
    let read = |name: &str| read_if_there(&folder.join(name)).map_err(|error| error.to_string());
    if let Some(sealed) = read(SEALED_KEY)? {
        // This hub was brought back from a snapshot, perhaps on another computer.
        let key = recovery.unwrap(&sealed).map_err(|_| "it belongs to another recovery key".to_owned())?;
        keep_key(folder, &key).map_err(|error| error.to_string())?;
        return Ok(key);
    }
    let bytes = match (read(KEY)?, read(BARE_KEY)?) {
        (Some(protected), _) => {
            protection::open(&protected).map_err(|error| format!("the system does not give out its key: {error}"))?
        }
        (None, Some(bare)) => Zeroizing::new(bare),
        (None, None) => return Err("its key is missing".into()),
    };
    Ok(Key::from_bytes(bytes.as_slice().try_into().map_err(|_| "its key is damaged".to_owned())?))
}

fn new_key(folder: &Path) -> Result<Key> {
    let key = Key::generate().map_err(io::Error::other)?;
    keep_key(folder, &key)?;
    Ok(key)
}

/// Writes the key down as well protected as the system can, and removes every other form of it.
fn keep_key(folder: &Path, key: &Key) -> Result<()> {
    let (name, other) = match protection::protect(key.as_bytes()) {
        Ok(protected) => {
            write_file(&folder.join(KEY), &protected)?;
            (KEY, BARE_KEY)
        }
        Err(error) => {
            tracing::warn!(
                "The key of the safe is in a file that only the user of the hub can read, because {error}. Whoever \
                 copies the hub's folder can open it."
            );
            write_file(&folder.join(BARE_KEY), key.as_bytes())?;
            (BARE_KEY, KEY)
        }
    };
    let kept = Zeroizing::new(fs::read(folder.join(name))?);
    let opens = if name == KEY { protection::open(&kept)? } else { kept };
    if opens.as_slice() != key.as_bytes() {
        return Err(io::Error::other("its key could not be written down").into());
    }
    for name in [other, SEALED_KEY] {
        match fs::remove_file(folder.join(name)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error.into()),
            _ => {}
        }
    }
    Ok(())
}

fn read_if_there(file: &Path) -> io::Result<Option<Vec<u8>>> {
    match fs::read(file) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn make_folder(folder: &Path) -> io::Result<()> {
    fs::create_dir_all(folder)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(folder, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// Appears complete or not at all, and only for the hub's own user.
/// Replaces a file that only the hub may read. A power cut leaves the one from before or the new one, and never half of it.
pub fn write_file(file: &Path, content: &[u8]) -> io::Result<()> {
    let folder = file.parent().ok_or_else(|| io::Error::other("the file is in no folder"))?;
    let mut new = tempfile::NamedTempFile::new_in(folder)?;
    new.write_all(content)?;
    new.as_file().sync_all()?;
    // On Windows, a virus scanner that looks at the last version keeps it from being replaced for a moment.
    for pause in [10, 40, 160] {
        match new.persist(file) {
            Err(error) if error.error.kind() == io::ErrorKind::PermissionDenied => {
                std::thread::sleep(Duration::from_millis(pause));
                new = error.file;
            }
            other => return other.map(drop).map_err(|error| error.error),
        }
    }
    new.persist(file)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: &str = "sk-very-secret";

    /// What lies on the disk, as text.
    fn everything(folder: &Path) -> String {
        let files = fs::read_dir(folder).unwrap().map(|file| file.unwrap().path()).filter(|path| path.is_file());
        files.map(|file| String::from_utf8_lossy(&fs::read(file).unwrap()).into_owned()).collect()
    }

    fn secret(safe: &Safe, name: &str) -> Option<String> {
        safe.get(name).unwrap().map(|secret| secret.to_string())
    }

    #[test]
    fn keeps_secrets_sealed() {
        let place = tempfile::tempdir().unwrap();
        let folder = place.path().join("safe");
        let recovery = Key::generate().unwrap();
        let safe = Safe::open(folder.clone(), &recovery).unwrap();
        safe.put("ai/Claude", SECRET).unwrap();
        safe.put("email/Anna", "other").unwrap();
        assert!(!everything(&folder).contains(SECRET));
        assert_eq!(folder.join(KEY).exists(), cfg!(windows), "Windows protects the key");
        assert_eq!(folder.join(BARE_KEY).exists(), !cfg!(windows));

        let safe = Safe::open(folder.clone(), &recovery).unwrap();
        assert_eq!(secret(&safe, "ai/Claude").as_deref(), Some(SECRET));
        assert_eq!(safe.names("ai/"), ["ai/Claude"]);
        safe.remove("ai/Claude").unwrap();
        assert_eq!(secret(&safe, "ai/Claude"), None);

        // Nobody can pass one secret off as another.
        let file = folder.join(CONTENT);
        let swapped = fs::read_to_string(&file).unwrap().replace("email/Anna", "email/Emil");
        fs::write(&file, swapped).unwrap();
        assert!(Safe::open(folder, &recovery).unwrap().get("email/Emil").is_err());
    }

    #[test]
    fn a_snapshot_opens_on_another_computer() {
        let place = tempfile::tempdir().unwrap();
        let (here, there) = (place.path().join("here"), place.path().join("there"));
        let recovery = Key::generate().unwrap();
        assert!(key_for_snapshot(&here, &recovery).unwrap().is_none());
        Safe::open(here.clone(), &recovery).unwrap().put("ai/Claude", SECRET).unwrap();

        let (name, sealed) = key_for_snapshot(&here, &recovery).unwrap().unwrap();
        fs::create_dir(&there).unwrap();
        fs::copy(here.join(CONTENT), there.join(CONTENT)).unwrap();
        fs::write(there.join(name), sealed).unwrap();
        // What the other system protected means nothing here.
        fs::write(there.join(KEY), "protected elsewhere").unwrap();
        let safe = Safe::open(there.clone(), &recovery).unwrap();
        assert_eq!(secret(&safe, "ai/Claude").as_deref(), Some(SECRET));
        assert!(!there.join(SEALED_KEY).exists());
        assert_eq!(secret(&Safe::open(there, &recovery).unwrap(), "ai/Claude").as_deref(), Some(SECRET));
    }

    #[test]
    fn never_throws_away_what_does_not_open() {
        let place = tempfile::tempdir().unwrap();
        let folder = place.path().join("safe");
        let recovery = Key::generate().unwrap();
        Safe::open(folder.clone(), &recovery).unwrap().put("ai/Claude", SECRET).unwrap();
        let name = if cfg!(windows) { KEY } else { BARE_KEY };
        let key = fs::read(folder.join(name)).unwrap();
        fs::write(folder.join(name), "broken").unwrap();

        let safe = Safe::open(folder.clone(), &recovery).unwrap();
        assert!(matches!(safe.get("ai/Claude"), Err(Error::Locked(_))));
        assert!(safe.remove("ai/Claude").is_err());
        assert!(key_for_snapshot(&folder, &recovery).is_err());
        // It opens again once the system gives out the key.
        fs::write(folder.join(name), &key).unwrap();
        let again = Safe::open(folder.clone(), &recovery).unwrap();
        assert_eq!(secret(&again, "ai/Claude").as_deref(), Some(SECRET));

        fs::write(folder.join(name), "broken").unwrap();
        let safe = Safe::open(folder.clone(), &recovery).unwrap();
        safe.put("ai/Other", "new").unwrap();
        assert_eq!(secret(&Safe::open(folder.clone(), &recovery).unwrap(), "ai/Other").as_deref(), Some("new"));
        let aside = fs::read_dir(&folder).unwrap().map(|entry| entry.unwrap().path()).find(|path| path.is_dir());
        assert!(aside.unwrap().join(CONTENT).exists());
    }
}
