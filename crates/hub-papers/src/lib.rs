//! Letters, invoices, invitations: whatever says that something has to be remembered.
//!
//! Somebody hands in a photo, a file or an email. The hub reads it ([`letter`], [`form`]), works out which days are
//! meant ([`settle`]) and proposes events and tasks. Nothing is added before the person says yes.
//!
//! A letter comes from outside, and could try to talk the AI into something. So the model that reads it can do nothing
//! but fill in a form, and all that can come out of that is a proposal somebody turns down.
//!
//! Papers are private to whoever handed them in, and so are the originals, until that person shares them.

mod already;
mod form;
mod letter;
mod noticing;
mod pay;
mod routes;
mod settle;
mod store;
mod understand;

pub use letter::{Letter, LetterError, Sheet};
pub use routes::router;
pub use understand::{Ask, Found, Known, Understood, takes_events, understand};

use std::{panic::AssertUnwindSafe, sync::Arc, time::Duration};

use anyhow::anyhow;
use futures::{FutureExt, StreamExt, TryStreamExt, stream::FuturesUnordered};
use hub_ai::{Message, Reply, ToolDefinition};
use hub_calendar::{CalendarError, Calendars, Viewer};
use hub_contacts::{Contacts, ContactsError};
use hub_files::{Files, FilesError};
use hub_home::{Asking, Home, HomeError, PrivateHomes};
use hub_protocol::{
    Audience, ChangeFile, Destination, FileKind, NewFolder,
    calendar::{DeleteEvent, EditEvent, EventDetails, Scope},
    contacts::Is,
    notices::{Thing, ThingKind},
    papers::{Accept, Original, Page, Paper, PaperState, Proposal, ProposalState, Suggested},
    to_dos::{NewTask, Source},
};
use hub_to_dos::{ToDoError, ToDos};
use jiff::{Timestamp, tz::TimeZone};
use tokio::sync::{Mutex, mpsc};
use uuid::Uuid;

use already::Already;
use store::{PaperRow, ProposalRow, Store};

/// Where the originals are, among the files of the person or of everybody.
const FOLDER: &str = "Paperwork";
/// More photos than this are not one letter.
const MOST_FILES: usize = 20;
/// Together, in bytes.
const LARGEST: u64 = 100 << 20;
/// How many letters are read at the same time.
const AT_ONCE: usize = 2;
/// How often reading a letter begins that never comes to an end, because the hub stops.
const MOST_STARTS: i16 = 3;

/// Prepares a private database for papers, so that the AI of its owner knows from the beginning that they exist.
pub async fn furnish(home: Home) -> Result<()> {
    Store::open(home.clone()).await?;
    // What it proposes is said on the paper as well.
    home.leave_out_of_search(&[("papers", &["state", "problem"]), ("paper_proposals", &["*"])]).await?;
    // What comes of a letter is a change of its own, such as the event it is about.
    Ok(home.leave_out_of_changes(&["papers", "paper_proposals"]).await?)
}

