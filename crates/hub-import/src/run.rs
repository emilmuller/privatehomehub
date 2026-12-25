//! Brings to the hub what was found.
//!
//! Stopping is dropping the future of [`Import::run`], at any moment. Whatever was on its way is sent again the next
//! time, and the hub recognises everything it has.

use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex, PoisonError},
    time::Duration,
};

use futures::{StreamExt, stream};
use hub_client::{
    Error, OldChatWriter, OldMessage, Prepared, Session, Source,
    messenger::Attachment,
    protocol::{Audience, Bytes, History, NewUpload, UploadState},
};
use jiff::{
    Timestamp,
    civil::{Date, Time},
    tz::TimeZone,
};
use regex::Regex;
use serde::{Deserialize, Serialize};
use tempfile::TempDir;
use tokio::sync::watch;
use uuid::Uuid;

use crate::{
    CalendarFile, Chat, Entry, Found, Id, Photo, Unfinished,
    journal::{Journal, short},
    moment,
};

/// The hub works on one while the next ones are on their way.
const AT_ONCE: usize = 3;

/// A chat is saved after so many messages, so that an interruption costs little.
const MESSAGES_AT_ONCE: usize = 200;

/// The longest pause before the hub is tried again.
const LONGEST_PAUSE: Duration = Duration::from_secs(30);

