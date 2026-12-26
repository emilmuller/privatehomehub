//! The files somebody chose, whether they lie in folders or in zip files.
//!
//! Large exports come as several zip files, and what belongs together can be in different ones. So all of them are
//! opened at once and look like one tree. Nothing is unpacked before it is needed.

use std::{
    collections::BTreeSet,
    fs::File,
    io::{self, BufReader, Read, Write},
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
};

use jiff::{Timestamp, civil::DateTime, tz::TimeZone};
use regex::Regex;
use zip::ZipArchive;

/// More than any text in an export needs. A chat of 40,000 messages has a few megabytes.
pub const LARGEST_TEXT: u64 = 64 << 20;

/// Folders in folders, before it looks like a circle.
const DEEPEST: usize = 24;

/// One file. Its number stays the same for as long as the bundle is open.
pub type Id = usize;

#[derive(Debug, Clone)]
pub struct Entry {
    /// The zip file or the folder that somebody chose.
    pub container: String,
    /// Where it is in there, with `/` between folders.
    pub path: String,
    pub size: u64,
    /// Tells it apart from every other file, without reading it.
    pub key: String,
    /// What zip files know about the content without unpacking it.
    pub checksum: Option<u32>,
    /// When it was last changed, which is all that some photos know about their date.
    pub changed_at: Option<Timestamp>,
    place: Place,
}

#[derive(Debug, Clone)]
enum Place {
    Disk(PathBuf),
    Zip { archive: usize, index: usize },
}

impl Entry {
    pub fn name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or_default()
    }

    pub fn folder(&self) -> &str {
        self.path.rsplit_once('/').map_or("", |(folder, _)| folder)
    }

    /// The end of its name in small letters, without the dot.
    pub fn ending(&self) -> String {
        self.name().rsplit_once('.').map(|(_, ending)| ending.to_lowercase()).unwrap_or_default()
    }

    /// Set if it is not in a zip file.
    pub fn on_disk(&self) -> Option<&Path> {
        match &self.place {
            Place::Disk(path) => Some(path),
            Place::Zip { .. } => None,
        }
    }
}

/// Something that could not be opened at all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unreadable {
    pub name: String,
    pub why: String,
}

#[derive(Default)]
pub struct Bundle {
    pub entries: Vec<Entry>,
    archives: Vec<Mutex<ZipArchive<BufReader<File>>>>,
    pub unreadable: Vec<Unreadable>,
    names: BTreeSet<String>,
}

fn hidden(name: &str) -> bool {
    name.starts_with('.')
        || name == "__MACOSX"
        || name.eq_ignore_ascii_case("thumbs.db")
        || name.eq_ignore_ascii_case("desktop.ini")
}

fn lossy(name: Option<&std::ffi::OsStr>) -> String {
    name.unwrap_or_default().to_string_lossy().into_owned()
}

/// Zip files write down what the clock showed.
fn clock(time: zip::DateTime) -> Option<Timestamp> {
    let part = |number: u8| i8::try_from(number).ok();
    let at = DateTime::new(
        i16::try_from(time.year()).ok()?,
        part(time.month())?,
        part(time.day())?,
        part(time.hour())?,
        part(time.minute())?,
        part(time.second())?.min(59),
        0,
    );
    // Without a clock, programs write the first day there is.
    TimeZone::system().to_timestamp(at.ok().filter(|at| at.year() > 1980)?).ok()
}

impl Bundle {
    /// Looks at everything there is, without reading it. Takes a while for a large folder.
    pub fn open(paths: &[PathBuf]) -> Self {
        let mut bundle = Self::default();
        for path in paths {
            let container = lossy(path.file_name());
            bundle.add(path, &container, String::new(), 0);
        }
        bundle
    }

    fn add(&mut self, path: &Path, container: &str, inside: String, depth: usize) {
        let name = lossy(path.file_name());
        let failed = |error: io::Error| Unreadable { name: name.clone(), why: error.to_string() };
        // A link could lead in circles. The ones somebody chose themselves are fine.
        let meta = if depth == 0 { std::fs::metadata(path) } else { std::fs::symlink_metadata(path) };
        let meta = match meta {
            Ok(meta) => meta,
            Err(error) => return self.unreadable.push(failed(error)),
        };
        if meta.is_dir() {
            if depth > DEEPEST {
                return;
            }
            let entries = std::fs::read_dir(path).and_then(|entries| entries.collect::<io::Result<Vec<_>>>());
            let mut entries = match entries {
                Ok(entries) => entries,
                Err(error) => return self.unreadable.push(failed(error)),
            };
            entries.sort_by_key(|entry| entry.file_name());
            for entry in entries {
                let name = lossy(Some(&entry.file_name()));
                if !hidden(&name) {
                    let inside = if inside.is_empty() { name } else { format!("{inside}/{name}") };
                    self.add(&entry.path(), container, inside, depth + 1);
                }
            }
        } else if meta.is_file() {
            if path.extension().is_some_and(|ending| ending.eq_ignore_ascii_case("zip")) {
                if let Err(why) = self.add_zip(path, &name) {
                    self.unreadable.push(Unreadable { name, why });
                }
                return;
            }
            let changed_at = meta.modified().ok().and_then(|time| Timestamp::try_from(time).ok());
            self.entries.push(Entry {
                container: container.into(),
                key: format!("{} {} {changed_at:?}", path.display(), meta.len()),
                checksum: None,
                changed_at,
                path: if inside.is_empty() { name } else { inside },
                size: meta.len(),
                place: Place::Disk(path.into()),
            });
        }
    }

