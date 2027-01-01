//! Everything the harness has about one account: its databases, the work going on, and the apps that watch.

use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, atomic::AtomicBool},
};

use hub_home::{Home, HomeError, PrivateHome, RestorePoints};
use hub_index::Audience;
use hub_jobs::Jobs;
use hub_live::{Listening, To};
use hub_protocol::{
    self as protocol,
    ai::{
        AiChoice, AiEvent, AiUse, AutonomySettings, Conversation, ConversationKind, Draft, MODELS, Queued, SCHEDULES,
        computer::{CommandState, RunningCommand},
        computers::Step,
        handling::CameFrom,
    },
    changes::CHANGES,
};
use parking_lot::{Mutex, RwLock};
use tokio::{
    sync::{Notify, broadcast, watch},
    task::{JoinHandle, JoinSet},
};
use uuid::Uuid;

use crate::{
    Shared,
    books::{Books, Letter},
    chat::Chat,
    clock,
    computers::Computers,
    documents, filing,
    groups::{Group, Groups},
    handling, happenings, ideas, initiative, judging, minutes,
    own::Own,
    put_away,
    recorder::Running,
    settings::Wishes,
    standing,
    standins::Candidate,
    team::Story,
    tidy, timer,
    tools::served,
    work,
};

const MOST_COMMANDS: usize = 200;

/// A database the AI may work in, and the way back when something goes wrong in it.
#[derive(Clone)]
pub struct Space {
    pub home: Home,
    pub restore_points: RestorePoints,
}

impl From<PrivateHome> for Space {
    fn from(private: PrivateHome) -> Self {
        Self { home: private.home, restore_points: private.restore_points }
    }
}

/// Who the AI works for. A chat between people is like an account of its own: it has its own books and its own private
/// database, and what belongs to one of the people in it is out of reach.
pub enum WorksFor {
    Person {
        /// The account, which decides what is within reach.
        user: Uuid,
        person: Uuid,
    },
    Chat(Arc<Chat>),
    /// Everybody at home and nobody in particular, to keep the wiki of the family. It knows what everybody may know.
    Home,
    /// Some of the people at home, to keep the wiki that they share. It knows what is in their group and what everybody may
    /// know. Nobody talks to it, and it tells nobody anything.
    Group(Group),
}

pub struct Account {
    /// Under which id it hears what is new, and for whom.
    ears: (Uuid, Option<Uuid>),
    pub works_for: WorksFor,
    pub hub: Arc<Shared>,
    pub books: Books,
    pub home: Space,
    pub private: Space,
    /// What this person shares with only some of the people at home.
    pub groups: Groups,
    /// The models that this person pays for themselves. Only for a person.
    pub own: Option<Arc<Own>>,
    pub schedules_changed: Notify,
    /// Something is written down that a conversation may wait for.
    pub something_happened: Notify,
    /// Something came in that the AI handles, or it is done with something.
    pub something_arrived: Notify,
    /// Something came in that can be a long document, see [`documents`].
    pub something_to_read: Notify,
    /// Somebody has said something, or written it for everyone at home.
    pub somebody_spoke: Notify,
    /// What needs a task may be different now for another reason than that somebody changed their instructions.
    pub instructions_changed: Notify,
    /// Held while the tasks and the instructions that they come from are changed, see [`crate::standing`].
    pub standing: tokio::sync::Mutex<()>,
    /// Held while it looks for something to do that nobody has asked for.
    pub looking_around: tokio::sync::Mutex<()>,
    /// What this person has chosen, as it is in the books.
    pub autonomy: RwLock<AutonomySettings>,
    /// Whether it belongs to a child, as of the last look, see [`crate::children`].
    pub is_a_childs: AtomicBool,
    events: broadcast::Sender<AiEvent>,
    /// The conversations that somebody has in front of them, for each device with one.
    in_view: Mutex<HashMap<Uuid, Vec<Uuid>>>,
    /// The devices with an open app, and how many connections each of them has.
    listening: Mutex<HashMap<Uuid, usize>>,
    /// What conversations wait for, as the apps have heard it.
    pub questions: Mutex<HashMap<Uuid, Option<String>>>,
    workers: Mutex<HashMap<Uuid, Worker>>,
    drafts: Mutex<HashMap<Uuid, Draft>>,
    /// What was done in the conversations that somebody looks at as a whole.
    pub stories: Mutex<HashMap<Uuid, Story>>,
    pub computers: Computers,
    /// What the calls that run right now have done so far.
    pub running: Running,
    /// Calls that wait for an answer while an older connector waits on its connection, see [`hub_connectors::Then::Open`].
    pub open_calls: Mutex<HashMap<Uuid, hub_connectors::Open>>,
    /// Whether somebody asked for what a connector is about to send, by what was asked about it.
    pub judged_requests: Mutex<HashMap<String, bool>>,
    /// The calls for which somebody signs in to a website right now, by the website.
    pub signing_in: Mutex<HashMap<Uuid, Uuid>>,
    /// The hub signs in to one website after the other when it does that without them.
    pub signs_in_alone: tokio::sync::Mutex<()>,
    /// Which steps on websites need a yes, by what was asked about them.
    pub judged_steps: Mutex<HashMap<String, crate::tools::Counts>>,
    /// Commands that run on people's computers, with the device they run on.
    commands: Mutex<Vec<RunningCommand>>,
    background: Mutex<Option<Jobs>>,
    /// Short work that nobody waits for, such as naming a conversation.
    beside: Mutex<JoinSet<()>>,
}

