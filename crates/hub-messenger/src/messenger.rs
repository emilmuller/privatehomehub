//! Keeps a device up to date with its chats, and sends what the person wrote.
//!
//! There is one loop ([`Messenger::run`]), and only it talks to the hub about letters. Everything a person does is
//! first written into the file and shown, then the loop is woken. So writing works without a connection too, and
//! nothing can happen twice at the same time.

use std::{
    collections::{HashMap, HashSet},
    path::Path,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use hub_crypto::account::AccountKey;
use hub_protocol::{
    Changed,
    chats::{CHATS, CONTACTS, Writing},
};
use tokio::sync::{Notify, watch};
use uuid::Uuid;

use crate::{
    ChatKind, Error, PostError,
    content::Content,
    core::{Core, Task, Wish},
    identity::{Address, safety_number},
    post::Post,
    view::View,
};

/// How often to start over with a letter when the chat keeps changing.
const TRIES: usize = 8;

/// Somebody who writes says so this often, and counts as writing for a little longer.
const WRITING_EVERY: Duration = Duration::from_secs(3);
const STILL_WRITING: Duration = Duration::from_secs(5);

/// Items that go into the archive with one request.
const ARCHIVE_PAGE: usize = 100;

/// Topics after which there may be other people to chat with.
const PEOPLE: &[&str] = &[CONTACTS, "people", "accounts", "entities"];

/// The chats of one person on one device. Cheap to clone.
pub struct Messenger<P>(Arc<Inner<P>>);

impl<P> Clone for Messenger<P> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

struct Inner<P> {
    post: P,
    me: Address,
    /// Never locked while waiting for the hub.
    core: Mutex<Core>,
    view: watch::Sender<View>,
    writing: watch::Sender<HashMap<Writing, Instant>>,
    told_writing: Mutex<HashMap<Uuid, Instant>>,
    wake: Notify,
    news: Mutex<News>,
}

/// What the loop has to look after.
#[derive(Default)]
struct News {
    contacts: bool,
    chats: bool,
    /// How far the person has read, to tell the others.
    read: HashMap<Uuid, i64>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl<P: Post> Messenger<P> {
    /// Opens what this device remembers. Nothing is sent or fetched before [`Messenger::run`].
    pub fn open(post: P, file: &Path, me: Address, device: Uuid, account_key: &AccountKey) -> Result<Self, Error> {
        let mut core = Core::open(file, me, device, account_key)?;
        let view = watch::Sender::new(core.view(false));
        Ok(Self(Arc::new(Inner {
            post,
            me,
            core: Mutex::new(core),
            view,
            writing: watch::Sender::default(),
            told_writing: Mutex::default(),
            wake: Notify::new(),
            news: Mutex::new(News { contacts: true, chats: true, read: HashMap::new() }),
        })))
    }

    pub fn me(&self) -> Address {
        self.0.me
    }

    /// The way to the hub this messenger uses.
    pub fn post(&self) -> &P {
        &self.0.post
    }

    // Looking

    /// Everything there is to see, now and whenever it changes.
    pub fn view(&self) -> watch::Receiver<View> {
        self.0.view.subscribe()
    }

    /// Who is writing, now and whenever that changes.
    pub fn writing(&self) -> watch::Receiver<HashMap<Writing, Instant>> {
        self.0.writing.subscribe()
    }

    /// A number to compare with this person, over the phone for example. `None` if they cannot be reached yet.
    pub fn safety_number(&self, account: Uuid) -> Option<String> {
        let core = lock(&self.0.core);
        let contact = core.contacts.iter().find(|contact| contact.account == account)?;
        Some(safety_number(&core.identity(), contact.identity.as_ref()?))
    }

    fn show(&self, core: &mut Core) {
        let online = self.0.view.borrow().online;
        self.0.view.send_replace(core.view(online));
    }

    fn set_online(&self, online: bool) {
        self.0.view.send_if_modified(|view| std::mem::replace(&mut view.online, online) != online);
    }

    // Doing

    fn act<T>(&self, act: impl FnOnce(&mut Core) -> Result<T, Error>) -> Result<T, Error> {
        let mut core = lock(&self.0.core);
        let result = act(&mut core);
        self.show(&mut core);
        drop(core);
        self.0.wake.notify_one();
        result
    }

    /// Starts a chat and returns its id. Two people only ever have one chat with each other.
    pub fn start(
        &self,
        kind: ChatKind,
        title: &str,
        emoji: &str,
        others: &[Uuid],
        with_ai: bool,
    ) -> Result<Uuid, Error> {
        // The others should see it before anything is said in it.
        lock(&self.0.news).chats = true;
        self.act(|core| core.start(kind, title, emoji, others, with_ai))
    }

    pub fn say(&self, chat: Uuid, content: impl Into<Content>) -> Result<Uuid, Error> {
        lock(&self.0.told_writing).remove(&chat);
        self.act(|core| core.add_job(chat, Task::Say(content.into())))
    }

    pub fn change(&self, chat: Uuid, wish: Wish) -> Result<(), Error> {
        self.act(|core| core.add_job(chat, Task::Change(wish))).map(drop)
    }

    /// Sends a message again that failed, or gives it up.
    pub fn deal_with_failed(&self, message: Uuid, again: bool) -> Result<(), Error> {
        self.act(|core| core.deal_with_failed(message, again))
    }

    /// The person has seen everything up to this letter.
    pub fn read(&self, chat: Uuid, number: i64) -> Result<(), Error> {
        let mut core = lock(&self.0.core);
        if core.see(chat, number)? {
            self.show(&mut core);
            lock(&self.0.news).read.insert(chat, number);
            self.0.wake.notify_one();
        }
        Ok(())
    }

    /// The person is typing. May be called with every key.
    pub async fn tell_writing(&self, chat: Uuid) {
        let now = Instant::now();
        {
            let mut told = lock(&self.0.told_writing);
            if told.get(&chat).is_some_and(|last| now - *last < WRITING_EVERY) {
                return;
            }
            told.insert(chat, now);
        }
        // Not worth a second try.
        let _ = self.0.post.writing(chat).await;
    }

    // Keeping up

    /// Something changed on the hub.
    pub fn hear(&self, changed: &Changed) {
        {
            let mut news = lock(&self.0.news);
            news.chats |= changed.concerns(&[CHATS, "devices"]);
            news.contacts |= changed.concerns(PEOPLE);
            if news.chats || news.contacts {
                self.0.wake.notify_one();
            }
        }
        let topics = changed.topics.iter().flatten().filter_map(|topic| Writing::from_topic(topic));
        for writing in topics.filter(|writing| writing.account != self.0.me.account) {
            self.0.writing.send_modify(|all| {
                all.retain(|_, until| *until > Instant::now());
                all.insert(writing, Instant::now() + STILL_WRITING);
            });
        }
    }

    /// Whoever sent something is done with it.
    fn stopped_writing(&self, chat: Uuid, senders: &[Address]) {
        self.0.writing.send_if_modified(|all| {
            let before = all.len();
            all.retain(|writing, _| writing.chat != chat || senders.iter().all(|from| from.account != writing.account));
            all.len() != before
        });
    }

    /// Keeps up with the hub, until this device is signed out.
    pub async fn run(&self) {
        let mut failures = 0;
        loop {
            match self.round().await {
                Ok(()) => {
                    failures = 0;
                    self.set_online(true);
                    self.0.wake.notified().await;
                }
                Err(PostError::SignedOut) => return,
                Err(error) => {
                    tracing::debug!("The chats could not be brought up to date: {error}");
                    self.set_online(false);
                    // Everything has to be looked at again, because nobody knows how far it got.
                    {
                        let mut news = lock(&self.0.news);
                        (news.chats, news.contacts) = (true, true);
                    }
                    failures = (failures + 1).min(6);
                    // Whoever writes something now, or comes back to the app, does not want to wait for the next try.
                    let wait = Duration::from_millis(250 << failures);
                    let _ = tokio::time::timeout(wait, self.0.wake.notified()).await;
                }
            }
        }
    }

    async fn round(&self) -> Result<(), PostError> {
        let News { contacts, chats, read } = std::mem::take(&mut *lock(&self.0.news));
        if contacts {
            self.fetch_contacts().await?;
        }
        if chats {
            self.fetch_chats().await?;
            let ids = lock(&self.0.core).chat_ids();
            for chat in ids {
                self.catch_up(chat).await?;
            }
        }
        for (chat, number) in read {
            match self.0.post.read(chat, number).await {
                Ok(()) | Err(PostError::NotFound) => {}
                Err(error) => {
                    lock(&self.0.news).read.entry(chat).or_insert(number);
                    return Err(error);
                }
            }
        }
        self.work_off().await?;
        if chats || contacts {
            self.read_archive().await?;
            self.tidy().await?;
        }
        self.put_away().await
    }

    async fn fetch_contacts(&self) -> Result<(), PostError> {
        let mut contacts = self.0.post.contacts().await?;
        let mine = lock(&self.0.core).identity();
        let me = contacts.iter_mut().find(|contact| contact.account == self.0.me.account);
        if me.as_ref().is_none_or(|me| me.identity.as_ref() != Some(&mine)) {
            self.0.post.set_identity(&mine).await?;
            if let Some(me) = me {
                me.identity = Some(mine);
            }
        }
        let mut core = lock(&self.0.core);
        internal(core.set_contacts(contacts))?;
        self.show(&mut core);
        Ok(())
    }

    async fn fetch_chats(&self) -> Result<(), PostError> {
        let chats = self.0.post.chats().await?;
        let mut core = lock(&self.0.core);
        internal(core.set_chats(chats))?;
        self.show(&mut core);
        Ok(())
    }

    /// Brings one chat up to date. A chat that makes no sense must not keep the others from working, so only problems
    /// with the connection are errors.
    async fn catch_up(&self, chat: Uuid) -> Result<(), PostError> {
        for _ in 0..TRIES {
            match self.catch_up_once(chat).await {
                Ok(true) => break,
                Ok(false) => {}
                Err(Trouble::Post(PostError::NotFound)) => {
                    // Taken out a moment ago.
                    self.fetch_chats().await?;
                    break;
                }
                Err(Trouble::Post(PostError::Refused(why))) => {
                    tracing::warn!("The hub refused something in chat {chat}: {why}");
                    break;
                }
                Err(Trouble::Post(error)) => return Err(error),
                Err(Trouble::Here(error)) => {
                    // Such as a chat that knows this person with other keys. A change by the others will solve it.
                    tracing::warn!("Chat {chat} cannot be brought up to date: {error}");
                    break;
                }
            }
        }
        self.show(&mut lock(&self.0.core));
        Ok(())
    }

    /// One step towards being up to date. Returns true if there is nothing left to do.
    async fn catch_up_once(&self, chat: Uuid) -> Result<bool, Trouble> {
        let Some(row) = lock(&self.0.core).row(chat).filter(|row| !row.gone).cloned() else { return Ok(true) };
        let post = &self.0.post;

        if let Some(new) = &row.start {
            match post.start(new).await {
                Ok(()) => lock(&self.0.core).started(chat)?,
                // The other person had the same idea a moment earlier.
                Err(PostError::Conflict) => lock(&self.0.core).forget(chat)?,
                Err(error) => return Err(error.into()),
            }
            self.fetch_chats().await?;
            return Ok(false);
        }
        let Some(hub) = &row.hub else { return Ok(true) };

        if let Some(letter) = &row.joining {
            match post.send(chat, letter).await {
                Ok(posted) => {
                    lock(&self.0.core).joined(chat, posted)?;
                    self.fetch_chats().await?;
                }
                Err(PostError::Conflict) => lock(&self.0.core).forget(chat)?,
                Err(error) => return Err(error.into()),
            }
            return Ok(false);
        }
        let is_in = lock(&self.0.core).is_in(chat);
        if !is_in {
            let door = post.door(chat).await?;
            lock(&self.0.core).join(chat, &door)?;
            return Ok(false);
        }
        if hub.last < row.cursor {
            // The hub went back to a backup.
            lock(&self.0.core).forget(chat)?;
            return Ok(false);
        }

        let mut last = hub.last;
        if let Some(letter) = &row.changing {
            match post.send(chat, letter).await {
                // It counts once the letters before it are read.
                Ok(posted) => last = last.max(posted.number),
                Err(PostError::Conflict) => {
                    // Whatever changed the chat is on the hub by now.
                    lock(&self.0.core).discard_change(chat)?;
                    self.fetch_chats().await?;
                    return Ok(false);
                }
                Err(error) => {
                    if matches!(error, PostError::Refused(_)) {
                        lock(&self.0.core).discard_change(chat)?;
                    }
                    return Err(error.into());
                }
            }
        }
        let mut cursor = row.cursor;
        while cursor < last {
            let letters = post.letters(chat, cursor).await?;
            let Some(first) = letters.first() else { break };
            if first.number != cursor + 1 {
                // Away for so long that the letters in between are gone. What they said is in the archive.
                lock(&self.0.core).forget(chat)?;
                return Ok(false);
            }
            cursor = letters.last().map_or(cursor, |letter| letter.number);
            let mut core = lock(&self.0.core);
            let taken = core.take(chat, letters);
            self.show(&mut core);
            match taken {
                Err(Error::StartOver) => {
                    core.forget(chat)?;
                    return Ok(false);
                }
                Ok(senders) => self.stopped_writing(chat, &senders),
                Err(error) => return Err(error.into()),
            }
        }
        if row.changing.is_some() {
            self.fetch_chats().await?;
        }
        Ok(true)
    }

    /// Sends what is waiting.
    async fn work_off(&self) -> Result<(), PostError> {
        // Chats in which something is stuck. It must not hold up the others.
        let mut stuck = HashSet::new();
        let mut tries: HashMap<Uuid, usize> = HashMap::new();
        loop {
            let Some((number, job)) = lock(&self.0.core).next_job(&stuck) else { return Ok(()) };
            let chat = job.chat;
            let tried = tries.entry(job.id).or_default();
            *tried += 1;
            if *tried > TRIES {
                stuck.insert(chat);
                continue;
            }
            let (is_new, is_in) = {
                let mut core = lock(&self.0.core);
                let row = core.row(chat);
                if row.is_none_or(|row| row.gone) {
                    internal(core.fail_job(number))?;
                    self.show(&mut core);
                    continue;
                }
                let is_new = row.is_some_and(|row| {
                    row.start.is_some() || row.joining.is_some() || row.changing.is_some() || row.hub.is_none()
                });
                (is_new, core.is_in(chat))
            };
            if is_new || !is_in {
                self.catch_up(chat).await?;
                if !lock(&self.0.core).is_in(chat) {
                    stuck.insert(chat);
                }
                continue;
            }
            match &job.task {
                Task::Say(_) => {
                    let sealed = lock(&self.0.core).seal(number);
                    let sealed = match sealed {
                        Ok(sealed) => sealed,
                        Err(error) => {
                            tracing::warn!("A message could not be sealed: {error}");
                            let mut core = lock(&self.0.core);
                            internal(core.fail_job(number))?;
                            self.show(&mut core);
                            continue;
                        }
                    };
                    match self.0.post.send(chat, &sealed).await {
                        Ok(posted) => {
                            let mut core = lock(&self.0.core);
                            internal(core.sent(number, posted))?;
                            self.show(&mut core);
                        }
                        Err(PostError::Conflict | PostError::NotFound) => {
                            lock(&self.0.core).unseal(number);
                            self.fetch_chats().await?;
                            self.catch_up(chat).await?;
                        }
                        Err(PostError::Refused(why)) => {
                            tracing::warn!("The hub refused a message: {why}");
                            let mut core = lock(&self.0.core);
                            internal(core.fail_job(number))?;
                            self.show(&mut core);
                        }
                        Err(error) => return Err(error),
                    }
                }
                Task::Change(wish) => {
                    let granted = lock(&self.0.core).grant(chat, wish);
                    match granted {
                        Ok(true) => self.catch_up(chat).await?,
                        // Done, or somebody else did it.
                        Ok(false) => internal(lock(&self.0.core).finish_job(number))?,
                        Err(error) => {
                            tracing::warn!("A change of chat {chat} is not possible: {error}");
                            internal(lock(&self.0.core).finish_job(number))?;
                        }
                    }
                    self.show(&mut lock(&self.0.core));
                }
            }
        }
    }

    async fn tidy(&self) -> Result<(), PostError> {
        let ids = lock(&self.0.core).chat_ids();
        for chat in ids {
            let is_untidy = {
                let mut core = lock(&self.0.core);
                core.is_in(chat)
                    && core.row(chat).is_some_and(|row| row.changing.is_none())
                    && match core.tidy(chat) {
                        Ok(is_untidy) => is_untidy,
                        Err(error) => {
                            tracing::warn!("Chat {chat} cannot be tidied: {error}");
                            false
                        }
                    }
            };
            if is_untidy {
                self.catch_up(chat).await?;
            }
        }
        Ok(())
    }

    async fn read_archive(&self) -> Result<(), PostError> {
        loop {
            let after = lock(&self.0.core).archive_after;
            let page = self.0.post.archive(after).await?;
            if page.items.is_empty() {
                return Ok(());
            }
            let more = page.more;
            let mut core = lock(&self.0.core);
            internal(core.read_archive(page))?;
            self.show(&mut core);
            if !more {
                return Ok(());
            }
        }
    }

    async fn put_away(&self) -> Result<(), PostError> {
        loop {
            let (items, sealed) = {
                let core = lock(&self.0.core);
                let items = internal(core.to_archive(ARCHIVE_PAGE))?;
                let sealed: Vec<_> = items.iter().map(|item| core.seal_for_archive(item)).collect();
                (items, sealed)
            };
            if items.is_empty() {
                return Ok(());
            }
            self.0.post.put_away(&sealed).await?;
            internal(lock(&self.0.core).archived(&items))?;
        }
    }
}

/// Problems with the file on this device. The loop treats them like a hub that is out of reach: it waits and tries
/// again.
fn internal<T>(result: Result<T, Error>) -> Result<T, PostError> {
    result.map_err(|error| PostError::Unreachable(error.to_string()))
}

enum Trouble {
    Post(PostError),
    Here(Error),
}

impl From<PostError> for Trouble {
    fn from(error: PostError) -> Self {
        Self::Post(error)
    }
}

impl From<Error> for Trouble {
    fn from(error: Error) -> Self {
        Self::Here(error)
    }
}
