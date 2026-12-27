//! What a device keeps of the hub's answers, so that people can read them while the hub cannot be reached.
//!
//! Whatever somebody looks at is kept as it came, sealed with a key of their account, and comes back when the hub does
//! not answer the same question. Nothing can be changed that way. A new kind of question only has to be in [`KEPT`].

use std::{
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
    time::{Duration, SystemTime},
};

use bytes::Bytes;
use hub_crypto::locker::Locker;
use jiff::{Timestamp, ZonedDateTime};
use reqwest::Url;
use serde::{Serialize, de::DeserializeOwned};

use crate::now;

/// How much room the copies of one account may take, and how long one stays that nobody has asked for again. Pictures
/// have their own, because a few hundred of them would push out everything there is to read.
const ROOM: u64 = 256 << 20;
const ROOM_FOR_PICTURES: u64 = 1 << 30;
const STAYS: Duration = Duration::from_secs(90 * 24 * 60 * 60);
/// An answer that is larger is a file rather than something to read.
const LARGEST: usize = 8 << 20;

/// How long an answer is true enough to be shown again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Holds {
    /// It is about something that stays as it is until somebody changes it.
    Always,
    /// It says what is on today.
    Today,
    Hours(u32),
}

/// What is kept, by how the path begins. Nothing in here may be a password, a key or a code. What is missing stays that
/// way: chats keep themselves, and whoever synchronizes something must never hear an old answer.
const KEPT: &[(&str, Holds)] = &[
    ("/ai/conversations", Holds::Always),
    ("/albums", Holds::Always),
    ("/arrangement", Holds::Always),
    ("/assistant", Holds::Always),
    ("/attachments", Holds::Always),
    ("/background", Holds::Always),
    ("/calendar/agenda", Holds::Always),
    ("/calendar/countries", Holds::Always),
    ("/calendar/events", Holds::Always),
    ("/calendar/providers", Holds::Always),
    ("/calendars", Holds::Always),
    ("/circles", Holds::Always),
    ("/contacts", Holds::Always),
    ("/day", Holds::Today),
    ("/files", Holds::Always),
    ("/folders", Holds::Always),
    ("/home/location", Holds::Always),
    ("/home/page", Holds::Today),
    ("/home/weather", Holds::Hours(3)),
    ("/homes", Holds::Always),
    ("/mail/counts", Holds::Always),
    ("/mail/labels", Holds::Always),
    ("/mail/mailboxes", Holds::Always),
    ("/mail/mails", Holds::Always),
    ("/mail/threads", Holds::Always),
    ("/me", Holds::Always),
    ("/papers", Holds::Always),
    ("/people", Holds::Always),
    ("/photos", Holds::Always),
    ("/places", Holds::Always),
    ("/posts", Holds::Always),
    ("/screens", Holds::Always),
    ("/search/entry", Holds::Always),
    ("/weather", Holds::Hours(12)),
    ("/wiki", Holds::Always),
];

/// The hub hands these out for a folder on the computer, which has to know what is there now.
const NEVER: &[&str] = &["/files/tree"];

/// Something to ask the hub, in the words that it is known by.
#[derive(Debug, Clone)]
pub(crate) struct Question {
    words: String,
    holds: Holds,
    is_picture: bool,
}

impl Question {
    /// `None` if the answer is not for keeping. `body` is what a question says that does not fit into an address.
    pub(crate) fn new(address: &Url, body: Option<&[u8]>) -> Option<Self> {
        let path = address.path().strip_prefix("/v1")?;
        let begins =
            |start: &str| path.strip_prefix(start).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'));
        if NEVER.iter().any(|start| begins(start)) {
            return None;
        }
        let (_, holds) = *KEPT.iter().find(|(start, _)| begins(start))?;
        let is_picture = path.contains("/preview/");
        // Which day it is only says from when an answer should be.
        let asked = address.query_pairs().filter(|(name, _)| name != "today");
        let mut words = asked.fold(path.to_owned(), |words, (name, value)| format!("{words}\n{name}={value}"));
        if let Some(body) = body {
            words.push('\n');
            words.push_str(&String::from_utf8_lossy(body));
        }
        Some(Self { words, holds, is_picture })
    }

    /// What the app itself wants to remember about the hub.
    fn own(words: &str) -> Self {
        Self { words: words.into(), holds: Holds::Always, is_picture: false }
    }
}

