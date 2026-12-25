//! The mailboxes that people have elsewhere, such as at Gmail.
//!
//! The hub keeps a copy of all mail at home, in a database for each person ([`store`]). For every mailbox one task
//! stays connected to its service ([`work`]), takes over what is new and tells it what somebody did here ([`sync`]).
//! Mails are taken apart when they come ([`content`], [`text`]), sorted by the AI ([`sort`]), and written here
//! ([`write`]). [`server`] has the languages of the services: IMAP and SMTP.
//!
//! A mailbox is private to its owner. Nothing in this crate takes a mail from somebody by its id alone: everything
//! begins with a [`Reader`], and only their database is opened. The AI reads it through the same door ([`Mail::open`]),
//! and gets as far as the person allows in each mailbox ([`MailAccess`]). The search of the hub ([`finding`]) keeps mail on
//! the shelf of its owner, and the overview of their day ([`noticing`]) is theirs as well.
//!
//! Whatever happens to a conversation is written down with who did it and why ([`history`]), so that nobody has to guess.
//!
//! What a mail says comes from outside and could try to talk the AI into something. So the models that look at mails by
//! themselves can do nothing but fill in a form.

mod asked;
mod care;
mod codes;
mod content;
mod digest;
mod doubts;
mod earlier;
mod finding;
mod history;
mod invitations;
mod journal;
mod looks;
mod noticing;
mod page;
mod pictures;
mod routes;
mod rules;
mod server;
mod sort;
mod store;
mod sync;
mod text;
mod who;
mod work;
mod write;

pub use routes::router;

use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use bytes::Bytes;
use futures::{StreamExt, TryStreamExt};
use hub_accounts::{Account, Accounts, OTHER, Part, typed_name, typed_passwords};
use hub_ai::{Message, Reply, ToolDefinition};
use hub_calendar::{CalendarError, Calendars};
use hub_contacts::{Contacts, ContactsError};
use hub_files::{Files, FilesError};
use hub_home::{Asking, Home, HomeError, Journal};
use hub_index::{Audience, Index};
use hub_internet::Internet;
use hub_live::{Live, To};
use hub_papers::{Papers, PapersError};
use hub_postgres::{AccountDatabases, PerAccount};
use hub_protocol::{
    Destination, Era,
    accounts::{BeginSignIn, FinishSignIn, Service, SignIn, SignInPage},
    ai::{AiChoice, Schedule},
    mail::{
        AboutAddress, Away, Change, ChangeThreads, Counts, Did, Erase, Erased, FindNews, FindThreads, FoundService,
        MAIL, MailAccess, MailFile, MailNews, Mailbox, MailboxDetails, MailboxState, NewMailbox, Party, Rule, Thread,
        Threads,
    },
    notices::{Thing, ThingKind},
    papers::Paper,
};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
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

/// What a model said.
pub struct Answered {
    pub reply: Reply,
    /// The one that answered.
    pub by: AiChoice,
    /// Where people can read what exactly it was asked.
    pub request: Uuid,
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
    /// The person has not allowed the assistant to do this in the mailbox with this address.
    #[error("the assistant may not do this in {address}")]
    NotAllowed { address: String, access: MailAccess },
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
    /// A small model is enough to sort mail.
    pub sorter: Box<Ask>,
    pub writer: Box<Ask>,
    /// None if the task is gone.
    pub tasks: Box<AskTask>,
    /// Who has an account, for their calendar.
    pub person: Box<AskPerson>,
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
    raws: Mutex<VecDeque<(Uuid, Arc<OnceCell<Arc<Vec<u8>>>>)>>,
    /// Whoever draws what a file looks like. Only a few at once, because that takes a lot of memory.
    drawing: Semaphore,
}

fn lock<T>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    what.lock().unwrap_or_else(PoisonError::into_inner)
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

/// Whether something could be an email address.
fn is_address(text: &str) -> bool {
    let is_fine = |part: &str| {
        !part.is_empty() && !part.contains(|c: char| c.is_whitespace() || c.is_control() || "<>,;\"()".contains(c))
    };
    text.split_once('@').is_some_and(|(name, domain)| is_fine(name) && is_fine(domain) && !domain.contains('@'))
}

