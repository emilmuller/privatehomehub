//! The mailboxes that people have elsewhere, such as at Gmail.
//!
//! The hub keeps a copy of all mail at home, in a database for each person ([`store`]). For every mailbox one task
//! stays connected to its service ([`work`]), takes over what is new and tells it what somebody did here ([`sync`]).
//! Mails are taken apart when they come ([`content`], [`text`]), sorted by the AI ([`sort`]), and written here
//! ([`write`]). [`server`] has the languages of the services: IMAP and SMTP.
//!
//! A mailbox is private to its owner. Nothing in this crate takes a mail from somebody by its id alone: everything
//! begins with a [`Reader`], and only their database is opened. The AI reads it through the same door ([`Mail::open`]),
//! unless the person has closed a mailbox to it ([`MailboxRow::allow`]). The search of the hub ([`finding`]) keeps mail on
//! the shelf of its owner, and the overview of their day ([`noticing`]) is theirs as well.
//!
//! Whatever happens to a conversation is written down with who did it and why ([`history`]), so that nobody has to guess.
//!
//! What a mail says comes from outside and could try to talk the AI into something. So the models that look at mails by
//! themselves can do nothing but fill in a form.

mod account;
mod activity;
mod asked;
mod awaiting;
mod care;
mod codes;
mod content;
mod deleted;
mod digest;
mod doubts;
mod drafts;
mod earlier;
mod finding;
mod handing;
mod history;
mod invitations;
mod inviting;
mod journal;
mod logos;
mod looks;
mod moving;
mod noticing;
mod original;
mod page;
mod pictures;
mod routes;
mod rules;
mod server;
mod sort;
mod store;
mod sync;
mod text;
mod to_dos;
mod topics;
mod typed;
mod who;
mod work;
mod write;

pub use handing::{Handed, Handler};
pub use routes::router;

use std::{
    collections::{HashMap, VecDeque},
    sync::Arc,
    time::Duration,
};

use anyhow::Context as _;
use bytes::Bytes;
use futures::{StreamExt, TryStreamExt};
use hub_accounts::{Account, Accounts};
use hub_ai::{Message, Reply, ToolDefinition};
use hub_calendar::{CalendarError, Calendars};
use hub_contacts::{Contacts, ContactsError};
use hub_files::{Files, FilesError, Viewer};
use hub_home::{Asking, Home, HomeError, Journal};
use hub_index::{Audience, Index};
use hub_internet::Internet;
use hub_live::{Live, To};
use hub_logos::Logos;
use hub_papers::{Papers, PapersError};
use hub_postgres::{AccountDatabases, PerAccount};
use hub_protocol::{
    Destination, Era, Keep, Kept,
    ai::{AiChoice, Schedule},
    mail::{
        AboutAddress, Away, Change, ChangeThreads, Counts, Did, Erase, Erased, FindThreads, MAIL, MailFile, Mailbox,
        MailboxDetails, MailboxState, Party, Rule, Thread, Threads, is_address,
    },
    notices::{Thing, ThingKind},
    papers::Paper,
};
use hub_to_dos::{ToDoError, ToDos};
use jiff::Timestamp;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use tokio::sync::{OnceCell, Semaphore, mpsc};
use uuid::Uuid;

use asked::Asked;
use content::Stop;
use history::By;
use server::{IMAP_PORT, Leads, Lines, SMTP_PORT, Server, Servers, Trouble};
use store::{MailRow, MailboxRow, Store};
use sync::{Stopped, Visit};
use work::{Job, Worker};

/// The part of the hub this is, for [`Account::used_for`].
const PART: &str = "mail";
/// What the database of each person is for.
const PURPOSE: &str = "mail";
/// How many whole mails are remembered, for somebody who opens one file after the other.
const RAWS: usize = 4;
/// How many mails of an old conversation are read again when somebody opens it.
const READ_AGAIN: i64 = 5;

/// What a model is asked for, in words for people.
#[derive(Debug, Clone, Copy)]
pub struct Purpose {
    /// Such as `Sorted new mail`.
    pub title: &'static str,
    /// Why the hub does it, unless that is plain.
    pub reason: Option<&'static str>,
}