/// The copies of one account on this device.
pub(crate) struct Copies {
    folder: PathBuf,
    locker: Locker,
    /// Names the files, so that they do not say what somebody looked at.
    names: [u8; 32],
    /// What was written since the app started. The same answer comes many times a day.
    written: Mutex<HashMap<PathBuf, blake3::Hash>>,
}

impl Copies {
    pub(crate) fn open(folder: PathBuf, key: &[u8; 32]) -> Self {
        let names = blake3::derive_key("Private Home Hub 2026-12-25 names of saved copies", key);
        Self { folder, locker: Locker::new(key), names, written: Mutex::default() }
    }

    fn file(&self, question: &Question) -> PathBuf {
        let name = blake3::keyed_hash(&self.names, question.words.as_bytes());
        self.folder_of(question).join(&name.to_hex()[..32])
    }

    fn folder_of(&self, question: &Question) -> PathBuf {
        if question.is_picture { self.pictures() } else { self.folder.clone() }
    }

    fn pictures(&self) -> PathBuf {
        self.folder.join("pictures")
    }

    /// Reads and writes on the disk, so it takes a thread that may wait.
    pub(crate) fn keep(&self, question: &Question, answer: &[u8]) {
        if answer.len() > LARGEST {
            return;
        }
        let file = self.file(question);
        let hash = blake3::hash(answer);
        if self.written().insert(file.clone(), hash) == Some(hash) {
            return;
        }
        let write = || {
            fs::create_dir_all(self.folder_of(question))?;
            // Two answers to the same question may come at the same time.
            let new = file.with_extension(uuid::Uuid::now_v7().simple().to_string());
            fs::write(&new, self.locker.seal(question.words.as_bytes(), answer))?;
            fs::rename(&new, &file).inspect_err(|_| drop(fs::remove_file(&new)))
        };
        if let Err(error) = write() {
            self.written().remove(&file);
            tracing::warn!(%error, "an answer could not be kept for later");
        }
    }

    pub(crate) fn read(&self, question: &Question) -> Option<Bytes> {
        let file = self.file(question);
        let from = Timestamp::try_from(fs::metadata(&file).ok()?.modified().ok()?).ok()?;
        if !question.holds.is_true(from, &now()) {
            return None;
        }
        self.locker.open(question.words.as_bytes(), &fs::read(file).ok()?).ok().map(Bytes::from)
    }

    pub(crate) fn forget(&self, question: &Question) {
        let file = self.file(question);
        self.written().remove(&file);
        if let Err(error) = fs::remove_file(file)
            && error.kind() != io::ErrorKind::NotFound
        {
            tracing::warn!(%error, "a copy of something that is gone could not be removed");
        }
    }

    pub(crate) fn remember<T: Serialize>(&self, words: &str, value: &T) {
        if let Ok(value) = serde_json::to_vec(value) {
            self.keep(&Question::own(words), &value);
        }
    }

    pub(crate) fn remembered<T: DeserializeOwned>(&self, words: &str) -> Option<T> {
        serde_json::from_slice(&self.read(&Question::own(words))?).ok()
    }

    /// When something was kept the last time.
    pub(crate) fn newest(&self) -> Option<Timestamp> {
        files(&self.folder).ok()?.into_iter().map(|file| file.at).max()?.try_into().ok()
    }

    /// Makes room for new ones. Once every time the app starts is enough.
    pub(crate) fn tidy(&self) -> io::Result<()> {
        tidy(&self.folder, ROOM)?;
        tidy(&self.pictures(), ROOM_FOR_PICTURES)
    }

    fn written(&self) -> std::sync::MutexGuard<'_, HashMap<PathBuf, blake3::Hash>> {
        self.written.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Holds {
    fn is_true(self, from: Timestamp, now: &ZonedDateTime) -> bool {
        match self {
            Self::Always => true,
            Self::Today => now.time_zone().to_datetime(from).date() == now.date(),
            Self::Hours(hours) => now.timestamp().duration_since(from).as_hours() < i64::from(hours),
        }
    }
}

#[allow(clippy::disallowed_methods, reason = "a browser has no folder with copies")]
fn tidy(folder: &Path, mut room: u64) -> io::Result<()> {
    let mut files = files(folder)?;
    files.sort_by_key(|file| std::cmp::Reverse(file.at));
    let now = SystemTime::now();
    for file in files {
        let is_old = now.duration_since(file.at).is_ok_and(|age| age > STAYS);
        match room.checked_sub(file.size).filter(|_| !is_old && !file.is_left_over) {
            Some(left) => room = left,
            None => fs::remove_file(file.path)?,
        }
    }
    Ok(())
}

struct Kept {
    path: PathBuf,
    at: SystemTime,
    size: u64,
    /// The app was stopped while it wrote this.
    is_left_over: bool,
}

fn files(folder: &Path) -> io::Result<Vec<Kept>> {
    let entries = match fs::read_dir(folder) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        entries => entries?,
    };
    let about = |entry: io::Result<fs::DirEntry>| {
        let entry = entry?;
        let (path, about) = (entry.path(), entry.metadata()?);
        let is_left_over = path.extension().is_some();
        Ok(about.is_file().then_some(Kept { at: about.modified()?, size: about.len(), is_left_over, path }))
    };
    entries.map(about).filter_map(io::Result::transpose).collect()
}

