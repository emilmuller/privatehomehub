//! Keeps a device up to date with its chats, and sends what the person wrote.
//!
//! There is one loop ([`Messenger::run`]), and only it talks to the hub about letters. Everything a person does is
//! first written into the file and shown, then the loop is woken. So writing works without a connection too, and
//! nothing can happen twice at the same time.

use std::{
    collections::{HashMap, HashSet},
    path::Path,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use hub_crypto::account::AccountKey;
use hub_protocol::{
    Changed, Circle,
    ai::ChatAnswer,
    chats::{ARCHIVE, CHATS, CONTACTS, ChatOptions, POSITIONS, SIGNALS, Sealed, SealedSignal, Writing},
    homes::HOMES,
};
use hub_tasks::{Instant, sleep, timeout};
use jiff::Timestamp;
use tokio::sync::{Notify, broadcast, watch};
use uuid::Uuid;

use crate::{
    ChatKind, Error, PostError,
    content::Content,
    core::{Core, Task, Wish},
    group::Secret,
    growing,
    identity::{Address, safety_number},
    post::Post,
    signals::Heard,
    view::{ChatView, View},
    whereabouts::{ForAi, Position, Sharing},
};

/// How often to start over with a letter when the chat keeps changing.
const TRIES: usize = 8;

/// Somebody who writes says so this often, and counts as writing for a little longer.
const WRITING_EVERY: Duration = Duration::from_secs(3);
const STILL_WRITING: Duration = Duration::from_secs(5);

/// Items that go into the archive with one request.
const ARCHIVE_PAGE: usize = 100;

/// Topics after which there may be other people to chat with.
const PEOPLE: &[&str] = &[CONTACTS, HOMES, "people", "accounts", "entities"];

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
    device: Uuid,
    /// Never locked while waiting for the hub.
    core: Mutex<Core>,
    view: watch::Sender<View>,
    writing: watch::Sender<HashMap<Writing, Instant>>,
    /// Where those are who share it, by the id of the share.
    positions: watch::Sender<HashMap<Uuid, Position>>,
    /// What other devices say right now.
    heard: broadcast::Sender<Heard>,
    /// Held while a signal is on its way. Others only accept them in the order in which they were sealed.
    signalling: tokio::sync::Mutex<()>,
    /// The number of the newest signal the hub gave out.
    signals_after: Mutex<i64>,
    /// Where this device is, while it shares that.
    here: Mutex<Option<Position>>,
    /// The shares from here as they were when their position was sent.
    told: Mutex<HashMap<Uuid, Sharing>>,
    told_writing: Mutex<HashMap<Uuid, Instant>>,
    /// What this device writes while everybody looks on.
    growing: Mutex<growing::Writing>,
    grows: Notify,
    /// When the first of the shares that are shown is over.
    next_end: Mutex<Option<Timestamp>>,
    wake: Notify,
    news: Mutex<News>,
}

/// What the loop has to look after.
#[derive(Default)]
struct News {
    contacts: bool,
    /// The groups at home that this person is in, or who is in them.
    groups: bool,
    chats: bool,
    /// How the person wants to have their chats, for their other devices.
    options: HashMap<Uuid, ChatOptions>,
    /// Another device of this person remembered something.
    archive: bool,
    /// Another device has something to say that cannot wait.
    signals: bool,
    /// Somebody moved.
    positions: bool,
    /// This device moved.
    here: bool,
    /// Shares that the hub has to forget, with their chats.
    ended: Vec<(Uuid, Uuid)>,
}

