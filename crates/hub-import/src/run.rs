//! Brings to the hub what was found.
//!
//! Stopping is dropping the future of [`Import::run`], at any moment. Whatever was on its way is sent again the next
//! time, and the hub recognises everything it has.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{Arc, LazyLock},
    time::Duration,
};

use futures::{StreamExt, stream};
use hub_client::{
    Error, OldChatWriter, OldMessage, Prepared, Session, Source,
    messenger::Attachment,
    protocol::{
        Audience, Bytes, FileKind, History, NewFolder, NewNote, NewPost, NewUpload, Note, NoteStays, Post, SameName,
        TreeItem, UploadState,
        ai::{Schedule, When},
        attachments::{Attachable, ChangeAttachments, WithAttachments},
        data::{ChatCopy, DataCopy, LeftOut, MailCopy},
        safe_name,
        search::Named,
        wiki::{BringWikiPage, SaveWikiPage, WikiFileCopy, WikiPage, private_lines},
    },
};
use hub_words::{capital, count};
use jiff::{
    Timestamp,
    civil::{Date, Time},
    tz::TimeZone,
};
use parking_lot::Mutex;
use regex::Regex;
use serde::{Deserialize, Serialize};
use tempfile::TempDir;
use tokio::sync::watch;
use uuid::Uuid;