    fn add_zip(&mut self, path: &Path, name: &str) -> Result<(), String> {
        let file = File::open(path).map_err(|error| error.to_string())?;
        // The usual reason is a download that stopped halfway.
        let mut zip = ZipArchive::new(BufReader::new(file)).map_err(|error| {
            tracing::warn!("{name} does not open: {error}");
            "It is incomplete. Download it again".to_owned()
        })?;
        // The same download twice, such as `takeout-001 (1).zip`, has the same content and is harmless.
        let archive = self.archives.len();
        let mut found = Vec::new();
        for index in 0..zip.len() {
            let Ok(entry) = zip.by_index_raw(index) else { continue };
            let Ok(path) = entry.name() else { continue };
            let path = path.replace('\\', "/");
            let path = path.trim_start_matches('/');
            if entry.is_dir() || path.split('/').any(|part| hidden(part) || part == "..") {
                continue;
            }
            found.push(Entry {
                container: name.into(),
                key: format!("{path} {} {:08x}", entry.size(), entry.crc32()),
                checksum: Some(entry.crc32()),
                changed_at: entry.last_modified().and_then(clock),
                path: path.into(),
                size: entry.size(),
                place: Place::Zip { archive, index },
            });
        }
        self.archives.push(Mutex::new(zip));
        self.entries.extend(found);
        self.names.insert(name.into());
        Ok(())
    }

    /// Numbers of zip files that seem to be missing. Google calls them `takeout-20261201T101500Z-1-003.zip`.
    pub fn missing_parts(&self) -> Vec<u32> {
        let pattern =
            Regex::new(r"^(takeout-\d{8}T\d{6}Z(?:-\d+)?)-(\d{3})(?: ?\(\d+\))?\.zip$").expect("it is tested");
        let mut exports: std::collections::BTreeMap<String, BTreeSet<u32>> = Default::default();
        for name in &self.names {
            if let Some(found) = pattern.captures(name)
                && let Ok(number) = found[2].parse()
            {
                exports.entry(found[1].to_owned()).or_default().insert(number);
            }
        }
        // Nobody knows how many there should be, only that the ones before the last are not there.
        let missing = exports.values().flat_map(|there| {
            let last = there.last().copied().unwrap_or(0);
            (1..last).filter(|number| !there.contains(number))
        });
        missing.collect()
    }

    fn with<T>(&self, id: Id, use_it: impl FnOnce(&mut dyn Read) -> io::Result<T>) -> io::Result<T> {
        let entry = &self.entries[id];
        match &entry.place {
            Place::Disk(path) => use_it(&mut File::open(path)?),
            Place::Zip { archive, index } => {
                let mut archive = self.archives[*archive].lock().unwrap_or_else(PoisonError::into_inner);
                let mut file = archive.by_index(*index).map_err(io::Error::other)?;
                // Hardly more than it says, whatever is packed in there. Reading to the end checks that it is intact.
                use_it(&mut (&mut file).take(entry.size + 1))
            }
        }
    }

    /// A small file in memory.
    pub fn read(&self, id: Id, largest: u64) -> io::Result<Vec<u8>> {
        if self.entries[id].size > largest {
            return Err(io::Error::other("it is too large"));
        }
        self.with(id, |file| {
            let mut content = Vec::new();
            file.take(largest + 1).read_to_end(&mut content)?;
            Ok(content)
        })
    }

    /// A text that a hub wrote. All that a home has in its tables is in one.
    pub fn whole_text(&self, id: Id) -> io::Result<String> {
        const LARGEST: u64 = 1 << 30;
        String::from_utf8(self.read(id, LARGEST)?).map_err(io::Error::other)
    }

    /// Text, also if Windows wrote it as UTF-16.
    pub fn text(&self, id: Id) -> io::Result<String> {
        let bytes = self.read(id, LARGEST_TEXT)?;
        let wide = |of: fn([u8; 2]) -> u16| {
            let units: Vec<u16> = bytes[2..].as_chunks().0.iter().map(|pair| of(*pair)).collect();
            String::from_utf16_lossy(&units)
        };
        Ok(match bytes.get(..2) {
            Some([0xff, 0xfe]) => wide(u16::from_le_bytes),
            Some([0xfe, 0xff]) => wide(u16::from_be_bytes),
            _ => String::from_utf8_lossy(&bytes).trim_start_matches('\u{feff}').to_owned(),
        })
    }

    /// Copies a file and returns the fingerprint of its content.
    pub fn copy(&self, id: Id, to: &mut dyn Write) -> io::Result<[u8; 32]> {
        self.with(id, |file| {
            let mut hasher = blake3::Hasher::new();
            let mut buffer = vec![0; 1 << 18];
            loop {
                let count = file.read(&mut buffer)?;
                if count == 0 {
                    return Ok(*hasher.finalize().as_bytes());
                }
                hasher.update(&buffer[..count]);
                to.write_all(&buffer[..count])?;
            }
        })
    }
}