/// What somebody decided after seeing what there is.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Choices {
    pub without_photos: bool,
    /// Whether each folder becomes an album. Only for folders that were chosen as they are, because exports have albums.
    pub folders_as_albums: bool,
    /// Names of calendars that stay behind.
    pub without_calendars: BTreeSet<String>,
    /// Titles of chats that stay behind.
    pub without_chats: BTreeSet<String>,
    /// By the title of a chat, what the person is called in it. For chats where nobody could tell.
    pub me: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum State {
    #[default]
    Working,
    /// The hub is out of reach. It goes on by itself.
    Waiting,
    Done,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Count {
    pub done: usize,
    pub of: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Progress {
    pub state: State,
    pub photos: Count,
    pub calendars: Count,
    pub messages: Count,
    /// What is on its way right now.
    pub now: String,
    pub outcome: Outcome,
}

/// What came of it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Outcome {
    /// Photos and videos that are here now, whether they came just now or before.
    pub photos: usize,
    /// Those that somebody has deleted here. They stay deleted.
    pub deleted: usize,
    /// Events that are new here.
    pub events: usize,
    /// Messages that are new here.
    pub messages: usize,
    /// What did not work, and why. Everything else is here.
    pub failed: Vec<(String, String)>,
}

pub struct Import {
    session: Session,
    found: Arc<Found>,
    choices: Choices,
    journal: Arc<Journal>,
    progress: watch::Sender<Progress>,
    photos: Mutex<HashSet<Uuid>>,
}

/// Does something again while the hub is out of reach.
macro_rules! patiently {
    ($this:expr, $try:expr) => {{
        let mut pause = Duration::from_millis(500);
        loop {
            match $try {
                Err(Error::Unreachable) => {
                    $this.set_state(State::Waiting);
                    tokio::time::sleep(pause).await;
                    pause = (pause * 2).min(LONGEST_PAUSE);
                }
                other => {
                    $this.set_state(State::Working);
                    break other;
                }
            }
        }
    }};
}

impl Import {
    /// `folder` is where this device remembers how far it came, one for each person.
    pub fn new(session: Session, found: Found, choices: Choices, folder: &Path) -> std::io::Result<Self> {
        let plan = Unfinished { paths: found.paths.clone(), choices: choices.clone() };
        let journal = Arc::new(Journal::open(folder, &plan)?);
        let things = &found.things;
        let start = Progress {
            photos: Count { done: 0, of: if choices.without_photos { 0 } else { things.photos.len() } },
            calendars: Count { done: 0, of: things.calendars.iter().filter(|c| choices.has_calendar(c)).count() },
            messages: Count {
                done: 0,
                of: things.chats.iter().filter(|chat| choices.has_chat(chat)).map(|chat| chat.lines.len()).sum(),
            },
            ..Progress::default()
        };
        Ok(Self {
            session,
            found: Arc::new(found),
            choices,
            journal,
            progress: watch::Sender::new(start),
            photos: Mutex::default(),
        })
    }

    /// How far it is, now and whenever that changes.
    pub fn progress(&self) -> watch::Receiver<Progress> {
        self.progress.subscribe()
    }

    /// The photos and videos that are here now, whether they came just now or before.
    pub fn photos(&self) -> HashSet<Uuid> {
        self.photos.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn tell(&self, change: impl FnOnce(&mut Progress)) {
        self.progress.send_modify(change);
    }

    fn set_state(&self, state: State) {
        self.progress.send_if_modified(|progress| std::mem::replace(&mut progress.state, state) != state);
    }

    /// One thing that does not work is no reason to stop, unless this device is signed out.
    fn note<T>(&self, name: &str, result: Result<T, Error>) -> Result<Option<T>, Error> {
        match result {
            Ok(done) => Ok(Some(done)),
            Err(error) if error.is_signed_out() => Err(error),
            Err(error) => {
                tracing::warn!("Something could not be imported: {error}");
                self.tell(|progress| progress.outcome.failed.push((name.into(), error.to_string())));
                Ok(None)
            }
        }
    }

    /// Brings everything. Only fails if this device is signed out.
    pub async fn run(&self) -> Result<Outcome, Error> {
        for calendar in self.found.things.calendars.iter().filter(|calendar| self.choices.has_calendar(calendar)) {
            let brought = self.calendar(calendar).await;
            self.note(&calendar.name, brought)?;
            self.tell(|progress| progress.calendars.done += 1);
        }
        let chats: Vec<&Chat> = self.found.things.chats.iter().filter(|chat| self.choices.has_chat(chat)).collect();
        if !chats.is_empty() {
            let there = patiently!(self, self.old_chats().await);
            // Without them, everything would come twice.
            if let Some(mut there) = self.note("Chats", there)? {
                for chat in chats {
                    let brought = self.chat(chat, &mut there).await;
                    self.note(&chat.title, brought)?;
                }
            }
        }
        if !self.choices.without_photos {
            let all = &self.found.things.photos;
            let mut photos = stream::iter(0..all.len()).map(|at| self.photo(&all[at])).buffer_unordered(AT_ONCE);
            while let Some(brought) = photos.next().await {
                brought?;
            }
        }
        if let Err(error) = self.journal.finish() {
            tracing::debug!("The import could not tidy up: {error}");
        }
        self.tell(|progress| {
            progress.state = State::Done;
            progress.now.clear();
        });
        Ok(self.progress.borrow().outcome.clone())
    }

    async fn calendar(&self, calendar: &CalendarFile) -> Result<(), Error> {
        self.tell(|progress| progress.now.clone_from(&calendar.name));
        let (found, file) = (self.found.clone(), calendar.file);
        let text = blocking(move || found.bundle.text(file)).await?;
        let imported = patiently!(self, self.session.bring_calendar(&calendar.name, &text).await)?;
        self.tell(|progress| progress.outcome.events += imported.new);
        for problem in imported.skipped {
            self.tell(|progress| progress.outcome.failed.push((calendar.name.clone(), problem)));
        }
        Ok(())
    }

    // Chats

    async fn old_chats(&self) -> Result<Vec<OldChatWriter>, Error> {
        let mut open = Vec::new();
        for chat in self.session.old_chats().await? {
            open.push(self.session.write_old_chat(chat).await?);
        }
        Ok(open)
    }

    async fn chat(&self, chat: &Chat, there: &mut Vec<OldChatWriter>) -> Result<(), Error> {
        self.tell(|progress| progress.now.clone_from(&chat.title));
        let marks = chat.marks();
        let at = same_chat(chat, &marks, there).unwrap_or_else(|| {
            there.push(OldChatWriter::new(chat.service, &chat.title, chat.is_group));
            there.len() - 1
        });
        let writer = &mut there[at];
        patiently!(self, self.session.begin_old_chat(writer).await)?;
        let me = match self.choices.me.get(&chat.title) {
            Some(name) => chat.people.iter().position(|who| who == name),
            None => chat.me,
        };
        let zone = TimeZone::system();
        let lines: Vec<_> = chat.lines.iter().zip(marks).collect();
        let mut is_changed = false;
        for lines in lines.chunks(MESSAGES_AT_ONCE) {
            let mut new = 0;
            for (line, mark) in lines {
                if !writer.wants(mark, line.file.is_some()) {
                    continue;
                }
                let mut files = Vec::new();
                if let Some(id) = line.file {
                    let name = &self.found.bundle.entries[id].name().to_owned();
                    let sent = self.attachment(writer.chat().id, id).await;
                    files.extend(self.note(name, sent)?);
                }
                let from = line.from.map(|who| writer.person(&chat.people[who], me == Some(who)));
                let is_left_out = line.is_left_out || line.file.is_some() && files.is_empty();
                let at = moment(line.at, &zone);
                let text = line.text.clone();
                writer.add(OldMessage { mark: mark.clone(), at, from, text, files, is_left_out });
                new += 1;
            }
            if new > 0 {
                patiently!(self, self.session.save_old_chat(writer, false).await)?;
                is_changed = true;
            }
            self.tell(|progress| {
                progress.messages.done += lines.len();
                progress.outcome.messages += new;
            });
        }
        if is_changed {
            patiently!(self, self.session.save_old_chat(writer, true).await)?;
        }
        Ok(())
    }

    async fn attachment(&self, chat: Uuid, id: Id) -> Result<Attachment, Error> {
        let ready = self.on_disk(id, None).await?;
        let path = ready.path.clone();
        let prepare = move || {
            let source = Source::File(path);
            Prepared::new(&source).map(|prepared| (source, prepared))
        };
        let (source, prepared) = blocking(prepare).await?;
        patiently!(self, self.session.attach(chat, source.clone(), prepared.clone(), |_| ()).await)
    }

    // Photos

    /// Brings a photo with its parts, and says so only when all of it is there.
    async fn photo(&self, photo: &Photo) -> Result<(), Error> {
        let entries = &self.found.bundle.entries;
        let mut albums = photo.history.albums.clone();
        if self.choices.folders_as_albums && albums.is_empty() {
            albums.extend(folder_name(&entries[photo.file]));
        }
        let known = History { albums, ..photo.history.clone() };
        let history = serde_json::to_string(&known).expect("plain data");
        let mut parts = vec![entries[photo.file].key.as_str(), photo.name.as_str(), history.as_str()];
        parts.extend(photo.parts.iter().map(|part| entries[*part].key.as_str()));
        let key = short(&parts);
        if let Some(file) = self.journal.came(&key) {
            self.count(Some(file));
            return Ok(());
        }
        self.tell(|progress| progress.now.clone_from(&photo.name));
        let brought = self.bring(photo.file, &photo.name, known).await;
        let brought = self.note(&photo.name, brought)?;
        let mut is_whole = brought.is_some();
        if let Some(Some(whole)) = brought {
            for part in &photo.parts {
                let name = entries[*part].name();
                let history = History { part_of: Some(whole), is_complete: true, ..History::default() };
                let brought = self.bring(*part, name, history).await;
                is_whole &= self.note(name, brought)?.is_some();
            }
        }
        if let Some(file) = brought
            && is_whole
        {
            self.journal.set_came(&key, file);
        }
        self.count(brought);
        Ok(())
    }

    /// One more photo is through: it is here, somebody has deleted it here, or it did not work.
    fn count(&self, brought: Option<Option<Uuid>>) {
        if let Some(Some(file)) = brought {
            self.photos.lock().unwrap_or_else(PoisonError::into_inner).insert(file);
        }
        self.tell(|progress| {
            progress.photos.done += 1;
            match brought {
                Some(Some(_)) => progress.outcome.photos += 1,
                Some(None) => progress.outcome.deleted += 1,
                None => {}
            }
        });
    }

    /// Brings one file, unless it is there already. `None` if somebody deleted it here.
    async fn bring(&self, id: Id, name: &str, history: History) -> Result<Option<Uuid>, Error> {
        let entry = &self.found.bundle.entries[id];
        let key = short(&[&entry.key]);
        // A file from a zip only has to be unpacked if the hub does not know it, or nobody has read it yet.
        let (content, mut ready) = match self.journal.fingerprint(&key) {
            Some(content) => (content, None),
            None => {
                let ready = self.on_disk(id, Some(&key)).await?;
                (ready.content.ok_or(Error::Protocol)?, Some(ready))
            }
        };
        let new = NewUpload {
            space: Audience::Private,
            parent: None,
            name: short_name(name),
            mime: if entry.ending() == "mp" { "video/mp4".into() } else { String::new() },
            size: entry.size,
            content: content.to_vec().into(),
            modified_at: named_after(name).or(entry.changed_at),
            replaces: None,
            history: Some(history),
        };
        // It may have been on its way when the app was closed.
        let sending = short(&[&key, &serde_json::to_string(&new).expect("plain data")]);
        let earlier = match self.journal.sending(&sending) {
            Some(upload) => match patiently!(self, self.session.upload_state(upload).await) {
                Ok(state) => Some(state),
                Err(error) if error.is_signed_out() => return Err(error),
                Err(_) => None,
            },
            None => None,
        };
        let mut state = match earlier {
            Some(state) => state,
            None => patiently!(self, self.session.begin_upload(&new).await)?,
        };
        loop {
            let (upload, offset) = match state {
                UploadState::Done(file) => return Ok(Some(file.id)),
                UploadState::Deleted => return Ok(None),
                UploadState::Send { upload, offset } => (upload, offset),
            };
            self.journal.set_sending(&sending, upload);
            if ready.is_none() {
                ready = Some(self.on_disk(id, None).await?);
            }
            let mut file = tokio::fs::File::open(&ready.as_ref().ok_or(Error::Protocol)?.path).await?;
            match self.session.continue_upload(&mut file, upload, offset, |_| ()).await {
                Ok(file) => return Ok(Some(file.id)),
                // Asking again tells how much has arrived. If all of it did, there is nothing left to ask about.
                Err(Error::Unreachable) => {
                    state = match patiently!(self, self.session.upload_state(upload).await) {
                        Ok(state) => state,
                        Err(error) if error.is_signed_out() => return Err(error),
                        Err(_) => patiently!(self, self.session.begin_upload(&new).await)?,
                    };
                }
                Err(error) => return Err(error),
            }
        }
    }

    /// Unpacks a file if it has to be. With a `key`, it is read as well and its fingerprint noted.
    async fn on_disk(&self, id: Id, key: Option<&str>) -> Result<Ready, Error> {
        let (found, temporary, wants_content) = (self.found.clone(), self.journal.temporary(), key.is_some());
        let ready = blocking(move || {
            let entry = &found.bundle.entries[id];
            if let Some(path) = entry.on_disk() {
                let content = wants_content.then(|| found.bundle.copy(id, &mut std::io::sink())).transpose()?;
                return Ok(Ready { path: path.into(), content, _folder: None });
            }
            let folder = TempDir::new_in(temporary)?;
            let path = folder.path().join(safe_name(entry.name()));
            let content = found.bundle.copy(id, &mut std::fs::File::create(&path)?)?;
            Ok(Ready { path, content: Some(content), _folder: Some(folder) })
        });
        let ready = ready.await?;
        if let (Some(key), Some(content)) = (key, ready.content) {
            self.journal.set_fingerprint(key, content);
        }
        Ok(ready)
    }
}

impl Choices {
    pub fn has_calendar(&self, calendar: &CalendarFile) -> bool {
        !self.without_calendars.contains(&calendar.name)
    }

    pub fn has_chat(&self, chat: &Chat) -> bool {
        !self.without_chats.contains(&chat.title)
    }
}

/// A file that can be opened by its path. One from a zip file is deleted again afterwards.
struct Ready {
    path: PathBuf,
    content: Option<[u8; 32]>,
    _folder: Option<TempDir>,
}

async fn blocking<T: Send + 'static>(work: impl FnOnce() -> std::io::Result<T> + Send + 'static) -> Result<T, Error> {
    let done = tokio::task::spawn_blocking(work).await;
    Ok(done.unwrap_or_else(|crashed| Err(crashed.into()))?)
}

/// The folder that somebody made. What cameras and phones call theirs says nothing.
fn folder_name(entry: &Entry) -> Option<String> {
    let names = entry.folder().rsplit('/').chain([entry.container.as_str()]);
    let is_of_a_camera = |name: &str| {
        let name = name.to_lowercase();
        let digits = name.chars().take_while(char::is_ascii_digit).count();
        ["", "dcim", "camera", "camera roll", "pictures", "photos", "images", "bilder", "100media"].contains(&name.as_str())
            // `100APPLE`, `101_PANA`, and folders for a year, a month or a day.
            || digits == 3 && name.len() <= 8 && name.len() > 3
            || name.chars().all(|c| c.is_ascii_digit() || matches!(c, '-' | '_' | '.' | ' '))
    };
    names.into_iter().find(|name| !is_of_a_camera(name)).map(str::to_owned)
}

/// Many apps name photos after the moment, such as `PXL_20240311_183022711.jpg`, `IMG-20240311-WA0001.jpg` and
/// `2024-03-11 18.30.22.jpg`. That survives more than the date of the file does.
fn named_after(name: &str) -> Option<Timestamp> {
    static MOMENT: LazyLock<Regex> = LazyLock::new(|| {
        let day = r"((?:19|20)\d\d)([-_.]?)(0[1-9]|1[0-2])[-_.]?(0[1-9]|[12]\d|3[01])";
        let time = r"[-_ T]+(?:at )?([01]\d|2[0-3])[-_.:]?([0-5]\d)[-_.:]?([0-5]\d)";
        Regex::new(&format!(r"(?:^|\D){day}(?:{time}|(?:\D|$))")).expect("it is tested")
    });
    let found = MOMENT.captures(name)?;
    let number = |at: usize| found.get(at).and_then(|part| part.as_str().parse::<i8>().ok());
    let day = Date::new(found[1].parse().ok()?, number(3)?, number(4)?).ok()?;
    // Without a time, noon is the least wrong.
    let time = Time::new(number(5).unwrap_or(12), number(6).unwrap_or(0), number(7).unwrap_or(0), 0).ok()?;
    let at = TimeZone::system().to_timestamp(day.to_datetime(time)).ok()?;
    (at <= Timestamp::now()).then_some(at)
}

/// A name every system can store. The ending stays, because it says what kind of file it is.
fn safe_name(name: &str) -> String {
    let name: String =
        name.chars().map(|c| if c.is_control() || r#"\/:*?"<>|"#.contains(c) { '_' } else { c }).collect();
    let name = short_name(name.trim_end_matches(['.', ' ']));
    if name.is_empty() { "file".into() } else { name }
}

/// At most as long as the hub and most systems allow.
fn short_name(name: &str) -> String {
    const LONGEST: usize = 200;
    if name.len() <= LONGEST {
        return name.into();
    }
    let ending = name.rfind('.').map_or("", |dot| &name[dot..]);
    let ending = if ending.len() > 20 { "" } else { ending };
    format!("{}{ending}", &name[..name.floor_char_boundary(LONGEST - ending.len())])
}

/// Finds the chat that has these messages already. People and groups get other names, so what was said decides. Two
/// chats can have a `Happy new year!` in the same minute, so that alone is not enough.
fn same_chat(chat: &Chat, marks: &[Bytes], there: &[OldChatWriter]) -> Option<usize> {
    let marks: HashSet<Bytes> = marks.iter().cloned().collect();
    let zone = TimeZone::system();
    let candidates = there.iter().enumerate().filter_map(|(at, writer)| {
        let old = writer.chat();
        if old.service != chat.service || old.is_group != chat.is_group {
            return None;
        }
        let has_name = old.title == chat.title;
        let common = writer.has(&marks);
        let (first, last) = (old.pages.first()?.first, old.pages.last()?.last);
        // Only the time that both know can be compared.
        let both = chat.lines.iter().filter(|line| (first..=last).contains(&moment(line.at, &zone))).count();
        let is_same = match both.min(old.count()) {
            0 => has_name,
            few if has_name => common * 4 >= few || common >= 20,
            few => common >= 5 && common * 2 >= few,
        };
        is_same.then_some((common, at))
    });
    candidates.max().map(|(_, at)| at)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_tell_when_a_photo_was_taken() {
        let at = |name| named_after(name).map(|at| TimeZone::system().to_datetime(at).to_string());
        assert_eq!(at("PXL_20240311_183022711.jpg").as_deref(), Some("2024-03-11T18:30:22"));
        assert_eq!(at("2024-03-11 18.30.22.jpg").as_deref(), Some("2024-03-11T18:30:22"));
        assert_eq!(at("Screenshot 2024-03-11 at 18.30.22.png").as_deref(), Some("2024-03-11T18:30:22"));
        assert_eq!(at("IMG-20240311-WA0001.jpg").as_deref(), Some("2024-03-11T12:00:00"));
        assert_eq!(at("IMG_1234.jpg"), None);
        assert_eq!(at("120240311.jpg"), None);
        assert_eq!(at("20241341.jpg"), None);
    }

    #[test]
    fn names_fit_everywhere() {
        assert_eq!(safe_name("a/b:c?.jpg"), "a_b_c_.jpg");
        assert_eq!(safe_name(" .. "), "file");
        let long = short_name(&format!("{}.jpg", "\u{e6}".repeat(150)));
        assert!(long.len() <= 200 && long.ends_with("\u{e6}.jpg"));
    }
}