/// An app that listens. Without a connection it cannot say that nobody looks at anything there any more.
pub struct Listener {
    account: Arc<Account>,
    device: Uuid,
}

impl Listener {
    pub fn new(account: Arc<Account>, device: Uuid) -> Self {
        *account.listening.lock().entry(device).or_default() += 1;
        Self { account, device }
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.account.looks_at(self.device, Vec::new());
        // One that comes back does so before the hub notices that it was gone.
        let mut listening = self.account.listening.lock();
        let left = listening.get(&self.device).map_or(0, |connections| connections - 1);
        match left {
            0 => listening.remove(&self.device),
            left => listening.insert(self.device, left),
        };
    }
}

/// The task that works on one conversation. There is never more than one, so nothing has to be locked.
struct Worker {
    news: watch::Sender<()>,
    task: Option<JoinHandle<()>>,
}

impl Account {
    pub fn new(
        ears: (Uuid, Option<Uuid>),
        works_for: WorksFor,
        hub: Arc<Shared>,
        books: Books,
        private: Space,
        groups: Groups,
        own: Option<Arc<Own>>,
    ) -> Arc<Self> {
        let account = Arc::new(Self {
            home: match &works_for {
                // With guests around, there is no way to the data of the home at all.
                WorksFor::Chat(chat) if chat.has_guests() => private.clone(),
                _ => hub.home.clone(),
            },
            ears,
            works_for,
            hub,
            books,
            private,
            groups,
            own,
            schedules_changed: Notify::new(),
            instructions_changed: Notify::new(),
            standing: tokio::sync::Mutex::default(),
            something_happened: Notify::new(),
            something_arrived: Notify::new(),
            something_to_read: Notify::new(),
            somebody_spoke: Notify::new(),
            looking_around: tokio::sync::Mutex::default(),
            autonomy: RwLock::default(),
            is_a_childs: AtomicBool::default(),
            events: broadcast::channel(1024).0,
            in_view: Mutex::default(),
            listening: Mutex::default(),
            questions: Mutex::default(),
            workers: Mutex::default(),
            drafts: Mutex::default(),
            stories: Mutex::default(),
            computers: Computers::default(),
            running: Running::default(),
            open_calls: Mutex::default(),
            judged_requests: Mutex::default(),
            signing_in: Mutex::default(),
            signs_in_alone: tokio::sync::Mutex::default(),
            judged_steps: Mutex::default(),
            commands: Mutex::default(),
            background: Mutex::default(),
            beside: Mutex::default(),
        });
        // The page of the app that shows what they do.
        const PAGE: &str = "Assistant";
        let mut jobs = Jobs::new(&account.hub.crashes);
        jobs.keep(PAGE, account.clone(), timer::run);
        jobs.keep(PAGE, account.clone(), happenings::run);
        jobs.keep(PAGE, account.clone(), handling::run);
        jobs.keep(PAGE, account.clone(), standing::run);
        jobs.keep(PAGE, account.clone(), initiative::run);
        jobs.keep(PAGE, account.clone(), tidy::run);
        jobs.keep(PAGE, account.clone(), documents::run);
        jobs.keep(PAGE, account.clone(), filing::run);
        jobs.keep(PAGE, account.clone(), judging::run);
        jobs.keep(PAGE, account.clone(), minutes::run);
        jobs.keep(PAGE, account.clone(), served::run);
        *account.background.lock() = Some(jobs);
        account
    }

