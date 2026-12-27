//! What an app needs only now and then, such as the pictures of a background or the model that takes noise out of a
//! call. Everybody would have to download and keep it with the app, and most people never use most of it.
//!
//! - Every folder in `files` is an [`Extra`], and so is the program that draws diagrams.
//! - An app that somebody builds from source has all of it inside.
//! - A release has a package for each, and the app knows only their fingerprints ([`APART`]). So it doesn't matter where
//!   a package comes from, and an extra always fits the app. The app gets one from its hub, or from where the releases
//!   are while it can't reach the hub, and keeps it ([`fetch_with`]).
//! - Whoever needs one asks for it with [`Extra::get`], [`Extra::get_sometime`] or [`Extra::wait`], and does without it
//!   until then. [`coming`] says what is being downloaded, so that people can read it.
//! - A page has no extras.

#[cfg_attr(target_family = "wasm", path = "getting_in_browser.rs")]
mod getting;

use std::{
    borrow::Cow,
    fs, io,
    path::{Path, PathBuf},
    sync::OnceLock,
};

#[cfg(not(target_family = "wasm"))]
use hub_release::Download;

#[cfg(not(target_family = "wasm"))]
pub use getting::{Coming, Error, Heard, Need, Needed, coming, fetch_with, needed, try_again};

include!(concat!(env!("OUT_DIR"), "/list.rs"));

/// Something that the app may have to download first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Extra(&'static str);

#[allow(dead_code, reason = "an app has only one of them")]
enum Place {
    /// Files with their names.
    BuiltIn(&'static [(&'static str, &'static [u8])]),
    Apart {
        file: &'static str,
        size: u64,
        fingerprint: &'static str,
    },
}

/// Where the extras are kept.
static FOLDER: OnceLock<PathBuf> = OnceLock::new();

/// Says where to keep extras, and takes away those that this app doesn't know, because they belong to another version.
pub fn keep_in(folder: PathBuf) {
    if !APART || FOLDER.set(folder).is_err() {
        return;
    }
    std::thread::spawn(|| {
        let known = |name: &std::ffi::OsStr| {
            ALL.iter().any(|(_, place)| matches!(place, Place::Apart { fingerprint, .. } if name == *fingerprint))
        };
        let Some(files) = FOLDER.get().and_then(|folder| fs::read_dir(folder).ok()) else { return };
        for file in files.flatten().filter(|file| !known(&file.file_name())) {
            let path = file.path();
            _ = if path.is_dir() { fs::remove_dir_all(path) } else { fs::remove_file(path) };
        }
    });
}

impl Extra {
    pub const NOISE_CANCELLATION: Self = Self("noise-cancellation");
    pub const BACKGROUND_EFFECTS: Self = Self("background-effects");
    /// The same for computers that aren't as fast.
    pub const SMALL_BACKGROUND_EFFECTS: Self = Self("background-effects-small");
    /// A program, which only exists [`APART`] from the app. Otherwise the app draws diagrams itself.
    pub const DIAGRAMS: Self = Self("diagrams");

    /// The one with this name, such as `moon`.
    pub fn named(name: &str) -> Option<Self> {
        ALL.iter().find(|(known, _)| *known == name).map(|(known, _)| Self(known))
    }

    pub fn name(self) -> &'static str {
        self.0
    }

    fn place(self) -> Option<&'static Place> {
        ALL.iter().find(|(known, _)| *known == self.0).map(|(_, place)| place)
    }

    /// The package, if it isn't in the app.
    #[cfg(not(target_family = "wasm"))]
    pub fn download(self) -> Option<Download> {
        match self.place()? {
            Place::BuiltIn(_) => None,
            Place::Apart { file, size, fingerprint } => {
                Some(Download { file: (*file).into(), size: *size, fingerprint: (*fingerprint).into() })
            }
        }
    }

    /// Its files, if they are on this computer.
    pub fn files(self) -> Option<Files> {
        match self.place()? {
            Place::BuiltIn(files) => Some(Files::BuiltIn(files)),
            Place::Apart { fingerprint, .. } => {
                let folder = FOLDER.get()?.join(fingerprint);
                folder.is_dir().then_some(Files::Kept(folder))
            }
        }
    }

    pub fn is_here(self) -> bool {
        self.files().is_some()
    }
}

/// The files of an [`Extra`].
#[derive(Debug, Clone)]
pub enum Files {
    BuiltIn(&'static [(&'static str, &'static [u8])]),
    Kept(PathBuf),
}

impl Files {
    pub fn read(&self, name: &str) -> io::Result<Cow<'static, [u8]>> {
        match self {
            Self::BuiltIn(files) => {
                let file = files.iter().find(|(known, _)| *known == name);
                file.map(|(_, bytes)| Cow::Borrowed(*bytes)).ok_or_else(|| missing(name))
            }
            Self::Kept(folder) => match fs::read(folder.join(name)) {
                Ok(bytes) => Ok(Cow::Owned(bytes)),
                Err(error) => {
                    // Somebody tidied up. The next one who needs it gets it anew.
                    forget(folder);
                    Err(error)
                }
            },
        }
    }

    /// Whether there is a file with this name. Not every extra of a kind has the same ones.
    pub fn has(&self, name: &str) -> bool {
        match self {
            Self::BuiltIn(files) => files.iter().any(|(known, _)| *known == name),
            Self::Kept(folder) => folder.join(name).exists(),
        }
    }

    /// Where a program is that was downloaded.
    pub fn program(&self, name: &str) -> io::Result<PathBuf> {
        let Self::Kept(folder) = self else { return Err(missing(name)) };
        let program = folder.join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
        if program.exists() {
            return Ok(program);
        }
        forget(folder);
        Err(missing(name))
    }
}

fn missing(name: &str) -> io::Error {
    io::Error::new(io::ErrorKind::NotFound, format!("{name} is missing"))
}

fn forget(folder: &Path) {
    if let Err(error) = fs::remove_dir_all(folder) {
        tracing::warn!(%error, "an extra that isn't complete can't be removed");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_has_its_files() {
        for extra in [Extra::NOISE_CANCELLATION, Extra::BACKGROUND_EFFECTS, Extra::SMALL_BACKGROUND_EFFECTS] {
            assert_eq!(Extra::named(extra.name()), Some(extra));
        }
        assert_eq!(Extra::named("diagrams").is_some(), APART);
        assert_eq!(Extra::named("something else"), None);
        if !APART {
            let files = Extra::named("moon").and_then(Extra::files).unwrap();
            assert!(files.has("moon-east.jpg") && !files.has("mars.jpg"));
            assert!(files.read("moon.jpg").unwrap().starts_with(&[0xff, 0xd8]));
            assert!(files.read("mars.jpg").is_err());
        }
    }
}