impl Purpose {
    /// The key of its line in Activity.
    pub fn key(&self) -> String {
        line_of(self.title)
    }
}

/// The key of the line in Activity for what a model is asked for.
fn line_of(title: &str) -> String {
    format!("mail: {title}")
}

/// What a model said.
pub struct Answered {
    pub reply: Reply,
    /// What it was asked for, as [`Purpose::title`] says.
    pub purpose: &'static str,
    /// The one that answered.
    pub by: AiChoice,
    /// Where people can read what exactly it was asked.
    pub request: Uuid,
}

impl AsRef<Reply> for Answered {
    fn as_ref(&self) -> &Reply {
        &self.reply
    }
}

/// Asks a model once, for the account whose mail it is about, with instructions, tools and messages.
pub type Ask = dyn for<'a> Fn(
        Uuid,
        Purpose,
        &'a str,
        &'a [ToolDefinition],
        &'a [Message],
    ) -> futures::future::BoxFuture<'a, anyhow::Result<Answered>>
    + Send
    + Sync;

#[derive(Debug, thiserror::Error)]
pub enum MailError {
    #[error("there is no such message")]
    NotFound,
    /// In words for the person.
    #[error("{0}")]
    Invalid(String),
    /// The assistant does not get to see the mailbox with this address.
    #[error("the assistant has no access to {address}")]
    NotAllowed { address: String },
    /// The service is the reason, in words for the person.
    #[error("{0}")]
    Service(String),
    #[error(transparent)]
    Accounts(#[from] hub_accounts::Error),
    #[error(transparent)]
    Files(#[from] FilesError),
    #[error(transparent)]
    Papers(#[from] PapersError),
    #[error(transparent)]
    Contacts(#[from] ContactsError),
    #[error(transparent)]
    Calendar(#[from] CalendarError),
    #[error(transparent)]
    Home(#[from] HomeError),
    #[error(transparent)]
    ToDo(#[from] ToDoError),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

impl From<Trouble> for MailError {
    fn from(trouble: Trouble) -> Self {
        Self::Service(trouble.to_string())
    }
}

impl From<Stopped> for MailError {
    fn from(stopped: Stopped) -> Self {
        match stopped {
            Stopped::There(trouble) => trouble.into(),
            Stopped::Here(error) => error,
        }
    }
}

/// Asks about a task of somebody, by their id and that of the task.
pub type AskTask =
    dyn Fn(Uuid, Uuid) -> futures::future::BoxFuture<'static, anyhow::Result<Option<Schedule>>> + Send + Sync;

/// Asks who has an account.
pub type AskPerson = dyn Fn(Uuid) -> futures::future::BoxFuture<'static, anyhow::Result<Uuid>> + Send + Sync;

pub type Result<T, E = MailError> = std::result::Result<T, E>;

fn invalid<T>(why: impl Into<String>) -> Result<T> {
    Err(MailError::Invalid(why.into()))
}

/// Whose mail to look at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reader {
    pub user: Uuid,
    pub person: Uuid,
    /// The assistant looks for them, and gets as far as they allow.
    pub is_assistant: bool,
}

/// What the hub needs to have mail.
pub struct Setup {
    pub era: Era,
    pub databases: AccountDatabases,
    pub accounts: Accounts,
    pub internet: Internet,
    /// Finds what companies look like.
    pub logos: Logos,
    pub home: Home,
    pub files: Files,
    pub papers: Papers,
    pub calendars: Calendars,
    pub index: Index,
    pub live: Live,
    /// What the hub did with mail by itself goes in here, for the person whose mail it is.
    pub journal: Journal,
    /// Whoever writes to somebody may have their address there.
    pub contacts: Contacts,
    /// Whatever there is to do because of a mail goes there.
    pub to_dos: ToDos,
    /// Whether there is a model that writes and sorts.
    pub has_ai: Box<dyn Fn() -> bool + Send + Sync>,
    /// A small model is enough to sort mail.
    pub sorter: Box<Ask>,
    pub writer: Box<Ask>,
    /// None if the task is gone.
    pub tasks: Box<AskTask>,
    /// Who has an account, for their calendar.
    pub person: Box<AskPerson>,
    /// Whoever takes care of new mail, where people want that.
    pub handler: Box<dyn Handler>,
    /// Only to try things out: `host:port/host:port` of servers on this computer that have the mail of made-up addresses,
    /// such as `me@post.example`.
    pub pretend: Option<String>,
}

/// Everything about mail. Cheap to clone.
#[derive(Clone)]
pub struct Mail(Arc<Inner>);

struct Inner {
    setup: Setup,
    lines: Lines,
    stores: PerAccount<Store>,
    workers: Mutex<HashMap<Uuid, Worker>>,
    jobs: mpsc::UnboundedSender<Job>,
    waiting: tokio::sync::Mutex<mpsc::UnboundedReceiver<Job>>,
    unsorted: mpsc::UnboundedSender<Uuid>,
    to_sort: tokio::sync::Mutex<mpsc::UnboundedReceiver<Uuid>>,
    /// Whose mail has changed, for [`to_dos`].
    agreeing: mpsc::UnboundedSender<Uuid>,
    to_agree: tokio::sync::Mutex<mpsc::UnboundedReceiver<Uuid>>,
    raws: Mutex<VecDeque<(Uuid, Arc<OnceCell<Arc<Vec<u8>>>>)>>,
    /// Whoever draws what a file looks like. Only a few at once, because that takes a lot of memory.
    drawing: Semaphore,
    looking_for_logos: tokio::sync::Mutex<()>,
}

/// What the safe says about an account that has mail.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Use {
    servers: Option<Servers>,
}

/// Where to send mail from this account and get it, if it has any.
fn servers_of(account: &Account) -> Option<Servers> {
    account.used_for::<Use>(PART).servers
}

impl Mail {
    /// Has a model write something down about mail, in a form of the hub. Without one nothing is written down, instead of
    /// asking for it again and again.
    async fn fill_in<T: DeserializeOwned + Default>(
        &self,
        user: Uuid,
        purpose: Purpose,
        (system, form): (&str, ToolDefinition),
        facts: String,
        check: impl FnMut(&T) -> Option<String>,
    ) -> anyhow::Result<(T, Answered)> {
        let (sorter, tools) = (&self.0.setup.sorter, std::slice::from_ref(&form));
        let ask = |messages: Arc<Vec<Message>>| async move { sorter(user, purpose, system, tools, &messages).await };
        let mut filled = hub_ai::fill_in(&form, vec![Message::user(facts)], ask, check).await?;
        let written = filled.form.unwrap_or_else(|why| {
            tracing::warn!("Nothing about mail was written down with {}: {why}", form.name);
            T::default()
        });
        Ok((written, filled.answers.pop().context("nobody answered")?))
    }

    pub fn new(setup: Setup) -> anyhow::Result<Self> {
        let pretend = setup.pretend.as_deref().and_then(|both| both.split_once('/')).and_then(|(has, sends)| {
            let (has, sends) = (Server::read(has, IMAP_PORT)?, Server::read(sends, SMTP_PORT)?);
            Some(Servers { has, sends, login: None })
        });
        let lines = Lines::new(pretend)?;
        let (jobs, waiting) = mpsc::unbounded_channel();
        let (unsorted, to_sort) = mpsc::unbounded_channel();
        let (agreeing, to_agree) = mpsc::unbounded_channel();
        Ok(Self(Arc::new(Inner {
            stores: setup.databases.each(PURPOSE),
            setup,
            lines,
            workers: Default::default(),
            jobs,
            waiting: waiting.into(),
            unsorted,
            to_sort: to_sort.into(),
            agreeing,
            to_agree: to_agree.into(),
            raws: Default::default(),
            drawing: Semaphore::new(2),
            looking_for_logos: Default::default(),
        })))
    }

    fn accounts(&self) -> &Accounts {
        &self.0.setup.accounts
    }

    /// The database of a person, for what the hub does itself. Everybody else's stays closed.
    async fn store(&self, user: Uuid) -> Result<Store> {
        self.0.stores.open(user, async |database| Store::open(database.pool()).await).await
    }

    /// The mail that this reader gets to see.
    async fn open(&self, reader: Reader) -> Result<Store> {
        let store = self.store(reader.user).await?;
        if reader.is_assistant { store.for_the_assistant().await } else { Ok(store) }
    }

    /// Stops the assistant in mailboxes that are closed to it. Its person can do everything themselves.
    async fn allow(&self, reader: Reader, store: &Store, mailboxes: &[Uuid]) -> Result<()> {
        if reader.is_assistant {
            for id in mailboxes {
                store.mailbox(*id).await?.allow()?;
            }
        }
        Ok(())
    }

    fn tell(&self, user: Uuid, topic: &str) {
        if topic == MAIL {
            self.tell_index(user);
            self.agree_soon(user);
        }
        self.0.setup.live.tell(To::User(user), topic);
    }

    /// The accounts of a person that have mail.
    fn accounts_of(&self, user: Uuid) -> Result<Vec<Account>> {
        let mut accounts = self.accounts().of(user)?;
        accounts.retain(|account| servers_of(account).is_some());
        Ok(accounts)
    }

    /// Whether a person has a mailbox here.
    pub fn is_used_by(&self, user: Uuid) -> bool {
        is_used_by(self.accounts(), user)
    }

    // Mailboxes

    pub async fn mailboxes(&self, reader: Reader) -> Result<Vec<Mailbox>> {
        let accounts = self.accounts_of(reader.user)?;
        if accounts.is_empty() {
            return Ok(vec![]);
        }
        // The assistant hears of those that are closed to it as well, so that it can say why it finds nothing.
        let store = self.store(reader.user).await?;
        let mut mailboxes = vec![];
        for row in store.mailboxes().await? {
            // Without the account it is about to go.
            let Some(account) = accounts.iter().find(|account| account.id == row.id) else { continue };
            let state = self.0.workers.lock().get(&row.id).map(Worker::state);
            let is_closed = reader.is_assistant && !row.assistant;
            mailboxes.push(Mailbox {
                id: row.id,
                service: self.accounts().service_with(account),
                address: row.address,
                details: MailboxDetails {
                    name: row.name,
                    signature: row.signature,
                    assistant: row.assistant,
                    loads_pictures: row.loads_pictures,
                    syncs_drafts: row.syncs_drafts,
                    follows_up: row.follows_up,
                },
                away: row.away.map(|away| away.0),
                state: state.unwrap_or(MailboxState::Fetching { done: 0, all: 0 }),
                folders: if is_closed { vec![] } else { store.show_folders(row.id).await? },
            });
        }
        Ok(mailboxes)
    }

    pub async fn mailbox(&self, reader: Reader, id: Uuid) -> Result<Mailbox> {
        self.mailboxes(reader).await?.into_iter().find(|mailbox| mailbox.id == id).ok_or(MailError::NotFound)
    }

    /// Whether the assistant gets to see it is up to the person. When it changes this for them, they say yes first
    /// (`mail.settings` in the deeds of `hub-agent`).
    pub async fn change_mailbox(&self, reader: Reader, id: Uuid, details: &MailboxDetails) -> Result<Mailbox> {
        let store = self.store(reader.user).await?;
        let before = store.mailbox(id).await?;
        store.change_mailbox(id, details).await?;
        if before.assistant != details.assistant {
            self.0.setup.index.look_again(finding::SOURCE, Audience::Own(reader.user));
        }
        self.sort_soon(reader.user);
        self.tell(reader.user, MAIL);
        self.drafts_changed(reader.user);
        self.mailbox(reader, id).await
    }

    /// Turns automatic replies on or off. They go out in the name of the person, so the assistant needs to be allowed that.
    pub async fn set_away(&self, reader: Reader, id: Uuid, away: Option<&Away>) -> Result<Mailbox> {
        if away.is_some_and(|away| away.text.trim().is_empty()) {
            return invalid("Enter a text for the automatic reply");
        }
        let store = self.open(reader).await?;
        self.allow(reader, &store, &[id]).await?;
        store.set_away(id, away).await?;
        self.tell(reader.user, MAIL);
        self.mailbox(reader, id).await
    }

    // Conversations

    pub async fn counts(&self, reader: Reader) -> Result<Counts> {
        if !self.is_used_by(reader.user) {
            return Ok(Counts::default());
        }
        self.open(reader).await?.counts().await
    }

    pub async fn find(&self, reader: Reader, find: &FindThreads) -> Result<Threads> {
        if !self.is_used_by(reader.user) {
            return Ok(Threads { threads: vec![], has_more: false });
        }
        let store = self.open(reader).await?;
        let mut asked = Asked::of(&find.words, Timestamp::now(), &self.zone().await);
        let who = self.who(reader).await;
        who.look_up(&mut asked, find.person);
        let mut found = store.find(find, &asked).await?;
        who.in_lines(&mut found.threads);
        Ok(found)
    }

    pub async fn thread(&self, reader: Reader, id: Uuid) -> Result<Thread> {
        let store = self.open(reader).await?;
        let mut thread = store.thread(id).await?;
        thread.replies =
            self.ideas(reader, &store, &[thread.line.id]).await?.remove(&thread.line.id).unwrap_or_default();
        let is_open = store.mailbox(thread.line.mailbox).await?.assistant;
        thread.replies.extend(awaiting::follow_up(&thread.line, is_open));
        let mails: Vec<Uuid> = thread.mails.iter().map(|mail| mail.id).collect();
        let mut invitations = self.invitations(reader, &store, &mails).await?;
        let mut answers = self.guest_answers(&store, &mails).await?;
        for mail in &mut thread.mails {
            mail.invitation = invitations.remove(&mail.id).map(Box::new);
            mail.guest_answer = answers.remove(&mail.id).map(Box::new);
        }
        self.who(reader).await.in_thread(&mut thread);
        if reader.is_assistant {
            store.note_opened(thread.line.id).await?;
        }
        let old = store.outdated_in(thread.line.id, READ_AGAIN).await?;
        if !old.is_empty() {
            let mail = self.clone();
            tokio::spawn(async move {
                if let Err(error) = mail.read_again(reader, old).await {
                    tracing::info!("An old email could not be read again: {error}");
                }
            });
        }
        Ok(thread)
    }

    /// Takes over what the hub sees in old mails now. It did not see as much when they came.
    async fn read_again(&self, reader: Reader, mails: Vec<Uuid>) -> Result<()> {
        let store = self.open(reader).await?;
        let mut is_other = false;
        for mail in mails {
            let raw = self.raw(reader, mail).await?;
            let content = tokio::task::spawn_blocking(move || content::read(&raw)).await.ok().flatten();
            is_other |= store.read_again(mail, content).await?;
        }
        if is_other {
            self.tell(reader.user, MAIL);
        }
        Ok(())
    }

    pub async fn change(&self, reader: Reader, change: &ChangeThreads) -> Result<()> {
        if reader.is_assistant && matches!(change.change, Change::Vouch(_)) {
            return invalid("Only the user can say that an email is safe");
        }
        let store = self.open(reader).await?;
        let threads = store.threads_of(&change.threads).await?;
        // Asked before, because an empty conversation has no mailbox.
        let mailboxes = store.mailboxes_of(&threads).await?;
        self.allow(reader, &store, &mailboxes).await?;
        if let Change::Snooze(Some(until)) = change.change
            && until <= Timestamp::now()
        {
            return invalid("This time has passed");
        }
        match change.change {
            Change::Read(on) => {
                let marked = store.mark_read(&change.threads, on, &reader.into()).await?;
                if reader.is_assistant && on {
                    self.has_read_for_them(reader.user, marked).await;
                }
                if !on {
                    self.unread_again(reader.user, &store).await;
                }
            }
            change => store.change(&threads, &[change], &reader.into()).await?,
        }
        // A reminder can be over already, if somebody takes back that they have dealt with it.
        if let Change::Snooze(Some(until)) | Change::Remind(Some(until)) = change.change {
            self.wake_at(reader.user, until);
        }
        if matches!(change.change, Change::Vouch(true)) {
            // Now there may be something to do about it.
            self.sort_soon(reader.user);
        }
        self.wake(&mailboxes);
        self.tell(reader.user, MAIL);
        self.notices_changed(reader.user);
        Ok(())
    }

    /// Deletes what is in the trash or among the spam for good. That the assistant asks its person before is up to its
    /// tool.
    pub async fn erase(&self, reader: Reader, erase: &Erase) -> Result<Erased> {
        let store = self.open(reader).await?;
        let mailboxes = store.mailboxes_to_erase(erase).await?;
        self.allow(reader, &store, &mailboxes).await?;
        let mails = store.erase(erase).await?;
        self.wake(&mailboxes);
        self.tell(reader.user, MAIL);
        self.notices_changed(reader.user);
        Ok(Erased { mails })
    }

    /// Whom somebody may mean who has begun to write this: their contacts first, then those they had mail with.
    pub async fn people(&self, reader: Reader, beginning: &str) -> Result<Vec<Party>> {
        const MOST: usize = 8;
        if beginning.trim().is_empty() || !self.is_used_by(reader.user) {
            return Ok(vec![]);
        }
        let asking = Asking { user: reader.user, person: reader.person };
        let contacts = self.0.setup.contacts.emails(asking, beginning).await?;
        // What the person calls them stays here. The mail only says the name that they use themselves.
        let mut found: Vec<Party> = contacts.into_iter().map(|address| Party::new("", address)).collect();
        // Those that they write to stay in sight, whatever is in the contacts.
        found.truncate(MOST - 3);
        for other in self.open(reader).await?.people(beginning).await? {
            match found.iter_mut().find(|party| party.address.eq_ignore_ascii_case(&other.address)) {
                Some(party) => party.name = other.name,
                None => found.push(other),
            }
        }
        found.truncate(MOST);
        self.who(reader).await.introduce(&mut found);
        self.store(reader.user).await?.logos().await?.show_all(&mut found);
        Ok(found)
    }

    /// What the hub knows about an address. `name` is what a mail from there says.
    pub async fn about(&self, reader: Reader, address: &str, name: &str) -> Result<AboutAddress> {
        let store = self.open(reader).await?;
        let mut about = store.between(address).await?;
        let blocks = |rule: &Rule| {
            let details = &rule.details;
            details.is_on
                && details.mailbox.is_none()
                && details.blocks().is_some_and(|from| from.iter().any(|one| one.eq_ignore_ascii_case(address)))
        };
        about.blocked_by = store.rules().await?.iter().find(|rule| blocks(rule)).map(|rule| rule.id);
        let who = self.who(reader).await;
        about.known = who.of(address);
        if about.known.is_none() {
            about.may_be = who.named(name);
        }
        let mut party = Party::new(name, address);
        store.logos().await?.show(&mut party, true);
        if let Some(logo) = party.picture {
            about.logo_from = store.site_of_logo(logo).await?;
        }
        Ok(about)
    }

    /// Looks for new mail right away, whatever went wrong before.
    pub fn look_now(&self, reader: Reader) -> Result<()> {
        for account in self.accounts_of(reader.user)? {
            self.start_over(reader.user, account.id);
        }
        Ok(())
    }

    // Whole mails

    /// A mail as it was sent. The hub does not keep these, because the files in them take a lot of room.
    async fn raw(&self, reader: Reader, id: Uuid) -> Result<Arc<Vec<u8>>> {
        // The database of the reader is asked first, so nobody gets something that others looked at before.
        let store = self.open(reader).await?;
        let mail = store.mail(id).await?;
        Ok(self.whole(reader.user, &store, &mail).await?)
    }

    /// The same for a mail that somebody may see. Whoever asks for it while it is on its way waits for the same one.
    pub(crate) async fn whole(&self, user: Uuid, store: &Store, mail: &MailRow) -> Result<Arc<Vec<u8>>, Stopped> {
        let place = {
            let mut raws = self.0.raws.lock();
            match raws.iter().find(|(known, _)| *known == mail.id) {
                Some((_, place)) => place.clone(),
                None => {
                    let place = Arc::new(OnceCell::new());
                    raws.push_front((mail.id, place.clone()));
                    raws.truncate(RAWS);
                    place
                }
            }
        };
        let get = async || {
            let places = store.whereabouts(mail.id).await?;
            let mailbox = store.mailbox(mail.mailbox).await?;
            let mut visit = self.visit(user, store.clone(), mailbox).await?;
            let raw = visit.raw(&places, &mail.message_id).await?;
            let _ = tokio::time::timeout(Duration::from_secs(2), visit.room.logout()).await;
            let raw = raw.ok_or_else(|| MailError::Service("This message is no longer on the server".into()))?;
            Ok::<_, Stopped>(Arc::new(raw))
        };
        place.get_or_try_init(get).await.cloned()
    }

    /// Goes to the service of a mailbox.
    async fn visit(&self, user: Uuid, store: Store, mailbox: MailboxRow) -> Result<Visit, Stopped> {
        let mut has_tried = false;
        loop {
            let account = self.accounts().get(user, mailbox.id).map_err(MailError::from)?;
            let servers = servers_of(&account).ok_or(MailError::NotFound)?;
            let proof = self.accounts().proof(&account).await.map_err(Trouble::from)?;
            match self.0.lines.enter(&servers, &mailbox.address, &proof).await {
                Ok(room) => return Visit::begin(room, store, mailbox).await,
                // The next key may still work.
                Err(Trouble::Wrong | Trouble::SignIn(_))
                    if !has_tried && self.accounts().was_refused(&account).map_err(MailError::from)? =>
                {
                    has_tried = true;
                }
                Err(trouble) => return Err(trouble.into()),
            }
        }
    }

    /// What came with a mail.
    pub async fn files(&self, reader: Reader, mail: Uuid) -> Result<Vec<MailFile>> {
        Ok(self.open(reader).await?.mail(mail).await?.files.0)
    }

    pub async fn file(&self, reader: Reader, mail: Uuid, index: u32) -> Result<(MailFile, Vec<u8>)> {
        let row = self.open(reader).await?.mail(mail).await?;
        let wanted = row.files.0.into_iter().find(|file| file.index == index).ok_or(MailError::NotFound)?;
        let raw = self.raw(reader, mail).await?;
        let found = tokio::task::spawn_blocking(move || content::file(&raw, index, &wanted.name)).await;
        found.ok().flatten().ok_or(MailError::NotFound)
    }

    /// Keeps something among the files of the person.
    pub async fn keep_file(&self, reader: Reader, mail: Uuid, index: u32, keep: Keep) -> Result<Kept> {
        let (file, content) = self.file(reader, mail, index).await?;
        let is_mine = self.open(reader).await?.mail(mail).await?.is_mine;
        if keep.unsorted {
            let me = self.keeper(reader, is_mine).await?;
            return Ok(self.0.setup.files.keep_at(&me, keep.to, file.name, file.mime, content).await?);
        }
        let file = self.keep(reader, file.name, file.mime, content, keep.to, is_mine).await?;
        Ok(Kept { file, was_there: false })
    }

    /// Whoever keeps something of a mail that somebody else may have written.
    async fn keeper(&self, reader: Reader, is_mine: bool) -> Result<Viewer> {
        let me = self.0.setup.files.viewer(reader.user, reader.person, false).await?;
        Ok(if is_mine { me } else { me.handing_on() })
    }

    async fn keep(
        &self,
        reader: Reader,
        name: String,
        mime: String,
        content: Vec<u8>,
        to: Destination,
        is_mine: bool,
    ) -> Result<hub_protocol::File> {
        let me = self.keeper(reader, is_mine).await?;
        Ok(self.0.setup.files.add(&me, to, name, mime, content).await?)
    }

    /// The content of a file of the hub.
    async fn hub_file(&self, reader: Reader, id: Uuid) -> Result<(String, String, Vec<u8>)> {
        let files = &self.0.setup.files;
        let me = files.viewer(reader.user, reader.person, false).await?;
        let file = files.file(&me, id).await?;
        if file.size > hub_protocol::mail::LARGEST_MAIL {
            return invalid(format!("{} is too large to send by email", file.name));
        }
        let pieces = files.content(&me, id, 0..u64::MAX, None).await?;
        let content =
            pieces.map(|piece| piece.map_err(FilesError::from)).try_fold(Vec::new(), async |mut all, piece| {
                all.extend_from_slice(&piece);
                Ok(all)
            });
        Ok((file.name, file.mime, content.await?))
    }

    // Useful things

    /// Has the hub look for dates, bills and chores in the newest mail of a conversation. What it finds waits with the
    /// other paperwork until the person says yes.
    pub async fn remember(&self, reader: Reader, thread: Uuid) -> Result<Paper> {
        let store = self.open(reader).await?;
        let mails = store.mails_of(thread).await?;
        let mail = mails.iter().rev().find(|mail| !mail.is_mine).or(mails.last()).ok_or(MailError::NotFound)?;
        // Whoever presses the button, the AI reads it.
        store.mailbox(mail.mailbox).await?.allow()?;
        let raw = self.raw(reader, mail.id).await?;
        let papers = &self.0.setup.papers;
        let to = papers.place(reader_of_papers(reader)).await?;
        let name: String = mail
            .subject
            .chars()
            .map(|c| if c.is_control() || "/\\:*?\"<>|".contains(c) { ' ' } else { c })
            .take(100)
            .collect();
        let name = if name.trim().is_empty() { "Mail" } else { name.trim() };
        let file =
            self.keep(reader, format!("{name}.eml"), "message/rfc822".into(), raw.to_vec(), to, mail.is_mine).await?;
        let paper =
            papers.hand_in(reader_of_papers(reader), &[file.id], Some(Thing::new(ThingKind::Mail, thread))).await?;
        store.remembered(thread).await?;
        store.note(&[thread], &By::sorter_for(reader).did(vec![Did::Remembered])).await?;
        self.tell(reader.user, MAIL);
        Ok(paper)
    }

    /// Tells whoever sends this to stop.
    pub async fn unsubscribe(&self, reader: Reader, thread: Uuid) -> Result<()> {
        let store = self.open(reader).await?;
        let mails = store.mails_of(thread).await?;
        let found = mails.iter().rev().find_map(|mail| Some((mail, mail.unsubscribe.as_ref()?)));
        let (mail, stop) = found.ok_or(MailError::NotFound)?;
        // It goes out in the name of the person.
        self.allow(reader, &store, &[mail.mailbox]).await?;
        match &stop.0 {
            Stop::Ask(address) => {
                let headers = [("content-type", "application/x-www-form-urlencoded")];
                let request = hub_internet::Request {
                    method: hub_internet::Method::POST,
                    address,
                    headers: headers
                        .into_iter()
                        .map(|(name, value)| (name.parse().expect("a name"), value.parse().expect("a value")))
                        .collect(),
                    body: Bytes::from_static(b"List-Unsubscribe=One-Click"),
                    key: None,
                };
                let answer = self.0.setup.internet.send(request).await;
                let is_done = answer.is_ok_and(|answer| answer.status().is_success());
                if !is_done {
                    return Err(MailError::Service(
                        "They rejected the request. Try again later, or unsubscribe on their page".into(),
                    ));
                }
            }
            Stop::Write { to, subject } => {
                let mailbox = store.mailbox(mail.mailbox).await?;
                self.write_and_forget(reader.user, &mailbox, to, subject).await?;
            }
            Stop::Visit(_) => return invalid("You can only unsubscribe on their page"),
        }
        store.unsubscribed(&mail.sender.address).await?;
        let from = mail.sender.address.clone();
        store.note(&[mail.thread], &By::from(reader).did(vec![Did::Unsubscribed(from)])).await?;
        self.tell(reader.user, MAIL);
        Ok(())
    }
}

/// Whether somebody has mail among their accounts elsewhere.
pub fn is_used_by(accounts: &Accounts, user: Uuid) -> bool {
    accounts.of(user).is_ok_and(|accounts| accounts.iter().any(|account| servers_of(account).is_some()))
}

fn reader_of_papers(reader: Reader) -> hub_papers::Reader {
    hub_papers::Reader { user: reader.user, person: reader.person }
}