    /// Hears of changes in everything that this account can read.
    pub fn news(&self) -> Listening {
        let (id, person) = self.ears;
        self.hub.live.listen(id, person)
    }

    /// The database that everyone who can see this has in common. Fails for a group that the person is not in.
    pub async fn space(&self, audience: protocol::Audience) -> Result<Space, HomeError> {
        match audience {
            protocol::Audience::Home => Ok(self.home.clone()),
            protocol::Audience::Private => Ok(self.private.clone()),
            protocol::Audience::Circle(id) => self.groups.open(id).await,
        }
    }

    /// Every database that it can write to, with who sees what is in there. The one of the family is only there once, also
    /// for whoever works for all of them.
    pub async fn databases(&self) -> Result<Vec<(protocol::Audience, Home)>, HomeError> {
        use protocol::Audience;
        let mut all = vec![(Audience::Home, self.home.home.clone())];
        match &self.works_for {
            WorksFor::Home => {}
            WorksFor::Group(group) => all.push((Audience::Circle(group.id()), self.private.home.clone())),
            WorksFor::Person { .. } | WorksFor::Chat(_) => all.push((Audience::Private, self.private.home.clone())),
        }
        for group in self.groups.all() {
            all.push((Audience::Circle(group.id), self.groups.open(group.id).await?.home));
        }
        Ok(all)
    }

    /// The name of the person it works for.
    pub async fn whom(&self) -> Result<String, HomeError> {
        let person = match &self.works_for {
            WorksFor::Person { person, .. } => self.home.home.person(*person).await?,
            WorksFor::Chat(_) | WorksFor::Home | WorksFor::Group(_) => None,
        };
        let name = person.map(|person| person.name).filter(|name| !name.trim().is_empty());
        Ok(name.unwrap_or_else(|| "the person".into()))
    }

    /// The one account that it works for, if it is one.
    pub fn user(&self) -> Option<Uuid> {
        match self.works_for {
            WorksFor::Person { user, .. } => Some(user),
            WorksFor::Chat(_) | WorksFor::Home | WorksFor::Group(_) => None,
        }
    }

    /// Lets the apps show again what was changed, for what is not in the databases of the home. Those say it themselves.
    pub fn show_changes(&self) {
        let to = match self.works_for {
            WorksFor::Person { user, .. } => To::User(user),
            WorksFor::Chat(_) | WorksFor::Home | WorksFor::Group(_) => To::Everyone,
        };
        self.hub.live.tell(to, CHANGES);
    }

    pub fn chat(&self) -> Option<&Arc<Chat>> {
        match &self.works_for {
            WorksFor::Chat(chat) => Some(chat),
            WorksFor::Person { .. } | WorksFor::Home | WorksFor::Group(_) => None,
        }
    }

    /// Goes on with what was not finished when the hub was switched off.
    pub async fn resume(self: &Arc<Self>) -> sqlx::Result<()> {
        self.books.note_restore(&self.hub.era).await?;
        let open: Vec<Uuid> = sqlx::query_scalar(
            "select conversation_id from runs where state = 'working'
             union select conversation_id from inbox where not quiet
             union select conversation_id from calls where waits_for->>'type' = 'computer'",
        )
        .fetch_all(&self.books.pool)
        .await?;
        for conversation in open {
            self.nudge(conversation);
        }
        if self.has_work_on_the_hub().await? {
            self.wake_the_hub();
        }
        Ok(())
    }