#[derive(Debug, thiserror::Error)]
pub enum PapersError {
    #[error("there is no such document")]
    NotFound,
    #[error("{0}")]
    Invalid(String),
    #[error(transparent)]
    Calendar(#[from] CalendarError),
    #[error(transparent)]
    Files(#[from] FilesError),
    #[error(transparent)]
    ToDo(#[from] ToDoError),
    #[error(transparent)]
    Contacts(#[from] ContactsError),
    #[error(transparent)]
    Home(#[from] HomeError),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

pub type Result<T, E = PapersError> = std::result::Result<T, E>;

/// Whose papers to look at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reader {
    pub user: Uuid,
    pub person: Uuid,
}

impl Reader {
    fn viewer(self) -> Viewer {
        Viewer { user: self.user, person: self.person }
    }

    fn asking(self) -> Asking {
        Asking { user: self.user, person: self.person }
    }
}

/// Everything about papers. Cheap to clone.
/// Asks a model once for whoever handed in the letter, because nobody else can see it: instructions, tools and messages.
pub type AskFor = dyn for<'a> Fn(
        Reader,
        &'a str,
        &'a [ToolDefinition],
        &'a [Message],
    ) -> futures::future::BoxFuture<'a, anyhow::Result<Reply>>
    + Send
    + Sync;

#[derive(Clone)]
pub struct Papers(Arc<Inner>);

struct Inner {
    home: Home,
    private: PrivateHomes,
    files: Files,
    calendars: Calendars,
    to_dos: ToDos,
    contacts: Contacts,
    ask: Box<AskFor>,
    jobs: mpsc::UnboundedSender<Job>,
    waiting: Mutex<mpsc::UnboundedReceiver<Job>>,
}

enum Job {
    Read(Reader, Uuid),
    /// Lets everybody open the originals from the events in the calendar of the family.
    Connect(Reader, Uuid),
}

impl Papers {
    pub fn new(
        home: Home,
        private: PrivateHomes,
        files: Files,
        calendars: Calendars,
        to_dos: ToDos,
        contacts: Contacts,
        ask: Box<AskFor>,
    ) -> Self {
        let (jobs, waiting) = mpsc::unbounded_channel();
        let waiting = Mutex::new(waiting);
        Self(Arc::new(Inner { home, private, files, calendars, to_dos, contacts, ask, jobs, waiting }))
    }

    async fn store(&self, reader: Reader) -> Result<Store> {
        Store::open(self.0.private.open(reader.user).await?.home).await
    }

    /// The home knows where it is, and the hub is usually there.
    async fn zone(&self) -> TimeZone {
        let name = self.0.home.time_zone().await.ok().flatten();
        name.and_then(|name| TimeZone::get(&name).ok()).unwrap_or_else(TimeZone::system)
    }

    /// Where an app puts the originals before it hands them in.
    pub async fn place(&self, reader: Reader) -> Result<Destination> {
        self.folder(reader, Audience::Private).await
    }

    async fn folder(&self, reader: Reader, space: Audience) -> Result<Destination> {
        let files = &self.0.files;
        let me = files.viewer(reader.user, reader.person, false).await?;
        let known = files.folders(&me).await?;
        let known = known.into_iter().find(|f| f.space == space && f.parent.is_none() && f.name == FOLDER);
        let parent = match known {
            Some(folder) => folder.id,
            None => {
                files
                    .create_folder(
                        &me,
                        NewFolder { space, parent: None, name: FOLDER.into(), keep_out_of_photos: true },
                    )
                    .await?
                    .id
            }
        };
        Ok(Destination { space, parent: Some(parent) })
    }

    /// Has files that belong together read. Handing in the same ones again only brings the paper to another `place`, with
    /// everything that was decided about it.
    pub async fn hand_in(&self, reader: Reader, files: &[Uuid], place: Option<Thing>) -> Result<Paper> {
        if files.is_empty() || files.len() > MOST_FILES {
            return Err(PapersError::Invalid(format!("A document can have up to {MOST_FILES} files")));
        }
        let me = self.0.files.viewer(reader.user, reader.person, false).await?;
        let mut size = 0;
        let mut title = String::new();
        for id in files {
            let file = self.0.files.file(&me, *id).await?;
            if matches!(file.kind, FileKind::Folder | FileKind::Video) {
                return Err(PapersError::Invalid(format!("{} can't be read", file.name)));
            }
            size += file.size;
            if title.is_empty() {
                title = file.name;
            }
        }
        if size > LARGEST {
            return Err(PapersError::Invalid("These files are too large to read".into()));
        }
        // What is in a letter is what somebody else says.
        self.0.files.come_from_outside(&me, files).await?;
        let store = self.store(reader).await?;
        if let Some(known) = store.made_of(files).await? {
            if let Some(place) = place {
                store.move_to(known, &place).await?;
            }
            let paper = self.paper(reader, known).await?;
            return if matches!(paper.state, PaperState::Failed { .. }) {
                self.read_again(reader, known).await
            } else {
                Ok(paper)
            };
        }
        let id = store.add(&title, files, place.as_ref()).await?;
        self.do_later(Job::Read(reader, id));
        self.paper(reader, id).await
    }

    fn do_later(&self, job: Job) {
        // The receiver lives as long as this does.
        let _ = self.0.jobs.send(job);
    }

    /// Reads what is handed in, for as long as the hub runs. Begins with what was not finished the last time, by
    /// `readers`.
    pub async fn work(self, readers: Vec<Reader>) {
        for reader in readers {
            let unfinished = async { self.store(reader).await?.unfinished().await };
            match unfinished.await {
                Ok(papers) => papers.into_iter().for_each(|paper| self.do_later(Job::Read(reader, paper))),
                Err(error) => tracing::error!("Letters that were not read yet have to wait: {error}"),
            }
        }
        let mut jobs = self.0.waiting.lock().await;
        let mut running = FuturesUnordered::new();
        loop {
            tokio::select! {
                Some(job) = jobs.recv(), if running.len() < AT_ONCE => running.push(self.run(job)),
                Some(()) = running.next() => {}
                else => return,
            }
        }
    }

    async fn run(&self, job: Job) {
        let done = match job {
            Job::Read(reader, paper) => self.read(reader, paper).await,
            Job::Connect(reader, paper) => self.connect(reader, paper).await,
        };
        if let Err(error) = done {
            tracing::error!("A letter could not be taken care of: {error}");
        }
    }

    async fn read(&self, reader: Reader, id: Uuid) -> Result<()> {
        let store = self.store(reader).await?;
        let Some(paper) = store.paper(id).await? else { return Ok(()) };
        // One that takes all of the memory ends the hub, which would begin with it again.
        if store.begin(id).await? > MOST_STARTS {
            return store.fail(id, "The hub stopped each time while it was reading this").await;
        }
        // It would crash again and again if nobody noted that this letter is the reason.
        let understood = AssertUnwindSafe(self.understand(reader, &paper)).catch_unwind().await;
        match understood.unwrap_or_else(|_| Err(anyhow!("reading it crashed"))) {
            Ok(understood) => store.finish(id, &understood).await,
            Err(error) => {
                tracing::warn!("A letter could not be read: {error:#}");
                store.fail(id, &in_words(&error)).await
            }
        }
    }

    async fn understand(&self, reader: Reader, paper: &PaperRow) -> anyhow::Result<Understood> {
        let sheets = self.sheets(reader, paper).await?;
        let zone = self.zone().await;
        let calendars = self.0.calendars.calendars(reader.viewer()).await?;
        let mut organizations = self.0.contacts.all(reader.asking()).await?.contacts;
        organizations.retain(|contact| contact.is == Is::Organization);
        let known = Known {
            today: zone.to_datetime(Timestamp::now()).date(),
            time_zone: zone.iana_name().unwrap_or("UTC").into(),
            people: self.0.home.people().await?.into_iter().map(|person| (person.id, person.name)).collect(),
            calendars: calendars.into_iter().filter(takes_events).collect(),
            lists: self.0.to_dos.lists(reader.asking()).await?,
            organizations,
            is_email: sheets.iter().any(Sheet::is_email),
        };
        let this = self.clone();
        let ask: Box<Ask> =
            Box::new(move |system, tools, messages| Box::pin((this.0.ask)(reader, system, tools, messages)));
        let mut pause = Duration::from_secs(5);
        loop {
            // Opened again for every try, because the pictures are large and trying again is rare.
            let copy =
                sheets.iter().map(|s| Sheet { name: s.name.clone(), mime: s.mime.clone(), bytes: s.bytes.clone() });
            let copy = copy.collect();
            // A file that brings a program to its knees only takes this one task with it.
            let letter = tokio::task::spawn_blocking(move || Letter::open(copy)).await;
            let letter = letter.map_err(|_| LetterError::Damaged(paper.title.clone()))??;
            match understand(&*ask, letter, &known).await {
                Err(error) if is_passing(&error) && pause < Duration::from_secs(60) => {
                    tokio::time::sleep(pause).await;
                    pause *= 3;
                }
                other => return other,
            }
        }
    }

    /// The originals as they are.
    async fn sheets(&self, reader: Reader, paper: &PaperRow) -> anyhow::Result<Vec<Sheet>> {
        let me = self.0.files.viewer(reader.user, reader.person, false).await?;
        let mut sheets = Vec::new();
        for id in &paper.files {
            let file = self.0.files.file(&me, *id).await?;
            let bytes = self.0.files.content(&me, *id, 0..u64::MAX, None).await?;
            let bytes = bytes.try_fold(Vec::new(), async |mut all, piece| {
                all.extend_from_slice(&piece);
                Ok(all)
            });
            sheets.push(Sheet { name: file.name, mime: file.mime, bytes: bytes.await? });
        }
        Ok(sheets)
    }

    /// What a paper looks like, page by page. Nothing if it cannot be opened any more.
    pub async fn pages(&self, reader: Reader, id: Uuid) -> Result<Vec<Page>> {
        let paper = self.store(reader).await?.paper(id).await?.ok_or(PapersError::NotFound)?;
        let pages = async {
            let sheets = self.sheets(reader, &paper).await?;
            anyhow::Ok(tokio::task::spawn_blocking(move || Letter::open(sheets).map(Letter::pages)).await??)
        };
        Ok(pages.await.unwrap_or_else(|error| {
            tracing::warn!("A letter could not be shown: {error:#}");
            vec![]
        }))
    }

    pub async fn papers(&self, reader: Reader) -> Result<Vec<Paper>> {
        let store = self.store(reader).await?;
        let rows = store.papers().await?;
        self.show(reader, &store, rows).await
    }

    /// The newest one that somebody finds in this place, such as a conversation by mail.
    pub async fn at(&self, reader: Reader, place: &Thing) -> Result<Option<Uuid>> {
        self.store(reader).await?.at(place).await
    }

    pub async fn paper(&self, reader: Reader, id: Uuid) -> Result<Paper> {
        let store = self.store(reader).await?;
        let row = store.paper(id).await?.ok_or(PapersError::NotFound)?;
        self.show(reader, &store, vec![row]).await?.pop().ok_or(PapersError::NotFound)
    }

    async fn show(&self, reader: Reader, store: &Store, rows: Vec<PaperRow>) -> Result<Vec<Paper>> {
        let me = self.0.files.viewer(reader.user, reader.person, false).await?;
        let mut proposals = store.proposals(&rows.iter().map(|row| row.id).collect::<Vec<_>>()).await?;
        let Inner { calendars, to_dos, contacts, .. } = &*self.0;
        let already = Already::look(calendars, to_dos, contacts, reader, &proposals, &self.zone().await).await?;
        let added = proposals.iter().filter_map(ProposalRow::task).collect::<Vec<_>>();
        let tasks = self.0.to_dos.tasks(reader.asking(), &added).await?;
        let mut papers = Vec::new();
        for row in rows {
            let mut originals = Vec::new();
            for file in &row.files {
                match self.0.files.file(&me, *file).await {
                    Ok(file) if file.trashed_at.is_none() => {
                        originals.push(Original { file: file.id, name: file.name, mime: file.mime, space: file.space });
                    }
                    Ok(_) | Err(FilesError::NotFound) => {}
                    Err(error) => return Err(error.into()),
                }
            }
            let own = proposals.extract_if(.., |proposal| proposal.paper_id == row.id);
            let own = own.map(|proposal| Proposal {
                id: proposal.id,
                already: already.like(&proposal),
                state: proposal.state(),
                task: proposal.task().and_then(|id| tasks.iter().find(|task| task.id == id).cloned()),
                repeats: repeats(&proposal.what.0),
                what: proposal.what.0,
                quote: proposal.quote,
                doubt: proposal.doubt,
            });
            papers.push(Paper {
                id: row.id,
                state: row.state(),
                written: row.written(),
                added_at: row.added_at(),
                originals,
                proposals: own.collect(),
                title: row.title,
                sender: row.sender,
                summary: row.summary,
                place: row.place.map(|place| place.0),
            });
        }
        Ok(papers)
    }

    /// Reads it once more, such as after the AI was not there.
    pub async fn read_again(&self, reader: Reader, paper: Uuid) -> Result<Paper> {
        if self.store(reader).await?.read_again(paper).await? {
            self.do_later(Job::Read(reader, paper));
        }
        self.paper(reader, paper).await
    }

    /// Adds what somebody said yes to. Those that were added or dismissed before stay as they are.
    pub async fn accept(&self, reader: Reader, paper: Uuid, accepted: Vec<Accept>) -> Result<Paper> {
        let store = self.store(reader).await?;
        let row = store.paper(paper).await?.ok_or(PapersError::NotFound)?;
        // All of them first, so that nobody takes what comes into the calendar now for something that was there before.
        let mut wanted = Vec::new();
        for Accept { proposal, changed } in accepted {
            let known = self.proposal(&store, paper, proposal).await?;
            wanted.push((proposal, changed.unwrap_or(known.what.0)));
        }
        let ids: Vec<_> = wanted.iter().map(|(proposal, _)| *proposal).collect();
        let taken = store.take(&ids).await?;
        let (mut added, mut result) = (Vec::new(), Ok(()));
        for (proposal, what) in wanted.into_iter().filter(|(proposal, _)| taken.contains(proposal)) {
            match self.add(reader, &row, &what).await {
                Ok(thing) => added.push((proposal, what, thing)),
                Err(error) => {
                    result = Err(error);
                    break;
                }
            }
        }
        // Also after a failure, because some may be in the calendar by then.
        store.settle(&taken, &added).await?;
        result?;
        self.paper(reader, paper).await
    }

    async fn proposal(&self, store: &Store, paper: Uuid, id: Uuid) -> Result<ProposalRow> {
        store.proposal(id).await?.filter(|proposal| proposal.paper_id == paper).ok_or(PapersError::NotFound)
    }

    async fn add(&self, reader: Reader, paper: &PaperRow, what: &Suggested) -> Result<Uuid> {
        match what {
            Suggested::Event(details) => {
                let mut details = details.clone();
                self.add_originals(reader, paper, &mut details).await?;
                Ok(self.0.calendars.add_event(reader.viewer(), details, &self.zone().await).await?.id)
            }
            Suggested::Task(task) => self.add_task(reader, paper, task).await,
            Suggested::Contact(contact) => {
                Ok(self.0.contacts.save(reader.asking(), contact.id, contact.clone().into()).await?.id)
            }
        }
    }

    /// Connects an event to the originals that everybody who sees it may open too.
    async fn add_originals(&self, reader: Reader, paper: &PaperRow, details: &mut EventDetails) -> Result<bool> {
        let calendars = self.0.calendars.calendars(reader.viewer()).await?;
        let calendar = calendars.iter().find(|calendar| calendar.id == details.calendar);
        let space = match calendar.map(|calendar| calendar.audience) {
            Some(Audience::Home) => Audience::Home,
            _ => Audience::Private,
        };
        let me = self.0.files.viewer(reader.user, reader.person, false).await?;
        let before = details.about.len();
        for id in &paper.files {
            let file = self.0.files.file(&me, *id).await;
            if file.is_ok_and(|file| file.space == space) && !details.about.contains(id) {
                details.about.push(*id);
            }
        }
        Ok(details.about.len() > before)
    }

    /// The letter stays with the reader, also if everyone at home sees the list.
    async fn add_task(&self, reader: Reader, paper: &PaperRow, task: &NewTask) -> Result<Uuid> {
        let title = if paper.sender.is_empty() { &paper.title } else { &paper.sender };
        let source =
            Source { thing: Thing::new(ThingKind::Paper, paper.id), title: title.clone(), audience: Audience::Private };
        let mut task = NewTask { source: Some(source), ..task.clone() };
        match self.0.to_dos.add(reader.asking(), &task).await {
            // Somebody has deleted this list since. Their own is the one that shows it to nobody else.
            Err(ToDoError::NotFound) if task.list.take().is_some() => {
                Ok(self.0.to_dos.add(reader.asking(), &task).await?)
            }
            added => Ok(added?),
        }
    }

    pub async fn dismiss(&self, reader: Reader, paper: Uuid, proposal: Uuid) -> Result<Paper> {
        let store = self.store(reader).await?;
        self.proposal(&store, paper, proposal).await?;
        store.dismiss(proposal).await?;
        self.paper(reader, paper).await
    }

    /// Removes what was added, or brings back what was dismissed. The proposal waits again.
    pub async fn take_back(&self, reader: Reader, paper: Uuid, proposal: Uuid) -> Result<Paper> {
        let store = self.store(reader).await?;
        let known = self.proposal(&store, paper, proposal).await?;
        if let ProposalState::Added { thing } = known.state() {
            match &known.what.0 {
                Suggested::Event(_) => {
                    let delete = DeleteEvent { scope: Scope::All, original: None, undo: None };
                    match self.0.calendars.delete_event(reader.viewer(), thing, delete, &self.zone().await).await {
                        // Somebody else was faster.
                        Ok(()) | Err(CalendarError::NotFound) => {}
                        Err(error) => return Err(error.into()),
                    }
                }
                Suggested::Task(_) => drop(self.0.to_dos.take_back(reader.asking(), thing).await?),
                Suggested::Contact(_) => match self.0.contacts.remove(reader.asking(), thing).await {
                    Ok(()) | Err(ContactsError::NotFound) => {}
                    Err(error) => return Err(error.into()),
                },
            }
        }
        store.set_waiting(proposal).await?;
        self.paper(reader, paper).await
    }

    /// Lets everybody at home open the originals, also from the events in the family's calendars.
    pub async fn share(&self, reader: Reader, paper: Uuid) -> Result<Paper> {
        let row = self.store(reader).await?.paper(paper).await?.ok_or(PapersError::NotFound)?;
        let to = self.folder(reader, Audience::Home).await?;
        let me = self.0.files.viewer(reader.user, reader.person, false).await?;
        for id in &row.files {
            match self.0.files.file(&me, *id).await {
                Ok(file) if file.space == Audience::Private => {
                    self.0.files.change(&me, *id, ChangeFile { move_to: Some(to), ..Default::default() }).await?;
                }
                Ok(_) | Err(FilesError::NotFound) => {}
                Err(error) => return Err(error.into()),
            }
        }
        self.do_later(Job::Connect(reader, paper));
        self.paper(reader, paper).await
    }

    async fn connect(&self, reader: Reader, paper: Uuid) -> Result<()> {
        let store = self.store(reader).await?;
        let Some(row) = store.paper(paper).await? else { return Ok(()) };
        // An event can only be connected to a file that the home database knows, and it hears of files a little later.
        for _ in 0..40 {
            let known: i64 = sqlx::query_scalar("select count(*) from entities where id = any($1)")
                .bind(&row.files)
                .fetch_one(&mut *self.0.home.connection().await?)
                .await?;
            if known >= row.files.len() as i64 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        for proposal in store.proposals(&[paper]).await? {
            let (ProposalState::Added { thing }, Suggested::Event(_)) = (proposal.state(), &proposal.what.0) else {
                continue;
            };
            let event = match self.0.calendars.event(reader.viewer(), thing).await {
                Ok(event) => event,
                Err(CalendarError::NotFound) => continue,
                Err(error) => return Err(error.into()),
            };
            let mut details = event.details;
            if self.add_originals(reader, &row, &mut details).await? {
                let edit = EditEvent { version: event.version, scope: Scope::All, original: None, undo: None, details };
                self.0.calendars.change_event(reader.viewer(), thing, edit, &self.zone().await).await?;
            }
        }
        Ok(())
    }

    /// Deletes a paper and puts its originals in the trash, unless they are kept somewhere else or shared. What was added
    /// because of it stays. All of that is one change, and undoing it restores the paper.
    pub async fn delete(&self, reader: Reader, paper: Uuid) -> Result<()> {
        let store = self.store(reader).await?;
        let row = store.paper(paper).await?.ok_or(PapersError::NotFound)?;
        let place = self.place(reader).await?;
        let me = self.0.files.viewer(reader.user, reader.person, false).await?;
        for id in &row.files {
            match self.0.files.file(&me, *id).await {
                Ok(file) if file.space == place.space && file.parent == place.parent => {
                    self.0.files.move_to_trash_with_it(&me, *id).await?;
                }
                Ok(_) | Err(FilesError::NotFound) => {}
                Err(error) => return Err(error.into()),
            }
        }
        store.delete(paper).await?;
        Ok(self.0.to_dos.lose_source(reader.asking(), &Thing::new(ThingKind::Paper, paper)).await?)
    }
}

/// Whether trying again in a moment could help.
fn is_passing(error: &anyhow::Error) -> bool {
    matches!(error.downcast_ref(), Some(hub_ai::Error::Unavailable { .. } | hub_ai::Error::Unreachable(_)))
}

/// What to tell people. The rest is in the log.
fn repeats(what: &Suggested) -> Option<String> {
    let Suggested::Event(details) = what else { return None };
    Some(hub_dates::describe(&details.when, details.repeat.as_ref()?))
}

fn in_words(error: &anyhow::Error) -> String {
    if let Some(error) = error.downcast_ref::<LetterError>() {
        return error.to_string();
    }
    match error.downcast_ref::<hub_ai::Error>() {
        Some(hub_ai::Error::Unavailable { .. } | hub_ai::Error::Unreachable(_)) => {
            "The AI isn't available right now".into()
        }
        Some(hub_ai::Error::NoCredit(_)) => "The account with the AI provider is out of credit".into(),
        Some(hub_ai::Error::TooLong) => "This is too long for the AI".into(),
        Some(hub_ai::Error::NotAllowed(_)) => "The AI provider rejected the hub's API key".into(),
        Some(hub_ai::Error::LimitReached) => "This month's AI budget is used up".into(),
        Some(hub_ai::Error::Rejected(_)) => "The AI couldn't read this. Its model may not support images".into(),
        None if error.is::<FilesError>() => "The file no longer exists".into(),
        None if error.is::<CalendarError>() || error.is::<sqlx::Error>() || error.is::<HomeError>() => {
            "Something went wrong in the hub".into()
        }
        None => error.to_string(),
    }
}