use crate::{
    CalendarFile, Chat, Data, Entry, Found, Id, OtherFile, Photo, Several, Unfinished,
    hub::comes_along,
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
    /// Names of the tables from another hub that stay behind.
    pub without_data: BTreeSet<String>,
    /// Names of those that everyone at home should see. The others are private.
    pub shared_data: BTreeSet<String>,
    pub without_files: bool,
    pub without_wiki: bool,
    /// Chats with the assistant.
    pub without_assistant: bool,
    pub without_tasks: bool,
    /// Labels, rules and templates for email.
    pub without_mail: bool,
    /// Everyone at home sees a post, so they only come along if somebody wants that.
    pub with_posts: bool,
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
    pub files: Count,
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
    /// Files that are here now and are no photos.
    pub files: usize,
    /// Entries in lists, projects and everything else in the tables of another hub that are new here.
    pub entries: usize,
    /// Pages of the wiki that are new here.
    pub pages: usize,
    /// Chats with the assistant that are new here.
    pub assistant: usize,
    /// Scheduled tasks that are new here. They are paused.
    pub tasks: usize,
    /// Labels, rules and templates for email that are new here.
    pub mail: usize,
    pub posts: usize,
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
    /// What this hub calls the files that another one knew by other ids.
    here: Mutex<HashMap<Uuid, Uuid>>,
    /// Pages of the wiki by all that can be attached of them: the page of another hub or its private lines.
    pages: Mutex<HashMap<Uuid, Uuid>>,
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
            files: Count { done: 0, of: if choices.without_files { 0 } else { things.files.len() } },
            ..Progress::default()
        };
        Ok(Self {
            session,
            found: Arc::new(found),
            choices,
            journal,
            progress: watch::Sender::new(start),
            photos: Mutex::default(),
            here: Mutex::default(),
            pages: Mutex::default(),
        })
    }

    /// How far it is, now and whenever that changes.
    pub fn progress(&self) -> watch::Receiver<Progress> {
        self.progress.subscribe()
    }

    /// The photos and videos that are here now, whether they came just now or before.
    pub fn photos(&self) -> HashSet<Uuid> {
        self.photos.lock().clone()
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
        if !self.choices.without_files {
            self.files().await?;
        }
        // These refer to files, so they come when it is known what those are called here.
        for data in self.found.things.data.iter().filter(|data| !self.choices.without_data.contains(&data.name)) {
            let brought = self.data(data).await;
            self.note(&data.name, brought)?;
        }
        if !self.choices.without_wiki {
            for wiki in &self.found.things.wiki {
                let brought = self.wiki(wiki).await;
                self.note("Wiki", brought)?;
            }
        }
        if !self.choices.without_assistant {
            for chat in &self.found.things.assistant {
                let brought = self.assistant(*chat).await;
                self.note("Chat with the assistant", brought)?;
            }
        }
        if !self.choices.without_tasks {
            for tasks in &self.found.things.tasks {
                let brought = self.tasks(tasks).await;
                self.note("Scheduled tasks", brought)?;
            }
        }
        if !self.choices.without_mail {
            for mail in &self.found.things.mail {
                let brought = self.mail(mail).await;
                self.note("Mail", brought)?;
            }
        }
        if self.choices.with_posts {
            for posts in &self.found.things.posts {
                let brought = self.posts(posts).await;
                self.note("Posts", brought)?;
            }
        }
        // These refer to all that came before.
        for attachments in &self.found.things.attachments {
            let brought = self.attachments(attachments).await;
            self.note("Attachments", brought)?;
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
            there.push(OldChatWriter::new(&chat.service, &chat.title, chat.is_group));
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
            self.knows(photo.theirs, file);
            self.count(Some(file));
            return Ok(());
        }
        self.tell(|progress| progress.now.clone_from(&photo.name));
        let brought = self.bring(photo.file, &photo.name, None, Some(known)).await;
        let brought = self.note(&photo.name, brought)?;
        let mut is_whole = brought.is_some();
        if let Some(Some(whole)) = brought {
            for part in &photo.parts {
                let name = entries[*part].name();
                let history = History { part_of: Some(whole), is_complete: true, ..History::default() };
                let brought = self.bring(*part, name, None, Some(history)).await;
                is_whole &= self.note(name, brought)?.is_some();
            }
        }
        if let Some(file) = brought
            && is_whole
        {
            self.journal.set_came(&key, file);
        }
        self.knows(photo.theirs, brought.flatten());
        self.count(brought);
        Ok(())
    }

    /// One more photo is through: it is here, somebody has deleted it here, or it did not work.
    fn count(&self, brought: Option<Option<Uuid>>) {
        if let Some(Some(file)) = brought {
            self.photos.lock().insert(file);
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

    /// Remembers what a file of another hub is called here.
    fn knows(&self, theirs: Option<Uuid>, ours: Option<Uuid>) {
        if let (Some(theirs), Some(ours)) = (theirs, ours) {
            self.here.lock().insert(theirs, ours);
        }
    }

    fn knows_page(&self, theirs: Uuid, ours: Uuid) {
        self.knows(Some(theirs), Some(ours));
        self.pages.lock().extend([(ours, ours), (private_lines(theirs), ours)]);
    }

    /// What something of another hub can go by here. All lines of a page are private at first, and one that was there
    /// before can have others.
    fn goes_by(&self, theirs: &Named) -> Vec<Named> {
        match self.pages.lock().get(&theirs.id) {
            Some(page) => vec![Named::wiki_page(private_lines(*page)), Named::wiki_page(*page)],
            None => vec![theirs.clone()],
        }
    }

    /// Brings one file, unless it is there already. `None` if somebody deleted it here. Something with a history goes among
    /// the photos, and the hub knows it again. Everything else goes into the folder `parent`.
    async fn bring(
        &self,
        id: Id,
        name: &str,
        parent: Option<Uuid>,
        history: Option<History>,
    ) -> Result<Option<Uuid>, Error> {
        let entry = &self.found.bundle.entries[id];
        let key = short(&[&entry.key]);
        // A file from a zip only has to be unpacked if the hub does not know it, or nobody has read it yet.
        let (content, mut ready) = self.fingerprint(id, &key).await?;
        let new = NewUpload {
            space: Audience::Private,
            parent,
            name: short_name(name),
            mime: if entry.ending() == "mp" { "video/mp4".into() } else { String::new() },
            size: entry.size,
            content: content.to_vec().into(),
            modified_at: named_after(name).or(entry.changed_at),
            replaces: None,
            history,
            unsorted: false,
            same_name: SameName::Both,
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

    /// What is in a file, and the file itself if it had to be opened for that.
    async fn fingerprint(&self, id: Id, key: &str) -> Result<([u8; 32], Option<Ready>), Error> {
        if let Some(content) = self.journal.fingerprint(key) {
            return Ok((content, None));
        }
        let ready = self.on_disk(id, Some(key)).await?;
        Ok((ready.content.ok_or(Error::Protocol)?, Some(ready)))
    }

    // From another hub

    /// Brings the files that are no photos into the folders that they were in.
    async fn files(&self) -> Result<(), Error> {
        let things = &self.found.things;
        if things.files.is_empty() && things.folders.is_empty() {
            return Ok(());
        }
        let tree = patiently!(self, self.session.tree(None).await);
        let Some(tree) = self.note("Files", tree)? else { return Ok(()) };
        let mut there: HashMap<(Option<Uuid>, String), TreeItem> = HashMap::new();
        for item in tree.items.into_iter().filter(|item| item.space == Audience::Private) {
            there.insert((item.parent, item.name.to_lowercase()), item);
        }
        let mut folders: HashMap<Vec<String>, Uuid> = HashMap::new();
        for folder in &things.folders {
            let made = self.folder(&folder.path, folder.keep_out_of_photos, &there, &mut folders).await;
            self.note(folder.path.last().map_or("", String::as_str), made)?;
        }
        for file in &things.files {
            self.tell(|progress| progress.now.clone_from(&file.name));
            let brought = self.file(file, &there, &mut folders).await;
            let brought = self.note(&file.name, brought)?;
            self.knows(Some(file.theirs), brought.flatten());
            self.tell(|progress| {
                progress.files.done += 1;
                progress.outcome.files += usize::from(brought.flatten().is_some());
            });
        }
        Ok(())
    }

    /// The folder with this name in the one around it. It is made if it is not there.
    async fn folder(
        &self,
        path: &[String],
        keep_out_of_photos: bool,
        there: &HashMap<(Option<Uuid>, String), TreeItem>,
        folders: &mut HashMap<Vec<String>, Uuid>,
    ) -> Result<Option<Uuid>, Error> {
        let mut parent = None;
        for depth in 1..=path.len() {
            let (path, name) = (&path[..depth], &path[depth - 1]);
            if let Some(known) = folders.get(path) {
                parent = Some(*known);
                continue;
            }
            let known = there.get(&(parent, name.to_lowercase())).filter(|item| item.kind == FileKind::Folder);
            let folder = match known {
                Some(item) => item.id,
                None => {
                    let new = NewFolder { space: Audience::Private, parent, name: name.clone(), keep_out_of_photos };
                    patiently!(self, self.session.create_folder(&new).await)?.id
                }
            };
            folders.insert(path.to_vec(), folder);
            parent = Some(folder);
        }
        Ok(parent)
    }

    async fn file(
        &self,
        file: &OtherFile,
        there: &HashMap<(Option<Uuid>, String), TreeItem>,
        folders: &mut HashMap<Vec<String>, Uuid>,
    ) -> Result<Option<Uuid>, Error> {
        let parent = self.folder(&file.folder, false, there, folders).await?;
        let key = short(&[&self.found.bundle.entries[file.file].key]);
        let (content, _) = self.fingerprint(file.file, &key).await?;
        let known = there.get(&(parent, file.name.to_lowercase()));
        if let Some(same) = known.filter(|item| item.content.as_ref().is_some_and(|there| there.0 == content)) {
            return Ok(Some(same.id));
        }
        self.bring(file.file, &file.name, parent, None).await
    }

    /// The text of something that another hub wrote, with the ids that files have here.
    async fn of_a_hub(&self, file: Id) -> Result<String, Error> {
        let (found, here) = (self.found.clone(), self.here.lock().clone());
        blocking(move || Ok(with_ids(&found.bundle.whole_text(file)?, &here))).await
    }

    async fn data(&self, data: &Data) -> Result<(), Error> {
        self.tell(|progress| progress.now.clone_from(&data.name));
        let copy: DataCopy = serde_json::from_str(&self.of_a_hub(data.file).await?).map_err(|_| Error::Protocol)?;
        let to = if self.choices.shared_data.contains(&data.name) { Audience::Home } else { Audience::Private };
        let brought = patiently!(self, self.session.bring_data(&copy, to).await)?;
        self.tell(|progress| {
            progress.outcome.entries += brought.new as usize;
            progress.outcome.failed.extend(brought.left_out.into_iter().map(|what| (data.name.clone(), what)));
        });
        Ok(())
    }

    /// Pages that are there already stay as they are.
    async fn wiki(&self, wiki: &Several) -> Result<(), Error> {
        self.tell(|progress| progress.now = "Wiki".into());
        let pages: Vec<WikiPage> =
            serde_json::from_str(&self.of_a_hub(wiki.file).await?).map_err(|_| Error::Protocol)?;
        let there = patiently!(self, self.session.wiki().await)?;
        let mut there: HashMap<(String, String), Uuid> =
            there.into_iter().map(|card| ((card.folder.to_lowercase(), card.name.to_lowercase()), card.id)).collect();
        for page in pages {
            let card = &page.card;
            let name = (card.folder.to_lowercase(), card.name.to_lowercase());
            if let Some(same) = there.get(&name) {
                self.knows_page(card.id, *same);
                continue;
            }
            let new = SaveWikiPage {
                of: Audience::Private,
                id: None,
                folder: card.folder.clone(),
                name: card.name.clone(),
                about: card.about.clone(),
                always: card.always,
                applies_to: card.applies_to.clone(),
                private: true,
                text: with_addresses(&page),
                version: 0,
                shown: vec![],
                sources: vec![],
            };
            let files: Vec<WikiFileCopy> = match self.found.things.wiki_files.get(&card.id) {
                Some(files) => serde_json::from_str(&self.of_a_hub(*files).await?).map_err(|_| Error::Protocol)?,
                None => Vec::new(),
            };
            let saved = if files.is_empty() && page.origin.is_none() {
                patiently!(self, self.session.save_wiki_page(&new).await)
            } else {
                let new = BringWikiPage { page: new, files, origin: page.origin.clone() };
                patiently!(self, self.session.bring_wiki_page(&new).await)
            };
            if let Some(saved) = self.note(&card.name, saved)? {
                self.knows_page(card.id, saved.page.card.id);
                there.insert(name, saved.page.card.id);
                self.tell(|progress| progress.outcome.pages += 1);
            }
        }
        Ok(())
    }

    /// A chat with the assistant, which can go on here.
    async fn assistant(&self, chat: Id) -> Result<(), Error> {
        let copy: ChatCopy = serde_json::from_str(&self.of_a_hub(chat).await?).map_err(|_| Error::Protocol)?;
        self.tell(|progress| progress.now.clone_from(&copy.title));
        let is_new = patiently!(self, self.session.ai().bring_conversation(&copy).await)?;
        self.tell(|progress| progress.outcome.assistant += usize::from(is_new));
        Ok(())
    }

    /// What the assistant did by itself in the other hub. It does nothing here until the person wants it to.
    async fn tasks(&self, tasks: &Several) -> Result<(), Error> {
        self.tell(|progress| progress.now = "Scheduled tasks".into());
        let tasks: Vec<Schedule> =
            serde_json::from_str(&self.of_a_hub(tasks.file).await?).map_err(|_| Error::Protocol)?;
        for task in tasks {
            // Its time was between the export and now.
            if matches!(task.when, When::Once(at) if at <= Timestamp::now()) {
                continue;
            }
            let brought = patiently!(self, self.session.ai().bring_schedule(&task).await);
            let is_new = self.note(&task.title, brought)?.unwrap_or_default();
            self.tell(|progress| progress.outcome.tasks += usize::from(is_new));
        }
        Ok(())
    }

    /// What the person has set up for their email. The hub knows all of it again.
    async fn mail(&self, mail: &Several) -> Result<(), Error> {
        self.tell(|progress| progress.now = "Mail".into());
        let copy: MailCopy = serde_json::from_str(&self.of_a_hub(mail.file).await?).map_err(|_| Error::Protocol)?;
        let brought = patiently!(self, self.session.bring_mail(&copy).await)?;
        self.tell(|progress| {
            progress.outcome.mail += brought.new as usize;
            let left_out = brought.left_out.into_iter().map(|LeftOut { what, why }| (capital(&what), why));
            progress.outcome.failed.extend(left_out);
        });
        Ok(())
    }

    /// The posts and notes of this person, the oldest first. The hub knows each of them again.
    async fn posts(&self, posts: &Several) -> Result<(), Error> {
        self.tell(|progress| progress.now = "Posts".into());
        let posts: Vec<Post> = serde_json::from_str(&self.of_a_hub(posts.file).await?).map_err(|_| Error::Protocol)?;
        let here: HashSet<Uuid> = self.here.lock().values().copied().collect();
        for post in posts.into_iter().rev().filter(comes_along) {
            let photos: Vec<Uuid> = post.photos.iter().map(|photo| photo.id).filter(|id| here.contains(id)).collect();
            if photos.is_empty() && post.text.trim().is_empty() {
                continue;
            }
            let name = post.text.lines().next().unwrap_or("Post").to_owned();
            let (id, text, at) = (Some(post.id), post.text, Some(post.at));
            let written = match post.note {
                Some(Note { color, until, .. }) => {
                    if until.is_some_and(|until| until <= Timestamp::now()) {
                        continue;
                    }
                    let stays = until.map_or(NoteStays::UntilRemoved, NoteStays::Until);
                    let new = NewNote { id, text, photos, color: Some(color), stays, at };
                    patiently!(self, self.session.write_note(&new).await)
                }
                None => {
                    // If its group is not here, nobody else gets to see it instead.
                    let new = NewPost { id, text, audience: post.audience, photos, homes: vec![], at };
                    patiently!(self, self.session.write_post(&new).await)
                }
            };
            if self.note(&name, written)?.is_some() {
                self.tell(|progress| progress.outcome.posts += 1);
            }
        }
        Ok(())
    }

    /// Attaches again what was attached. Both have to be here for that. What gets another id here, such as an email that
    /// this hub fetches itself, is not found.
    async fn attachments(&self, all: &Several) -> Result<(), Error> {
        self.tell(|progress| progress.now = "Attachments".into());
        let all: Vec<WithAttachments> =
            serde_json::from_str(&self.of_a_hub(all.file).await?).map_err(|_| Error::Protocol)?;
        let mut missing = 0_u64;
        for WithAttachments { thing, attachments } in all {
            let to = self.goes_by(&Named { source: thing.source, id: thing.id });
            for attachment in attachments {
                let attached = self.attach_again(&to, &attachment.what.itself()).await;
                missing += u64::from(self.note(&thing.title, attached)? == Some(false));
            }
        }
        if missing > 0 {
            let words = format!("{} couldn't be added because the item isn't on this hub", count(missing));
            self.tell(|progress| progress.outcome.failed.push(("Attachments".into(), words)));
        }
        Ok(())
    }

    /// Whether both are here.
    async fn attach_again(&self, to: &[Named], what: &Attachable) -> Result<bool, Error> {
        let what: Vec<Attachable> = match what {
            Attachable::Thing(named) => self.goes_by(named).into_iter().map(Attachable::Thing).collect(),
            Attachable::Web { .. } => vec![what.clone()],
        };
        for to in to {
            for what in &what {
                let add = ChangeAttachments::add([what.clone()]);
                match patiently!(self, self.session.change_attachments(to, &add).await) {
                    Err(error) if error.is_not_found() => {}
                    attached => return attached.map(|_| true),
                }
            }
        }
        Ok(false)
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
            let path = folder.path().join(short_name(&safe_name(entry.name())));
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

/// A text in which some ids have become others.
fn with_ids(text: &str, here: &HashMap<Uuid, Uuid>) -> String {
    static ID: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}").expect("it is tested")
    });
    let ours = |found: &regex::Captures| {
        let id: Option<Uuid> = found[0].parse().ok();
        id.and_then(|id| here.get(&id)).map_or_else(|| found[0].to_owned(), Uuid::to_string)
    };
    ID.replace_all(text, ours).into_owned()
}

/// The text of a page. Its sources are things of the other hub, so only those on the web can come along, as links.
fn with_addresses(page: &WikiPage) -> String {
    static NOTE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r" ?\[\^(\d+)\]").expect("it is tested"));
    let link = |found: &regex::Captures| {
        let source = found[1].parse().ok().and_then(|n: usize| page.sources.get(n.checked_sub(1)?));
        let address = source.and_then(|source| Some((source, source.address.as_ref()?)));
        let words = |title: &str| title.replace(['[', ']', '\n'], " ");
        address.map_or_else(String::new, |(source, address)| match source.title.trim() {
            "" => format!(" (<{address}>)"),
            title => format!(" ([{}](<{address}>))", words(title)),
        })
    };
    let is_footnote = |line: &&str| line.starts_with("[^") && line.contains("]: ");
    let lines = page.text.lines().filter(|line| !is_footnote(line)).map(|line| NOTE.replace_all(line, link));
    lines.collect::<Vec<_>>().join("\n").trim_end().to_owned()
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

/// At most as long as the hub and most systems allow. The ending stays, because it says what kind of file it is.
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
        let long = short_name(&format!("{}.jpg", "\u{e6}".repeat(150)));
        assert!(long.len() <= 200 && long.ends_with("\u{e6}.jpg"));
    }
}
