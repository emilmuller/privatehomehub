//! What an import remembers on this device, so that it can go on after the app was closed.
//!
//! The hub is what makes doing things twice harmless. This only makes it quick: fingerprints of files that were read
//! already, and what has arrived.

use std::{
    collections::HashMap,
    fs::{File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::Choices;

const PLAN: &str = "import.json";
const NOTES: &str = "import.log";
const TEMPORARY: &str = "unpacked";

/// An import that was interrupted. [`look`](crate::look) at the same files again and start it with the same choices.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Unfinished {
    pub paths: Vec<PathBuf>,
    pub choices: Choices,
}

/// The import that was going on in this folder when the app was closed.
pub fn unfinished(folder: &Path) -> Option<Unfinished> {
    serde_json::from_slice(&std::fs::read(folder.join(PLAN)).ok()?).ok()
}

/// Does not go on with it. What has arrived stays, and doing it again later is as quick as going on.
pub fn give_up(folder: &Path) -> io::Result<()> {
    match std::fs::remove_file(folder.join(PLAN)) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Note {
    /// The fingerprint of a file.
    Read(String, [u8; 32]),
    /// The hub has the beginning of a file.
    Sending(String, Uuid),
    /// All of a photo is there, as this file. Without one, somebody has deleted it on the hub.
    Came(String, Option<Uuid>),
}

#[derive(Default)]
struct Notes {
    read: HashMap<String, [u8; 32]>,
    sending: HashMap<String, Uuid>,
    came: HashMap<String, Option<Uuid>>,
}

impl Notes {
    fn take(&mut self, note: Note) {
        match note {
            Note::Read(key, content) => _ = self.read.insert(key, content),
            Note::Sending(key, upload) => _ = self.sending.insert(key, upload),
            Note::Came(key, file) => _ = self.came.insert(key, file),
        }
    }
}

pub(crate) struct Journal {
    folder: PathBuf,
    notes: Mutex<(Notes, File)>,
}

/// Names of files are private, so only fingerprints of them are written down.
pub(crate) fn short(parts: &[&str]) -> String {
    blake3::hash(parts.join("\0").as_bytes()).to_hex()[..32].to_owned()
}

impl Journal {
    pub fn open(folder: &Path, plan: &Unfinished) -> io::Result<Self> {
        std::fs::create_dir_all(folder)?;
        // Left behind when the app was closed.
        let temporary = folder.join(TEMPORARY);
        if temporary.exists() {
            std::fs::remove_dir_all(&temporary)?;
        }
        std::fs::create_dir_all(&temporary)?;
        std::fs::write(folder.join(PLAN), serde_json::to_vec(plan)?)?;
        let path = folder.join(NOTES);
        let mut notes = Notes::default();
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        // The last line may only be there in part.
        text.lines().filter_map(|line| serde_json::from_str(line).ok()).for_each(|note| notes.take(note));
        let mut file = OpenOptions::new().create(true).append(true).open(path)?;
        if !text.is_empty() && !text.ends_with('\n') {
            writeln!(file)?;
        }
        Ok(Self { folder: folder.into(), notes: Mutex::new((notes, file)) })
    }

    /// Where files are unpacked while they are on their way.
    pub fn temporary(&self) -> PathBuf {
        self.folder.join(TEMPORARY)
    }

    fn with<T>(&self, look: impl FnOnce(&Notes) -> T) -> T {
        look(&self.notes.lock().unwrap_or_else(PoisonError::into_inner).0)
    }

    fn write(&self, note: Note) {
        let (notes, file) = &mut *self.notes.lock().unwrap_or_else(PoisonError::into_inner);
        let mut line = serde_json::to_vec(&note).expect("plain data");
        line.push(b'\n');
        if let Err(error) = file.write_all(&line) {
            // It would only take longer the next time.
            tracing::debug!("The import cannot take notes: {error}");
        }
        notes.take(note);
    }

    pub fn fingerprint(&self, key: &str) -> Option<[u8; 32]> {
        self.with(|notes| notes.read.get(key).copied())
    }

    pub fn set_fingerprint(&self, key: &str, content: [u8; 32]) {
        self.write(Note::Read(key.into(), content));
    }

    pub fn sending(&self, key: &str) -> Option<Uuid> {
        self.with(|notes| notes.sending.get(key).copied())
    }

    pub fn set_sending(&self, key: &str, upload: Uuid) {
        self.write(Note::Sending(key.into(), upload));
    }

    pub fn came(&self, key: &str) -> Option<Option<Uuid>> {
        self.with(|notes| notes.came.get(key).copied())
    }

    pub fn set_came(&self, key: &str, file: Option<Uuid>) {
        self.write(Note::Came(key.into(), file));
    }

    /// Nothing is left to go on with.
    pub fn finish(&self) -> io::Result<()> {
        std::fs::remove_dir_all(self.temporary())?;
        std::fs::remove_file(self.folder.join(PLAN))
    }
}