    /// Something in the books of this conversation is new. Wakes up whoever works on it, or starts to.
    pub fn nudge(self: &Arc<Self>, conversation: Uuid) {
        if self.hub.is_stopping() {
            return; // It is written down and happens after the next start.
        }
        let mut workers = self.workers.lock();
        if let Some(worker) = workers.get(&conversation) {
            worker.news.send_replace(());
            return;
        }
        let (news, seen) = watch::channel(());
        workers.insert(conversation, Worker { news, task: None });
        // Holding the lock until the handle is stored, so the task cannot end before that.
        let account = self.clone();
        let task = tokio::spawn(async move { account.work_on(conversation, seen).await });
        if let Some(worker) = workers.get_mut(&conversation) {
            worker.task = Some(task);
        }
    }

    /// Tells when there is something new for a conversation that is at work.
    pub fn news_in(&self, conversation: Uuid) -> Option<watch::Receiver<()>> {
        self.workers.lock().get(&conversation).map(|worker| worker.news.subscribe())
    }

    async fn work_on(self: Arc<Self>, conversation: Uuid, mut news: watch::Receiver<()>) {
        loop {
            news.mark_unchanged();
            work::work(&self, conversation, &mut news).await;
            self.drafts.lock().remove(&conversation);
            // Under the lock, so that news cannot get lost between looking and leaving.
            let mut workers = self.workers.lock();
            if self.hub.is_stopping() || !news.has_changed().unwrap_or(false) {
                workers.remove(&conversation);
                return;
            }
        }
    }