impl News {
    /// Everything has to be looked at again.
    fn everything(&mut self) {
        (self.contacts, self.groups, self.chats) = (true, true, true);
        (self.positions, self.here, self.signals) = (true, true, true);
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl<P: Post> Messenger<P> {
    /// Opens what this device remembers. Nothing is sent or fetched before [`Messenger::run`].
    pub fn open(post: P, file: &Path, me: Address, device: Uuid, account_key: &AccountKey) -> Result<Self, Error> {
        let mut core = Core::open(file, me, device, account_key)?;
        let view = watch::Sender::new(core.view(false));
        let news =
            News { contacts: true, groups: true, chats: true, positions: true, signals: true, ..News::default() };
        Ok(Self(Arc::new(Inner {
            post,
            me,
            device,
            core: Mutex::new(core),
            view,
            writing: watch::Sender::default(),
            positions: watch::Sender::default(),
            heard: broadcast::channel(256).0,
            signals_after: Mutex::default(),
            here: Mutex::default(),
            told: Mutex::default(),
            told_writing: Mutex::default(),
            growing: Mutex::default(),
            grows: Notify::new(),
            next_end: Mutex::default(),
            signalling: tokio::sync::Mutex::new(()),
            wake: Notify::new(),
            news: Mutex::new(news),
        })))
    }

    pub fn me(&self) -> Address {
        self.0.me
    }

    /// This device, one of those of the person.
    pub fn device(&self) -> Uuid {
        self.0.device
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

    /// Waits until the hub knows a chat that was started a moment ago. Before that it takes no files for it.
    pub async fn is_there(&self, chat: Uuid) {
        let is_there = |view: &View| view.chat(chat).is_none_or(|chat| !chat.is_new);
        // It only fails when nobody keeps the chats up to date any more, and then the hub says what is wrong.
        let _ = self.view().wait_for(is_there).await;
    }

    /// Who is writing, now and whenever that changes.
    pub fn writing(&self) -> watch::Receiver<HashMap<Writing, Instant>> {
        self.0.writing.subscribe()
    }

    /// Where everybody is who shares it with this person, by the id of the share, now and whenever they move.
    pub fn positions(&self) -> watch::Receiver<HashMap<Uuid, Position>> {
        self.0.positions.subscribe()
    }

    /// What other devices say with [`Messenger::signal`], from now on.
    pub fn signals(&self) -> broadcast::Receiver<Heard> {
        self.0.heard.subscribe()
    }

    /// The key to a call in this chat, and the epoch it belongs to. There is another one whenever the group changes,
    /// so whoever is in a call asks again with every new view.
    pub fn call_key(&self, chat: Uuid, call: Uuid) -> Result<(u64, Secret), Error> {
        lock(&self.0.core).call_key(chat, call)
    }

    /// A number to compare with this person, over the phone for example. `None` if they cannot be reached yet.
    pub fn safety_number(&self, who: Address) -> Option<String> {
        let core = lock(&self.0.core);
        let contact = core.contacts.iter().find(|contact| contact.address == who)?;
        Some(safety_number(&core.identity(), contact.identity.as_ref()?))
    }

    fn show(&self, core: &mut Core) {
        let online = self.0.view.borrow().online;
        // From before the look at the shares, so that one that ends meanwhile is still waited for.
        let now = Timestamp::now();
        // This also finds out which shares go on.
        let view = core.view(online);
        let going_on: HashSet<Uuid> = core.sharing_at(now).map(|sharing| sharing.id).collect();
        let ends = core.sharing_at(now).filter_map(|sharing| sharing.until).chain(core.next_growing_end(now));
        *lock(&self.0.next_end) = ends.min();
        self.0.positions.send_if_modified(|positions| {
            let before = positions.len();
            positions.retain(|share, _| going_on.contains(share));
            positions.len() != before
        });
        // Last, so that whoever sees that a share is over finds no position of it any more.
        self.0.view.send_replace(view);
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
        others: &[Address],
        with_ai: bool,
    ) -> Result<Uuid, Error> {
        // The others should see it before anything is said in it.
        lock(&self.0.news).chats = true;
        self.act(|core| core.start(kind, title, emoji, others, with_ai))
    }

    /// Starts the chat of a group at home and returns its id, also if there is one already. `guests` are people of other
    /// homes, whom only the chat knows. For two people who were only chosen for something, it is the chat they have anyway.
    pub fn start_group(&self, group: &Circle, emoji: &str, guests: &[Address], with_ai: bool) -> Result<Uuid, Error> {
        lock(&self.0.news).chats = true;
        self.act(|core| core.start_group(group, emoji, guests, with_ai))
    }

    pub fn say(&self, chat: Uuid, content: impl Into<Content>) -> Result<Uuid, Error> {
        lock(&self.0.told_writing).remove(&chat);
        self.act(|core| core.add_job(chat, Task::Say(content.into())))
    }

    /// The same with an id that was chosen before, see [`Messenger::tell_reply`].
    pub fn say_as(&self, chat: Uuid, id: Uuid, content: impl Into<Content>) -> Result<(), Error> {
        lock(&self.0.growing).is_said(id);
        lock(&self.0.told_writing).remove(&chat);
        self.act(|core| core.add_job_as(id, chat, Task::Say(content.into()))).map(drop)
    }

    /// Lets everybody in the chat see an answer grow, as often as there is more of it. `id` is a new one that the
    /// finished answer gets with [`Messenger::say_as`]. Only for the AI: nobody looks at it from somebody else.
    pub fn tell_reply(&self, chat: Uuid, id: Uuid, answers: Option<Uuid>, reply: &ChatAnswer) {
        lock(&self.0.growing).tell(chat, id, answers, Some(reply));
        self.0.grows.notify_one();
    }

    /// Lets the other AIs in the chat know that this one is thinking, so that they wait for it. Goes on until
    /// [`Messenger::tell_reply`], [`Messenger::say_as`] or [`Messenger::drop_reply`] with the same id.
    pub fn think(&self, chat: Uuid, id: Uuid) {
        lock(&self.0.growing).think(chat, id);
        self.0.grows.notify_one();
    }

    /// Nothing comes of an answer that somebody may have seen already.
    pub fn drop_reply(&self, chat: Uuid, id: Uuid) {
        lock(&self.0.growing).tell(chat, id, None, None);
        self.0.grows.notify_one();
    }

    pub fn change(&self, chat: Uuid, wish: Wish) -> Result<(), Error> {
        self.act(|core| core.add_job(chat, Task::Change(wish))).map(drop)
    }

    /// Begins to share where this device is, with everybody who is in the chat now, and with the AI of the home if
    /// `with_ai`. It has to say so with [`Messenger::be_at`] from then on. Returns the id of the share.
    pub fn share_location(&self, chat: Uuid, until: Option<Timestamp>, with_ai: bool) -> Result<Uuid, Error> {
        self.act(|core| core.share(chat, until, with_ai))
    }

    /// Lets people see it who came into the chat later.
    pub fn share_location_with(&self, chat: Uuid, share: Uuid, people: &[Address]) -> Result<(), Error> {
        self.act(|core| core.share_with(chat, share, people))
    }

    pub fn share_location_until(&self, chat: Uuid, share: Uuid, until: Option<Timestamp>) -> Result<(), Error> {
        self.act(|core| core.share_until(chat, share, until))
    }

    /// The AI knows it only to help those who can see it.
    pub fn share_location_with_ai(&self, chat: Uuid, share: Uuid, with_ai: bool) -> Result<(), Error> {
        self.act(|core| core.share_with_ai(chat, share, with_ai))
    }

    /// Opens what somebody sealed for the AI of the home. Works for nobody else.
    pub fn open_for_ai(&self, chat: Uuid, share: Uuid, sealed: &Sealed) -> Result<ForAi, Error> {
        lock(&self.0.core).open_for_ai(chat, share, sealed)
    }

    pub fn stop_sharing_location(&self, chat: Uuid, share: Uuid) -> Result<(), Error> {
        self.act(|core| core.stop_sharing(chat, share))?;
        lock(&self.0.news).ended.push((chat, share));
        self.0.wake.notify_one();
        Ok(())
    }

    /// Where this device is. Goes to those with whom it shares that, and nowhere if there are none. Worth saying every
    /// now and then without moving too, so that the others see that it is still true.
    pub fn be_at(&self, position: Position) {
        *lock(&self.0.here) = Some(position);
        lock(&self.0.news).here = true;
        self.0.wake.notify_one();
    }

    /// Says something to all devices in the chat that are there right now. Nobody hears it later, not even a device that
    /// comes into the chat a moment after.
    pub async fn signal(&self, chat: Uuid, data: &[u8]) -> Result<(), PostError> {
        self.signal_about(None, chat, data).await
    }

    async fn signal_about(&self, about: Option<Uuid>, chat: Uuid, data: &[u8]) -> Result<(), PostError> {
        let mut view = self.view();
        for _ in 0..TRIES {
            view.mark_unchanged();
            let turn = self.0.signalling.lock().await;
            let sealed = lock(&self.0.core).seal_signal(chat, data, about);
            let result = match sealed {
                Ok(sealed) => self.0.post.signal(chat, &sealed).await,
                Err(Error::NotInChat) => Err(PostError::Conflict),
                Err(error) => return Err(PostError::Refused(error.to_string())),
            };
            drop(turn);
            match result {
                Err(PostError::Conflict) => {}
                result => return result,
            }
            // The chat has changed, and the loop finds out how.
            lock(&self.0.news).chats = true;
            self.0.wake.notify_one();
            _ = timeout(Duration::from_secs(2), view.changed()).await;
        }
        Err(PostError::Conflict)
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
            self.0.wake.notify_one();
        }
        Ok(())
    }

    /// The chat as it is now. `None` as long as there are letters in it that this device has not opened yet: somebody
    /// may have read a message and answered it, and only the first of the two is known here.
    pub fn up_to_date(&self, chat: Uuid) -> Option<Arc<ChatView>> {
        let mut core = lock(&self.0.core);
        core.has_all_of(chat).then(|| self.0.view.borrow().chat(chat).cloned())?
    }

    /// Pins a chat or mutes it, on all devices of this person.
    pub fn set_options(&self, chat: Uuid, options: ChatOptions) -> Result<(), Error> {
        let mut core = lock(&self.0.core);
        if core.set_options(chat, options)? {
            self.show(&mut core);
            lock(&self.0.news).options.insert(chat, options);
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
            // A child may chat with everybody in a home that may find it, see `Chat::is_locked`.
            news.chats |= changed.concerns(&[CHATS, HOMES, "devices"]);
            news.contacts |= changed.concerns(PEOPLE);
            // Whoever comes into a group or leaves it hears that everything has changed.
            news.groups |= changed.topics.is_none();
            news.archive |= changed.concerns(&[ARCHIVE]);
            news.positions |= changed.concerns(&[POSITIONS]);
            news.signals |= changed.concerns(&[SIGNALS]);
            // The hub may have started again, and it writes no position down.
            news.here |= changed.topics.is_none();
            if news.chats || news.contacts || news.groups || news.archive || news.positions || news.here || news.signals
            {
                self.0.wake.notify_one();
            }
        }
        let topics = changed.topics.iter().flatten().filter_map(|topic| Writing::from_topic(topic));
        for writing in topics.filter(|writing| writing.address != self.0.me) {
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
            all.retain(|writing, _| writing.chat != chat || !senders.contains(&writing.address));
            all.len() != before
        });
    }

    /// Keeps up with the hub, until this device is signed out.
    pub async fn run(&self) {
        tokio::select! {
            () = self.keep_up() => {}
            () = self.let_grow() => {}
        }
    }

    /// Says what this device writes, always the newest and never faster than anybody can see.
    async fn let_grow(&self) {
        loop {
            let (next, is_idle) = {
                let mut growing = lock(&self.0.growing);
                (growing.next(), growing.is_nothing())
            };
            match next {
                Some((chat, letter, data)) => {
                    if let Err(error) = self.signal_about(Some(letter), chat, &data).await {
                        tracing::debug!("An answer could not be shown while it grows: {error}");
                    }
                    sleep(growing::EVERY).await;
                }
                None if is_idle => self.0.grows.notified().await,
                None => _ = timeout(growing::STILL_THERE, self.0.grows.notified()).await,
            }
        }
    }

    async fn keep_up(&self) {
        let mut failures = 0;
        loop {
            match self.round().await {
                Ok(()) => {
                    failures = 0;
                    self.set_online(true);
                    let over = self.until_next_end();
                    let turn = lock(&self.0.core).until_my_turn();
                    tokio::select! {
                        () = self.0.wake.notified() => {}
                        // Nobody else has told a chat what is new about its group.
                        () = sleep(turn.unwrap_or_default()), if turn.is_some() => {
                            lock(&self.0.news).groups = true;
                        }
                        // Nobody else says when the time of a share is up.
                        () = sleep(over) => self.show(&mut lock(&self.0.core)),
                    }
                }
                Err(PostError::SignedOut) => return,
                Err(error) => {
                    tracing::debug!("The chats could not be brought up to date: {error}");
                    self.set_online(false);
                    // Everything has to be looked at again, because nobody knows how far it got.
                    lock(&self.0.news).everything();
                    failures = (failures + 1).min(6);
                    // Whoever hears first that the hub is back wakes this up.
                    let pause = Duration::from_millis(250 << failures);
                    _ = timeout(pause, self.0.wake.notified()).await;
                }
            }
        }
    }

    /// How long until something that is shown is over. Computers that sleep count differently, so it never waits for
    /// long.
    fn until_next_end(&self) -> Duration {
        const LONGEST: Duration = Duration::from_secs(60 * 60);
        let Some(end) = *lock(&self.0.next_end) else { return LONGEST };
        let left = Duration::try_from(end.duration_since(Timestamp::now())).unwrap_or_default();
        (left + Duration::from_millis(5)).min(LONGEST)
    }

    async fn round(&self) -> Result<(), PostError> {
        let News { contacts, groups, mut chats, archive, options, positions, here, ended, signals } =
            std::mem::take(&mut *lock(&self.0.news));
        // First, because somebody may be waiting for an answer.
        let early = if signals { or_without(self.fetch_signals().await)? } else { Vec::new() };
        chats |= !early.is_empty();
        if contacts {
            self.fetch_contacts().await?;
        }
        if groups {
            self.fetch_groups().await?;
            chats |= self.start_chats_of_groups();
        }
        // What the hub says about the chats has to have it already.
        for (chat, options) in options {
            match self.0.post.set_options(chat, options).await {
                Ok(()) | Err(PostError::NotFound | PostError::Away | PostError::Locked | PostError::Refused(_)) => {}
                Err(error) => {
                    lock(&self.0.news).options.entry(chat).or_insert(options);
                    return Err(error);
                }
            }
        }
        if chats {
            self.fetch_chats().await?;
            let ids = lock(&self.0.core).chat_ids();
            for chat in ids {
                self.catch_up(chat).await?;
            }
        }
        // Somebody told a chat about its group before this device heard of it.
        if lock(&self.0.core).is_behind_groups() {
            self.fetch_groups().await?;
        }
        self.pass_on(early);
        self.work_off().await?;
        // After what was said, so that whoever sees that somebody has read a question sees their answer, too.
        let read = lock(&self.0.core).untold_reads();
        for (chat, number) in read {
            match self.0.post.read(chat, number).await {
                Ok(()) | Err(PostError::NotFound | PostError::Away | PostError::Locked) => {}
                Err(error) => return Err(error),
            }
        }
        self.delete_replaced().await?;
        for (chat, share) in ended {
            match self.0.post.end_position(chat, share).await {
                Ok(()) | Err(PostError::NotFound | PostError::Away | PostError::Locked | PostError::Refused(_)) => {}
                Err(error) => {
                    lock(&self.0.news).ended.push((chat, share));
                    return Err(error);
                }
            }
        }
        // Whoever was let in or left out should not have to wait until this device moves.
        let is_told = {
            let (core, told) = (lock(&self.0.core), lock(&self.0.told));
            core.shared_from_here().all(|sharing| told.get(&sharing.id) == Some(sharing))
        };
        if here || !is_told {
            or_without(self.tell_position().await)?;
        }
        if chats || contacts || archive {
            or_without(self.read_archive().await)?;
        }
        // A new device only knows from the archive who shares where they are, so this comes after it.
        if positions || chats || contacts || archive {
            or_without(self.fetch_positions().await)?;
        }
        if chats || contacts || groups {
            self.tidy().await?;
        }
        self.put_away().await
    }

    /// Passes on what other devices said. Returns what this device cannot open before it has caught up.
    async fn fetch_signals(&self) -> Result<Vec<SealedSignal>, PostError> {
        let after = *lock(&self.0.signals_after);
        let new = self.0.post.signals(after).await?;
        if let Some(last) = new.last() {
            *lock(&self.0.signals_after) = last.number;
        }
        let mut core = lock(&self.0.core);
        // From the first of these on, so that nothing gets out of order.
        let first = new.iter().position(|signal| core.is_ahead(signal)).unwrap_or(new.len());
        drop(core);
        let mut new = new;
        let early = new.split_off(first);
        self.pass_on(new);
        Ok(early)
    }

    fn pass_on(&self, signals: Vec<SealedSignal>) {
        for sealed in signals {
            let mut core = lock(&self.0.core);
            match core.open_signal(&sealed) {
                Ok(heard) if sealed.about.is_some() => {
                    if let Err(error) = core.hear_growing(&heard) {
                        tracing::warn!("A signal is of no use: {error}");
                    }
                    self.show(&mut core);
                    drop(core);
                    self.stopped_writing(heard.chat, &[heard.from]);
                }
                // Fails if nobody listens, and then it does not matter.
                Ok(heard) => _ = self.0.heard.send(heard),
                Err(error) => tracing::warn!("A signal does not open: {error}"),
            }
        }
    }

    async fn fetch_contacts(&self) -> Result<(), PostError> {
        let mut contacts = self.0.post.contacts().await?;
        let mine = lock(&self.0.core).identity();
        let me = contacts.iter_mut().find(|contact| contact.address == self.0.me);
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

    async fn fetch_groups(&self) -> Result<(), PostError> {
        let groups = self.0.post.groups().await?;
        let mut core = lock(&self.0.core);
        internal(core.set_groups(groups))?;
        self.show(&mut core);
        Ok(())
    }

    /// Answers whether there were any to start.
    fn start_chats_of_groups(&self) -> bool {
        let mut core = lock(&self.0.core);
        let groups = core.groups_without_chat();
        for group in &groups {
            if let Err(error) = core.start_group(group, "", &[], true) {
                tracing::warn!("The chat of a group cannot be started: {error}");
            }
        }
        if !groups.is_empty() {
            self.show(&mut core);
        }
        !groups.is_empty()
    }

    async fn fetch_chats(&self) -> Result<(), PostError> {
        let mut chats = self.0.post.chats().await?;
        let mut core = lock(&self.0.core);
        // The hub hears next of what somebody chose while it answered, and until then it says what was before.
        let chosen = lock(&self.0.news).options.clone();
        for chat in &mut chats {
            chat.options = chosen.get(&chat.id).copied().unwrap_or(chat.options);
        }
        internal(core.set_chats(chats))?;
        self.show(&mut core);
        Ok(())
    }

    /// Brings one chat up to date. A chat that makes no sense must not keep the others from working, and neither must a
    /// home that is away, so only problems with the connection are errors. Answers whether the chat can go on.
    async fn catch_up(&self, chat: Uuid) -> Result<bool, PostError> {
        let mut can_go_on = true;
        for _ in 0..TRIES {
            match self.catch_up_once(chat).await {
                Ok(true) => break,
                Ok(false) => {}
                Err(Trouble::Post(PostError::NotFound)) => {
                    // Taken out a moment ago.
                    self.fetch_chats().await?;
                    break;
                }
                Err(Trouble::Post(PostError::Away | PostError::Locked)) => {
                    can_go_on = false;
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
        Ok(can_go_on)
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
                Err(error) => {
                    lock(&self.0.core).not_started(chat, error == PostError::Locked)?;
                    return Err(error.into());
                }
            }
            self.fetch_chats().await?;
            return Ok(false);
        }
        let Some(hub) = &row.hub else { return Ok(true) };
        if hub.is_locked {
            return Err(Trouble::Post(PostError::Locked));
        }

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
            let mut core = lock(&self.0.core);
            if core.is_behind(chat) {
                return Ok(true);
            }
            core.lose_track(chat)?;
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
                        lock(&self.0.core).give_up_change(chat)?;
                    }
                    return Err(error.into());
                }
            }
        }
        let mut cursor = row.cursor;
        while cursor < last {
            let letters = post.letters(chat, cursor).await?;
            let Some(newest) = letters.last() else { break };
            cursor = newest.number;
            let mut core = lock(&self.0.core);
            let taken = core.take(chat, letters);
            self.show(&mut core);
            match taken {
                Err(Error::StartOver) => {
                    core.lose_track(chat)?;
                    return Ok(false);
                }
                Ok(senders) => self.stopped_writing(chat, &senders),
                Err(error) => return Err(error.into()),
            }
        }
        if row.changing.is_some() {
            self.fetch_chats().await?;
        }
        let mut core = lock(&self.0.core);
        if !core.is_in_step(chat) {
            core.lose_track(chat)?;
            return Ok(false);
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
                let can_go_on = self.catch_up(chat).await?;
                if !can_go_on || !lock(&self.0.core).is_in(chat) {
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
                        // The hub says when it is worth another try.
                        Err(PostError::Away | PostError::Locked) => _ = stuck.insert(chat),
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
                        Ok(true) => {
                            if !self.catch_up(chat).await? {
                                stuck.insert(chat);
                            }
                        }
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

    /// Has the hub delete photos of this person that others took the place of.
    async fn delete_replaced(&self) -> Result<(), PostError> {
        let replaced = std::mem::take(&mut lock(&self.0.core).replaced);
        for (place, (chat, file)) in replaced.iter().enumerate() {
            match self.0.post.delete_file(*chat, *file).await {
                // Another device of this person may have been faster.
                Ok(()) | Err(PostError::NotFound | PostError::Away | PostError::Locked | PostError::Refused(_)) => {}
                Err(error) => {
                    lock(&self.0.core).replaced.extend(&replaced[place..]);
                    return Err(error);
                }
            }
        }
        Ok(())
    }

    async fn fetch_positions(&self) -> Result<(), PostError> {
        if !lock(&self.0.core).sharing().any(|sharing| sharing.can_see) {
            return Ok(());
        }
        let sealed = self.0.post.positions().await?;
        let mut core = lock(&self.0.core);
        for sealed in sealed {
            match core.open_position(&sealed) {
                Ok(Some(position)) => {
                    self.0.positions.send_modify(|all| {
                        all.insert(sealed.share, position);
                    });
                }
                Ok(None) => {}
                // Such as one with a new key, whose letter is not here yet. It is looked at again when that comes.
                Err(error) => tracing::debug!("A position does not open: {error}"),
            }
        }
        Ok(())
    }

    /// Says where this device is to those who may know.
    async fn tell_position(&self) -> Result<(), PostError> {
        let Some(position) = *lock(&self.0.here) else { return Ok(()) };
        let mut shares: Vec<(Uuid, Uuid)> =
            lock(&self.0.core).shared_from_here().map(|sharing| (sharing.chat, sharing.id)).collect();
        // Only what arrived counts, so that everything else goes out again as soon as something changes.
        let mut told = HashMap::new();
        for _ in 0..TRIES {
            let mut has_new_keys = false;
            for (chat, share) in &shares {
                match lock(&self.0.core).renew_share(*chat, *share) {
                    Ok(is_new) => has_new_keys |= is_new,
                    Err(error) => tracing::warn!("A share cannot get a new key: {error}"),
                }
            }
            if has_new_keys {
                self.work_off().await?;
            }
            let mut again = Vec::new();
            for (chat, share) in shares {
                let sealed = {
                    let mut core = lock(&self.0.core);
                    let sharing = core.shared_from_here().find(|sharing| sharing.id == share).cloned();
                    core.seal_position(chat, share, &position).map(|sealed| (sealed, sharing))
                };
                let (sealed, sharing) = match sealed {
                    Ok(sealed) => sealed,
                    Err(error) => {
                        tracing::debug!("There is no position to send to chat {chat}: {error}");
                        continue;
                    }
                };
                match self.0.post.put_position(chat, share, &sealed).await {
                    Ok(()) => {
                        told.insert(share, sharing);
                        // It may have ended while this was on its way.
                        let core = lock(&self.0.core);
                        if core.shared_from_here().any(|sharing| sharing.id == share) {
                            self.0.positions.send_modify(|all| {
                                all.insert(share, position);
                            });
                        }
                    }
                    // It has ended, or this person was taken out. The letter about that is on its way.
                    Err(PostError::NotFound) => {}
                    // The next one may arrive, and nobody needs this one then.
                    Err(PostError::Away | PostError::Locked) => _ = told.insert(share, sharing),
                    Err(PostError::Conflict) => {
                        self.fetch_chats().await?;
                        self.catch_up(chat).await?;
                        again.push((chat, share));
                    }
                    Err(PostError::Refused(why)) => {
                        tracing::warn!("The hub refused a position: {why}");
                        told.insert(share, sharing);
                    }
                    Err(error) => return Err(error),
                }
            }
            shares = again;
            if shares.is_empty() {
                break;
            }
        }
        *lock(&self.0.told) = told.into_values().flatten().map(|sharing| (sharing.id, sharing)).collect();
        // The chat changes all the time. A moment later there is another chance.
        if shares.is_empty() { Ok(()) } else { Err(PostError::Conflict) }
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
            let more = page.more;
            let mut core = lock(&self.0.core);
            if internal(core.read_archive(page))? {
                lock(&self.0.news).chats = true;
                self.0.wake.notify_one();
            }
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

/// Homes bring the hub and the apps up to date at different times. What this hub does not have yet is left out, and
/// everything else goes on.
fn or_without<T: Default>(result: Result<T, PostError>) -> Result<T, PostError> {
    result.or_else(|error| match error {
        PostError::NotFound | PostError::Refused(_) => {
            tracing::warn!("The hub does not have something this app asked for: {error}");
            Ok(T::default())
        }
        error => Err(error),
    })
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