impl Mail {
    pub fn new(setup: Setup) -> anyhow::Result<Self> {
        let pretend = setup.pretend.as_deref().and_then(|both| both.split_once('/')).and_then(|(has, sends)| {
            let (has, sends) = (Server::read(has, IMAP_PORT)?, Server::read(sends, SMTP_PORT)?);
            Some(Servers { has, sends, login: None })
        });
        let lines = Lines::new(pretend)?;
        let (jobs, waiting) = mpsc::unbounded_channel();
        let (unsorted, to_sort) = mpsc::unbounded_channel();
        Ok(Self(Arc::new(Inner {
            stores: setup.databases.each(PURPOSE),
            setup,
            lines,
            workers: Default::default(),
            jobs,
            waiting: waiting.into(),
            unsorted,
            to_sort: to_sort.into(),
            raws: Default::default(),
            drawing: Semaphore::new(2),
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

    /// Stops the assistant where it needs more than its person has allowed. They can do everything themselves.
    async fn allow(&self, reader: Reader, store: &Store, mailboxes: &[Uuid], needs: MailAccess) -> Result<()> {
        if reader.is_assistant {
            for id in mailboxes {
                store.mailbox(*id).await?.allow(needs)?;
            }
        }
        Ok(())
    }

    fn tell(&self, user: Uuid, topic: &str) {
        if topic == MAIL {
            self.tell_index(user);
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

    pub fn services(&self) -> Vec<Service> {
        self.accounts().services(Part::Mail)
    }

    /// Finds out where the mail of an address is.
    pub async fn find_service(&self, email: &str) -> Result<FoundService> {
        let email = typed_name(email).to_lowercase();
        let Some(service) = self.accounts().service_of(&email, Part::Mail).filter(|_| is_address(&email)) else {
            return invalid("This isn't an email address");
        };
        if service.id != OTHER {
            return Ok(FoundService { service, needs_servers: false });
        }
        Ok(match self.look_for(&email).await {
            Some(Leads::ToService(id)) => {
                let service = self.accounts().service(id, Part::Mail).unwrap_or(service);
                FoundService { service, needs_servers: false }
            }
            Some(Leads::To(_)) => FoundService { service, needs_servers: false },
            None => FoundService { service, needs_servers: true },
        })
    }

    async fn look_for(&self, email: &str) -> Option<Leads> {
        if let Some(pretend) = self.0.lines.pretend_for(email) {
            return Some(Leads::To(pretend.clone()));
        }
        let domain = email.rsplit('@').next()?;
        match server::find(&self.0.setup.internet, domain).await {
            Some(found) => Some(found),
            None => self.0.lines.guess(domain).await.map(Leads::To),
        }
    }

    /// The servers of an address at a service that the hub knows.
    fn known_servers(&self, service: &str, email: &str) -> Option<Servers> {
        if let Some(pretend) = self.0.lines.pretend_for(email) {
            return Some(pretend.clone());
        }
        let (has, sends) = hub_accounts::servers_for_mail(service)?;
        Some(Servers { has: Server::read(has, IMAP_PORT)?, sends: Server::read(sends, SMTP_PORT)?, login: None })
    }

    pub fn begin_sign_in(&self, reader: Reader, wanted: &BeginSignIn) -> Result<SignInPage> {
        Ok(self.accounts().begin(reader.user, Part::Mail, wanted)?)
    }

    pub async fn finish_sign_in(&self, reader: Reader, finish: &FinishSignIn) -> Result<Mailbox> {
        let account = self.accounts().finish(reader.user, finish).await?;
        let servers = self.known_servers(&account.service, &account.username).ok_or(MailError::NotFound)?;
        let servers = self.let_in(&account, servers).await?;
        self.keep_mailbox(reader, account, servers).await
    }

    /// Lets the hub into a mailbox with a password, or again if it is here already.
    pub async fn add_mailbox(&self, reader: Reader, new: NewMailbox) -> Result<Mailbox> {
        let email = typed_name(&new.account.username).to_lowercase();
        let passwords = typed_passwords(&new.account.password);
        if !is_address(&email) || passwords.is_empty() {
            return invalid("Enter an email address and a password");
        }
        let service = &new.account.service;
        let name = match self.accounts().service(service, Part::Mail) {
            Some(Service { sign_in: SignIn::Password { .. }, name, .. }) => name,
            Some(_) => return invalid("This provider doesn't allow signing in with a password"),
            None => return invalid("The hub doesn't support this provider"),
        };
        let said = new.account.address.as_deref().filter(|text| !text.trim().is_empty());
        let servers = match (said, new.sends.as_deref().filter(|text| !text.trim().is_empty())) {
            (Some(has), Some(sends)) => {
                let both = (Server::read(has, IMAP_PORT), Server::read(sends, SMTP_PORT));
                let (Some(has), Some(sends)) = both else {
                    return invalid("These server names are invalid. They look like mail.example.com");
                };
                Servers { has, sends, login: None }
            }
            (None, None) => match self.known_servers(service, &email) {
                Some(servers) => servers,
                None => match self.look_for(&email).await {
                    Some(Leads::To(servers)) => servers,
                    _ => {
                        return invalid(
                            "Enter the IMAP and SMTP servers. You can find them on the provider's help pages",
                        );
                    }
                },
            },
            _ => return invalid("Enter both servers: IMAP for incoming mail and SMTP for outgoing mail"),
        };
        for password in passwords {
            let account = Account::new(reader.user, service, &email, &password);
            match self.let_in(&account, servers.clone()).await {
                Ok(servers) => return self.keep_mailbox(reader, account, servers).await,
                Err(Trouble::Wrong) => {}
                Err(other) => return Err(other.into()),
            }
        }
        Err(MailError::Service(match service.as_str() {
            OTHER => {
                "The provider didn't accept this email address and password. If you use two-factor authentication \
                      there, you need an app password"
                    .into()
            }
            _ => format!(
                "{name} didn't accept this email address and app password. Check the address, or create a new app \
                 password and paste it here"
            ),
        }))
    }

    /// Finds out whether the hub gets into the mail of an account, and answers how.
    async fn let_in(&self, account: &Account, servers: Servers) -> Result<Servers, Trouble> {
        let address = account.username.to_lowercase();
        let proof = self.accounts().proof(account).await?;
        let mut ways = vec![servers.clone()];
        if account.service == OTHER && servers.login.is_none() {
            // Smaller services often know people only by the first half of their address.
            ways.push(Servers { login: address.split('@').next().map(str::to_owned), ..servers });
        }
        for servers in ways {
            match self.0.lines.enter(&servers, &address, &proof).await {
                Ok(mut room) => {
                    let _ = room.logout().await;
                    return Ok(servers);
                }
                Err(Trouble::Wrong) => {}
                Err(other) => return Err(other),
            }
        }
        Err(Trouble::Wrong)
    }

    /// Keeps an account whose mail can be read.
    async fn keep_mailbox(&self, reader: Reader, mut account: Account, servers: Servers) -> Result<Mailbox> {
        let address = account.username.to_lowercase();
        let known = self.accounts_of(reader.user)?.into_iter().find(|known| known.username.to_lowercase() == address);
        let uses = Use { servers: Some(servers) };
        match known {
            Some(known) => {
                account = self.accounts().change(reader.user, known.id, |known| {
                    known.sign_in_like(&account);
                    known.use_for(PART, &uses);
                    known.clone()
                })?;
            }
            None => {
                account.use_for(PART, &uses);
                self.accounts().add(&account)?;
            }
        }
        let person = self.0.setup.home.person(reader.person).await?;
        let name = person.map(|person| person.name).unwrap_or_default();
        self.store(reader.user).await?.add_mailbox(account.id, &address, &name).await?;
        self.start_over(reader.user, account.id);
        self.tell(reader.user, MAIL);
        self.mailbox(reader, account.id).await
    }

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
            let state = lock(&self.0.workers).get(&row.id).map(Worker::state);
            let access = row.access();
            let is_closed = reader.is_assistant && access == MailAccess::Off;
            mailboxes.push(Mailbox {
                id: row.id,
                service: self.accounts().about(account, Part::Mail).service,
                address: row.address,
                details: MailboxDetails {
                    name: row.name,
                    signature: row.signature,
                    access,
                    loads_pictures: row.loads_pictures,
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

    /// How much the assistant may do is up to the person alone.
    pub async fn change_mailbox(&self, reader: Reader, id: Uuid, details: &MailboxDetails) -> Result<Mailbox> {
        let store = self.store(reader.user).await?;
        let before = store.mailbox(id).await?;
        if reader.is_assistant {
            return Err(MailError::NotAllowed { access: before.access(), address: before.address });
        }
        store.change_mailbox(id, details).await?;
        if (before.access() == MailAccess::Off) != (details.access == MailAccess::Off) {
            self.0.setup.index.look_again(finding::SOURCE, Audience::Own(reader.user));
        }
        self.sort_soon(reader.user);
        self.tell(reader.user, MAIL);
        self.mailbox(reader, id).await
    }

    /// Turns automatic replies on or off. They go out in the name of the person, so the assistant needs to be allowed that.
    pub async fn set_away(&self, reader: Reader, id: Uuid, away: Option<&Away>) -> Result<Mailbox> {
        if away.is_some_and(|away| away.text.trim().is_empty()) {
            return invalid("Enter a text for the automatic reply");
        }
        let store = self.open(reader).await?;
        self.allow(reader, &store, &[id], MailAccess::Send).await?;
        store.set_away(id, away).await?;
        self.tell(reader.user, MAIL);
        self.mailbox(reader, id).await
    }

    /// Lets go of a mailbox. Its mail disappears here, and nothing changes there.
    pub async fn remove_mailbox(&self, reader: Reader, id: Uuid) -> Result<()> {
        let account = self.accounts().get(reader.user, id)?;
        if servers_of(&account).is_none() {
            return Err(MailError::NotFound);
        }
        self.accounts().remove(reader.user, id)?;
        lock(&self.0.workers).remove(&id);
        self.accounts().give_back(&account).await;
        self.store(reader.user).await?.remove_mailbox(id).await?;
        self.forget_what_was_fetched(reader.user, id).await;
        self.tell(reader.user, MAIL);
        Ok(())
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

    pub async fn news(&self, reader: Reader, find: &FindNews) -> Result<MailNews> {
        let mut news = self.open(reader).await?.news(find).await?;
        if !news.mails.is_empty() {
            let who = self.who(reader).await;
            for mail in news.mails.iter_mut().filter(|mail| !mail.is_doubtful) {
                mail.from.known = who.of(&mail.from.address);
            }
        }
        Ok(news)
    }

    pub async fn thread(&self, reader: Reader, id: Uuid) -> Result<Thread> {
        let store = self.open(reader).await?;
        let mut thread = store.thread(id).await?;
        thread.replies =
            self.ideas(reader, &store, &[thread.line.id]).await?.remove(&thread.line.id).unwrap_or_default();
        let mails: Vec<Uuid> = thread.mails.iter().map(|mail| mail.id).collect();
        let mut invitations = self.invitations(reader, &store, &mails).await?;
        for mail in &mut thread.mails {
            mail.invitation = invitations.remove(&mail.id).map(Box::new);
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
        self.allow(reader, &store, &mailboxes, MailAccess::Organize).await?;
        if let Change::Snooze(Some(until)) = change.change {
            if until <= Timestamp::now() {
                return invalid("This time has passed");
            }
            self.wake_at(reader.user, until);
        }
        store.change(&threads, &[change.change], &reader.into()).await?;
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
        self.allow(reader, &store, &mailboxes, MailAccess::Organize).await?;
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
        self.whole(reader.user, &store, &mail).await
    }

    /// The same for a mail that somebody may see. Whoever asks for it while it is on its way waits for the same one.
    async fn whole(&self, user: Uuid, store: &Store, mail: &MailRow) -> Result<Arc<Vec<u8>>> {
        let place = {
            let mut raws = lock(&self.0.raws);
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
            Ok::<_, MailError>(Arc::new(raw))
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

    pub async fn file(&self, reader: Reader, mail: Uuid, index: u32) -> Result<(MailFile, Vec<u8>)> {
        let row = self.open(reader).await?.mail(mail).await?;
        let wanted = row.files.0.into_iter().find(|file| file.index == index).ok_or(MailError::NotFound)?;
        let raw = self.raw(reader, mail).await?;
        let found = tokio::task::spawn_blocking(move || content::file(&raw, index, &wanted.name)).await;
        found.ok().flatten().ok_or(MailError::NotFound)
    }

    /// Keeps something among the files of the person.
    pub async fn keep_file(
        &self,
        reader: Reader,
        mail: Uuid,
        index: u32,
        to: Destination,
    ) -> Result<hub_protocol::File> {
        let (file, content) = self.file(reader, mail, index).await?;
        let is_mine = self.open(reader).await?.mail(mail).await?.is_mine;
        self.keep(reader, file.name, file.mime, content, to, is_mine).await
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
        let files = &self.0.setup.files;
        let me = files.viewer(reader.user, reader.person, false).await?;
        let me = if is_mine { me } else { me.handing_on() };
        Ok(files.add(&me, to, name, mime, content).await?)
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
        store.mailbox(mail.mailbox).await?.allow(MailAccess::Read)?;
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
        self.allow(reader, &store, &[mail.mailbox], MailAccess::Send).await?;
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