    /// Lets tools that are running finish for a moment. Everything else goes on after the next start.
    pub async fn stop(&self) {
        let jobs = self.background.lock().take();
        if let Some(jobs) = jobs {
            jobs.stop().await;
        }
        let tasks: Vec<_> = self
            .workers
            .lock()
            .values_mut()
            .filter_map(|worker| {
                worker.news.send_replace(());
                worker.task.take()
            })
            .collect();
        for task in &tasks {
            let stop = task.abort_handle();
            tokio::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_secs(5)).await;
                stop.abort();
            });
        }
        futures::future::join_all(tasks).await;
        // A moment is enough for most of it, and then its cost is written down as well. The rest ends here.
        let mut beside = std::mem::take(&mut *self.beside.lock());
        let ended = async { while beside.join_next().await.is_some() {} };
        let _ = tokio::time::timeout(std::time::Duration::from_secs(5), ended).await;
        if let Some(works) = self.computers.the_hub_works.lock().take() {
            works.abort();
        }
    }

    /// Does something that nobody waits for. The hub still knows of it when it stops.
    pub fn beside(&self, work: impl Future<Output = ()> + Send + 'static) {
        let mut beside = self.beside.lock();
        while beside.try_join_next().is_some() {}
        beside.spawn(work);
    }

    pub fn emit(&self, event: AiEvent) {
        if let (AiEvent::SchedulesChanged, WorksFor::Person { user, .. }) = (&event, &self.works_for) {
            // Not only the page of the tasks shows them.
            self.hub.live.tell(To::User(*user), SCHEDULES);
        }
        let _ = self.events.send(event);
    }

    /// Remembers a permission, for one conversation or for good.
    pub async fn allow(&self, key: &str, talk: Option<Uuid>) -> sqlx::Result<()> {
        self.books.allow(key, talk).await?;
        if talk.is_none() {
            self.emit(AiEvent::PermissionsChanged);
        }
        Ok(())
    }

    /// Takes back what was allowed for good.
    pub async fn disallow(&self, key: &str) -> sqlx::Result<()> {
        self.books.disallow(key).await?;
        self.emit(AiEvent::PermissionsChanged);
        Ok(())
    }

    /// There are other models now, or this person has chosen another one.
    pub fn models_changed(&self, event: AiEvent) {
        self.hub.files.judge_changed();
        self.show_models(event);
    }

    /// Lets the apps show which models they use now, and how.
    pub fn show_models(&self, event: AiEvent) {
        self.emit(event);
        if let WorksFor::Person { user, .. } = self.works_for {
            self.hub.live.tell(To::User(user), MODELS);
        }
    }

    pub fn listen(&self) -> broadcast::Receiver<AiEvent> {
        self.events.subscribe()
    }

    /// Waits as long as there is no model. Looks again now and then, because not everything that brings one says so.
    pub async fn until_there_is_a_model(&self, every: std::time::Duration) {
        let mut events = self.listen();
        while self.models().is_empty() {
            // Everybody hears when somebody has chosen one.
            let _ = tokio::time::timeout(every, events.recv()).await;
        }
    }

    /// Whether the app is open on this device.
    pub fn is_listening(&self, device: Uuid) -> bool {
        self.listening.lock().contains_key(&device)
    }

    /// What somebody has in front of them on a device from now on.
    pub fn looks_at(&self, device: Uuid, conversations: Vec<Uuid>) {
        let mut in_view = self.in_view.lock();
        match conversations.is_empty() {
            true => in_view.remove(&device),
            false => in_view.insert(device, conversations),
        };
    }

    /// Whether this person has the conversation in front of them, so that nobody has to tell them what happens there. An
    /// app that is only open says nothing about that: it goes on without a window.
    pub fn is_in_view(&self, conversation: Uuid) -> bool {
        self.in_view.lock().values().flatten().any(|seen| *seen == conversation)
    }

    pub fn show(&self, conversation: Conversation) {
        self.asks(&conversation);
        self.is_used(&conversation);
        self.emit(AiEvent::Conversation { conversation });
    }

    pub async fn show_queue(&self, conversation: Uuid) -> sqlx::Result<()> {
        self.emit(AiEvent::Queued { conversation, queued: self.queued(conversation).await? });
        Ok(())
    }

    /// What people wrote and the AI has not seen yet.
    pub async fn queued(&self, conversation: Uuid) -> sqlx::Result<Vec<Queued>> {
        Ok(queued(self.books.letters(conversation).await?))
    }

    /// Tells the person something that they find nowhere else.
    pub async fn notify(&self, conversation: Option<Uuid>, title: &str, text: &str, urgent: bool) -> sqlx::Result<()> {
        self.tell(conversation, None, title, text, urgent, false).await
    }

    /// Tells the person about something that came in.
    pub async fn notify_about(
        &self,
        conversation: Option<Uuid>,
        about: CameFrom,
        title: &str,
        text: &str,
        urgent: bool,
    ) -> sqlx::Result<()> {
        self.tell(conversation, Some(about), title, text, urgent, false).await
    }

    /// Tells the person that there is something new in a conversation, such as an answer.
    pub async fn point_to(&self, conversation: Uuid, title: &str, text: &str, urgent: bool) -> sqlx::Result<()> {
        self.tell(Some(conversation), None, title, text, urgent, true).await
    }

    async fn tell(
        &self,
        conversation: Option<Uuid>,
        about: Option<CameFrom>,
        title: &str,
        text: &str,
        urgent: bool,
        repeats: bool,
    ) -> sqlx::Result<()> {
        if let Some(chat) = self.chat() {
            chat.say(format!("**{title}**\n\n{text}").into());
            return Ok(());
        }
        match self.works_for {
            WorksFor::Home => return self.tell_the_household(conversation, title, text, urgent).await,
            WorksFor::Group(_) => return Ok(()),
            WorksFor::Person { .. } | WorksFor::Chat(_) => {}
        }
        // People find what a helper did in the chat that it works for. A question or an answer to them stands with the helper.
        let conversation = match conversation {
            Some(id) if !repeats => self.books.talk(id).await?.map(|talk| talk.whole()),
            conversation => conversation,
        };
        let notification = self.books.notify(conversation, about, title, text, urgent, repeats).await?;
        self.emit(AiEvent::Notification { notification });
        Ok(())
    }

    /// Tells those at home whom an idea is for. Its conversation is not in their books.
    async fn tell_the_household(
        &self,
        conversation: Option<Uuid>,
        title: &str,
        text: &str,
        urgent: bool,
    ) -> sqlx::Result<()> {
        let who: Option<Vec<Uuid>> = sqlx::query_scalar("select who from ideas where conversation_id = $1")
            .bind(conversation)
            .fetch_optional(&self.books.pool)
            .await?;
        let accounts = self.hub.post.accounts_of(&who.unwrap_or_default()).await.unwrap_or_else(|error| {
            tracing::warn!("Nobody at home hears what the assistant wants to tell: {error:#}");
            Vec::new()
        });
        for account in accounts {
            let notification = account.books.notify(None, None, title, text, urgent, false).await?;
            account.emit(AiEvent::Notification { notification });
        }
        Ok(())
    }

    /// Who works on this conversation, the chosen model first.
    pub async fn line(&self, talk: &Conversation) -> sqlx::Result<Vec<Candidate>> {
        let what = match self.work_of(talk) {
            AiUse::Tasks if ideas::is_simple_to_carry_out(self, talk).await? => AiUse::Suggestions,
            what => what,
        };
        self.line_in(talk, what).await
    }

    /// Who writes what goes on without the AI once it is done, such as an automation.
    pub async fn line_to_build(&self, talk: &Conversation) -> sqlx::Result<Vec<Candidate>> {
        self.line_in(talk, AiUse::Building).await
    }

    /// Who does small jobs around this conversation, such as finding a title for it.
    pub async fn small_line(&self, talk: &Conversation) -> sqlx::Result<Vec<Candidate>> {
        self.line_in(talk, AiUse::Small).await
    }

    pub async fn line_in(&self, talk: &Conversation, what: AiUse) -> sqlx::Result<Vec<Candidate>> {
        let reader = self.chosen_for_websites(talk.id).await?;
        // Nobody else gets to read what was meant for one that is gone.
        if reader.is_some_and(|name| !self.models().iter().any(|one| one.choice.name == name)) {
            return Ok(Vec::new());
        }
        let line = self.hub.settings.line(what, &self.wishes_in(talk).await?);
        // Whoever chooses another one for a conversation lets it read what is there.
        if talk.model.is_none() && put_away::is_about_files(self, talk).await? {
            return Ok(put_away::allowed(self, line));
        }
        Ok(line)
    }

    /// Who outside of the home reads what comes up in this conversation, such as `Claude`. None if it stays at home.
    /// `chosen` is the AI that goes on with it, if that is another one than now.
    pub async fn reads_outside(&self, talk: &Conversation, chosen: Option<String>) -> sqlx::Result<Option<String>> {
        let line = match chosen {
            Some(name) => {
                self.hub.settings.line(self.work_of(talk), &Wishes { model: Some(name), ..self.without_wishes() })
            }
            None => self.line(talk).await?,
        };
        Ok(line.into_iter().find(|one| !one.choice.at_home).map(|one| one.choice.provider))
    }

    /// Who does this kind of work outside of a conversation.
    pub async fn line_for(&self, what: AiUse) -> sqlx::Result<Vec<Candidate>> {
        Ok(self.hub.settings.line(what, &self.wishes().await?))
    }

    /// The same if it has to be this model, or one that may step in for it.
    pub fn line_of(&self, what: AiUse, model: String) -> Vec<Candidate> {
        self.hub.settings.line(what, &Wishes { model: Some(model), ..self.without_wishes() })
    }

    pub fn work_of(&self, talk: &Conversation) -> AiUse {
        if self.chat().is_some() { AiUse::Messages } else { talk.work() }
    }

    /// What somebody chose. A conversation can have a model of its own, which goes before everything else, except for the
    /// one that was chosen for a website that was used there.
    pub async fn wishes_in(&self, talk: &Conversation) -> sqlx::Result<Wishes> {
        let all = self.wishes().await?;
        let effort = talk.effort.or(all.effort);
        if let Some(name) = self.chosen_for_websites(talk.id).await? {
            return Ok(Wishes { model: Some(name), for_all: true, effort, ..self.without_wishes() });
        }
        Ok(match talk.model.clone() {
            Some(name) => {
                let for_all = self.is_chosen_for(talk).await?;
                Wishes { model: Some(name), for_all, effort, ..self.without_wishes() }
            }
            None => Wishes { effort, ..all },
        })
    }

    /// Whether somebody chose the model of this conversation. A helper always has one, mostly that of the conversation which
    /// it works for.
    async fn is_chosen_for(&self, talk: &Conversation) -> sqlx::Result<bool> {
        if talk.kind != ConversationKind::Helper {
            return Ok(true);
        }
        let whole = self.books.talk(self.books.whole(talk.id).await?).await?;
        Ok(whole.is_some_and(|whole| whole.shown.model.is_some()))
    }

    pub async fn wishes(&self) -> sqlx::Result<Wishes> {
        // The books of a chat are new whenever somebody joins, and what people chose for it stays.
        if let Some(chat) = self.chat() {
            return Ok(chat.room().wish.into());
        }
        let (model, uses, effort) = self.books.wishes().await?;
        Ok(Wishes { model, uses, effort, ..self.without_wishes() })
    }

    /// What there is for them before they have chosen anything.
    fn without_wishes(&self) -> Wishes {
        let person = match &self.works_for {
            WorksFor::Person { person, .. } => Some(*person),
            WorksFor::Chat(_) | WorksFor::Home | WorksFor::Group(_) => None,
        };
        // Also when the AI wants another model for a part of the work there.
        let stays = self.chat().is_some_and(|chat| chat.room().wish.at_home);
        Wishes { person, stays, own: self.own.clone(), ..Wishes::default() }
    }

    /// All models that somebody can choose from here.
    pub fn models(&self) -> Vec<Candidate> {
        let wishes = self.without_wishes();
        let mut all = self.hub.settings.all_for(&wishes);
        all.retain(|one| one.choice.at_home || !wishes.stays);
        all
    }

    /// Whether whoever chose this model wants what they say to stay at home.
    pub fn is_at_home(&self, name: &str) -> bool {
        self.models().iter().any(|one| one.choice.name == name && one.choice.at_home)
            || self.hub.settings.was_at_home(name, &self.without_wishes())
    }

    /// The model that was chosen for this conversation or for everything, if it ran at home and is gone.
    pub async fn gone_from_home(&self, talk: &Conversation) -> sqlx::Result<Option<String>> {
        let wishes = self.wishes_in(talk).await?;
        Ok(self.hub.settings.gone_from_home(self.work_of(talk), &wishes).map(|(name, _)| name.clone()))
    }

    /// Who goes on for the models that ran at home and are gone.
    pub fn instead(&self) -> BTreeMap<String, Option<AiChoice>> {
        self.hub.settings.instead(&self.without_wishes())
    }

    /// Work that waits for a model tries again, because somebody has changed something about the models.
    pub async fn go_on(self: &Arc<Self>) -> sqlx::Result<()> {
        for conversation in self.books.stop_waiting().await? {
            self.nudge(conversation);
        }
        self.instructions_changed.notify_one();
        Ok(())
    }

    /// Takes the time zone a device says it is in. Windows only knows one for each group of countries, so somebody in Oslo
    /// is in Berlin for it. The name matters, because the AI concludes from it where people are.
    pub async fn set_time_zone(&self, reported: &str) -> anyhow::Result<()> {
        let home = self.home.home.time_zone().await?;
        let zone = home.filter(|home| clock::shows_the_same(home, reported)).unwrap_or_else(|| reported.into());
        Ok(self.books.set_time_zone(&zone).await?)
    }

    /// Where this person's clock is. Until one of their devices has said so, that is where the home is.
    pub async fn time_zone(&self) -> sqlx::Result<String> {
        if let Some(reported) = self.books.time_zone().await? {
            return Ok(reported);
        }
        Ok(self.home_time_zone().await.unwrap_or_else(|| "UTC".into()))
    }

    /// Where the home is, if anybody has said so. What the home does by itself follows that clock.
    pub async fn home_time_zone(&self) -> Option<String> {
        self.home.home.time_zone().await.unwrap_or_else(|error| {
            tracing::warn!("The AI does not know what time it is at home: {error}");
            None
        })
    }

    pub fn schedules_changed(&self) {
        self.schedules_changed.notify_one();
        self.emit(AiEvent::SchedulesChanged);
    }

    /// Whose shelf in the search has what this account keeps.
    pub fn audience(&self) -> Audience {
        match &self.works_for {
            WorksFor::Person { user, .. } => Audience::Own(*user),
            WorksFor::Chat(chat) => Audience::Own(chat.memory()),
            WorksFor::Home => Audience::Home,
            WorksFor::Group(group) => Audience::Own(group.id()),
        }
    }

    /// Something that can be found is new, different or gone. `source` is one of those in [`crate::finds`].
    pub fn changed(&self, source: &'static str, id: Uuid) {
        self.hub.index.changed(source, self.audience(), [id]);
    }

    pub fn draft(&self, conversation: Uuid) -> Option<Draft> {
        self.drafts.lock().get(&conversation).cloned()
    }

    /// Adds to what the AI is writing, for apps that open the conversation in the middle of it.
    pub fn think(&self, conversation: Uuid, text: String) {
        let mut drafts = self.drafts.lock();
        let thinking = &mut drafts.entry(conversation).or_default().thinking;
        let at = thinking.len();
        thinking.push_str(&text);
        // Still under the lock, so that nobody gets the pieces in another order.
        self.emit(AiEvent::Thinking { conversation, at, text });
    }

    pub fn write(&self, conversation: Uuid, text: String) {
        let mut drafts = self.drafts.lock();
        let written = &mut drafts.entry(conversation).or_default().text;
        let at = written.len();
        written.push_str(&text);
        self.emit(AiEvent::Text { conversation, at, text });
    }

    /// The finished answer is in the books.
    pub fn forget_draft(&self, conversation: Uuid) {
        self.drafts.lock().remove(&conversation);
    }

    pub fn drop_draft(&self, conversation: Uuid) {
        if self.drafts.lock().remove(&conversation).is_some() {
            self.emit(AiEvent::DraftDropped { conversation });
        }
    }

    /// How a command is getting on, for everybody who looks at the conversation.
    pub fn command(&self, command: RunningCommand) {
        let mut commands = self.commands.lock();
        let known = commands.len();
        commands.retain(|other| (other.conversation, &other.call) != (command.conversation, &command.call));
        if commands.len() == known || command.state != CommandState::Running {
            self.uses(command.device_id, false);
        }
        // What the AI has waited for stands in the result.
        if command.state == CommandState::Running || command.in_background {
            commands.push(command.clone());
        }
        if commands.len() > MOST_COMMANDS {
            let over = commands.iter().position(|command| command.state != CommandState::Running);
            commands.remove(over.unwrap_or(0));
        }
        // Still under the lock, so that nobody gets them in another order.
        self.emit(AiEvent::Command { command });
    }

    pub fn commands(&self, conversation: Uuid) -> Vec<RunningCommand> {
        self.commands.lock().iter().filter(|command| command.conversation == conversation).cloned().collect()
    }

    /// On which computer something still runs, and for which conversation.
    pub fn where_commands_run(&self) -> Vec<(Uuid, Uuid)> {
        let commands = self.commands.lock();
        let running = commands.iter().filter(|command| command.state == CommandState::Running);
        running.map(|command| (command.device_id, command.conversation)).collect()
    }

    /// A computer that was away says which commands still run there. The others ended when nobody could hear it.
    pub fn commands_that_run(&self, device: Uuid, running: &[Step]) {
        let is_over = |command: &&RunningCommand| {
            let is_it = |step: &Step| step.conversation == command.conversation && step.call == command.call;
            command.device_id == device && command.state == CommandState::Running && !running.iter().any(is_it)
        };
        let over: Vec<_> = self.commands.lock().iter().filter(is_over).cloned().collect();
        for command in over {
            self.command(RunningCommand { state: CommandState::Stopped, ..command });
        }
    }

    pub fn forget_commands(&self, conversation: Uuid) {
        self.commands.lock().retain(|command| command.conversation != conversation);
    }
}

pub fn queued(letters: Vec<Letter>) -> Vec<Queued> {
    let from_people = letters.into_iter().filter(|letter| !letter.notice);
    from_people.map(|letter| Queued { id: letter.id, content: letter.content }).collect()
}