#[cfg(test)]
mod tests {
    use jiff::tz::TimeZone;

    use super::*;

    fn asks(address: &str) -> Option<Question> {
        Question::new(&Url::parse(&format!("https://hub/v1{address}")).unwrap(), None)
    }

    #[test]
    fn only_what_people_read_is_kept() {
        for kept in ["/me", "/people/1/photos?after=0", "/calendars", "/wiki/home/pages/1", "/files?space=home&after=0"]
        {
            assert!(asks(kept).is_some(), "{kept}");
        }
        for not in
            ["/meet", "/files/tree?since=5", "/chats", "/backups/recovery-key", "/devices", "/live", "/uploads/1"]
        {
            assert!(asks(not).is_none(), "{not}");
        }
    }

    #[test]
    fn an_answer_is_true_for_as_long_as_it_can_be() {
        let zone = TimeZone::get("Europe/Oslo").unwrap();
        let at = |text: &str| text.parse::<Timestamp>().unwrap();
        let there = |text: &str| at(text).to_zoned_datetime(zone.clone());
        let evening = at("2026-12-25T22:30:00Z");
        let night = there("2026-12-25T23:30:00Z");
        assert!(Holds::Always.is_true(evening, &there("2027-12-25T22:30:00Z")));
        assert!(!Holds::Today.is_true(evening, &night));
        assert!(Holds::Today.is_true(at("2026-12-25T00:30:00Z"), &there("2026-12-25T22:30:00Z")));
        assert!(Holds::Hours(3).is_true(evening, &night));
        assert!(!Holds::Hours(1).is_true(evening, &night));
    }

    #[test]
    fn comes_back_for_the_same_question_of_the_same_account_only() {
        let folder = std::env::temp_dir().join(format!("copies-{}", uuid::Uuid::now_v7()));
        let copies = Copies::open(folder.clone(), &[1; 32]);
        let (one, other) = (asks("/wiki/home/pages/1").unwrap(), asks("/wiki/home/pages/2").unwrap());
        copies.keep(&one, b"\"Sunday is pancake day\"");
        assert_eq!(copies.read(&one).unwrap(), "\"Sunday is pancake day\"");
        assert!(copies.read(&other).is_none() && copies.newest().is_some());
        assert!(Copies::open(folder.clone(), &[2; 32]).read(&one).is_none());

        // Nothing on the disk says what it is, not even to somebody who swaps two of them.
        let names: Vec<_> = files(&folder).unwrap().into_iter().map(|file| file.path).collect();
        let [file] = &names[..] else { panic!("{names:?}") };
        assert!(!fs::read(file).unwrap().windows(7).any(|part| part == b"pancake"));
        fs::copy(file, copies.file(&other)).unwrap();
        assert!(copies.read(&other).is_none());

        // The next answer takes its place, and what was not finished goes.
        copies.keep(&one, b"\"Sunday is waffle day\"");
        assert_eq!(copies.read(&one).unwrap(), "\"Sunday is waffle day\"");
        fs::write(file.with_extension("half"), "half").unwrap();
        copies.tidy().unwrap();
        assert!(copies.read(&one).is_some() && !file.with_extension("half").exists());
        copies.forget(&one);
        assert!(copies.read(&one).is_none());
        copies.keep(&one, b"\"Sunday is waffle day\"");
        assert!(copies.read(&one).is_some());

        // Pictures do not take the room of what there is to read.
        let (picture, texts) = (asks("/files/1/preview/small").unwrap(), files(&folder).unwrap().len());
        copies.keep(&picture, b"jpeg");
        copies.tidy().unwrap();
        assert_eq!(copies.read(&picture).unwrap(), "jpeg");
        assert_eq!((files(&folder).unwrap().len(), files(&copies.pictures()).unwrap().len()), (texts, 1));
        fs::remove_dir_all(folder).unwrap();
    }
}
