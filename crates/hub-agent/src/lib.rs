//! The hub's AI at work.
//!
//! Every account has an [`Account`](account::Account) with databases of its own. [`work`] is the loop that lets a
//! model work on a conversation, [`tools`] is what it can do, [`context`] what it gets to see, and [`timer`] wakes it
//! up. [`happenings`] does so when something happens that a conversation waits for. [`books`] is where all of it is written down.

mod account;
mod allowed;
mod answer;
mod backs;
mod begun;
mod books;
mod chat;
mod children;
mod claims;
mod clock;
mod computers;
mod consents;
mod context;
mod copies;
mod deeds;
mod deleted;
mod devices;
mod documents;
mod doubts;
mod engines;
mod filing;
mod finds;
mod folder;
mod groups;
mod guides;
mod handling;
mod happenings;
mod helpers;
mod hidden;
mod ideas;
mod impersonal;
mod initiative;
mod instructions;
mod journal;
mod judging;
mod knowledge;
mod lending;
mod lessons;
mod lookback;
mod mcp;
mod minutes;
mod moving;
mod notes;
mod on_the_hub;
mod own;
mod parcels;
mod people;
mod plans;
mod post;
mod presses;
mod previews;
mod programs;
mod projects;
mod put_away;
mod questions;
mod ready;
mod recorder;
mod routes;
mod saved;
mod secrecy;
mod settings;
mod show;
mod spending;
mod standing;
mod standins;
mod taken_back;
mod tasks;
mod tidy;
mod timer;
mod to_dos;
mod tools;
mod unasked;
mod watching;
mod websites;
mod whereabouts;
mod work;
mod workspace;
mod writing;
mod written;

pub use chat::{Kind, Member, OtherAi, Room, RoomWish, Said, Spoken, TouchError, calls};
pub use deeds::{DEEDS, Deed, Effect, Hands, HubRequest};
pub use handling::Arrival;
pub use happenings::Happening;
pub use journal::Occasion;
pub use mcp::AREA;
pub use minutes::{Amends, Minute, Shown};
pub use on_the_hub::{HubLine, Workroom};
pub use post::{Chats, Line, Listener, Neighbour, SentFile, SharedChat};
pub use routes::{outside_router, router};
pub use whereabouts::Located;
pub use written::{Heard, Wrote};

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use futures::future::BoxFuture;
use hub_accounts::Accounts;
use hub_ai::{Effort, Message, Model, Piece, Price, Reply, Request, Stop, ToolDefinition};
use hub_atlas::Atlas;
use hub_browser::{Browsers, Reach, ThisComputer};
use hub_connectors::Connectors;
use hub_files::Files;
use hub_home::{Home, Journal, PrivateHomes, RestorePoints};
use hub_homes::Homes;
use hub_index::Index;
use hub_internet::Internet;
use hub_jobs::Crashes;
use hub_libraries::Libraries;
use hub_live::Live;
use hub_notice::Notices;
use hub_plugins::Plugins;
use hub_postgres::{AccountDatabases, PerAccount};
use hub_protocol::{
    Audience, Device, Era, PersonSummary,
    ai::{Absence, AiChoice, AiMaySee, AiSees, AiTrouble, AiUse, Autonomy},
};
use hub_safe::Safe;
use hub_screens::Screens;
use hub_source_code::Source;
use hub_to_dos::ToDos;
use hub_wiki::Wikis;
use parking_lot::Mutex;
use tokio::sync::{OnceCell, Semaphore, broadcast, watch};
use uuid::Uuid;

use account::{Account, Space, WorksFor};
use books::Books;
use consents::{Consents, Whose};
use engines::Engines;
use groups::{Group, Groups};
use lending::Lending;
use post::Post;
use settings::{Limits, Settings, Wishes};
use spending::Spending;
use standins::{Candidate, Payer, Standins};
use websites::Seal;
use whereabouts::Whereabouts;

/// What the harness needs from the hub.
pub struct Setup {
    /// Where the choice of models is kept.
    pub settings_file: PathBuf,
    pub era: Era,
    /// Where the keys of the providers are kept.
    pub safe: Safe,
    /// Where people sign in to use a subscription that they have with a provider.
    pub accounts: Accounts,
    pub home: Home,
    pub restore_points: RestorePoints,
    pub databases: AccountDatabases,
    pub private_homes: PrivateHomes,
    /// Where the databases say that something in them has changed.
    pub live: Live,
    /// Where it writes down what the AI does.
    pub journal: Journal,
    /// False lets the AI open web pages on this computer and in the network at home. Only for tests.
    pub only_public_web: bool,
    /// The port of this computer with made-up websites, which the AI may open in any case.
    pub pretend_web: Option<u16>,
    /// Where browsers may leave their things while they run. It is emptied.
    pub browser_folder: PathBuf,
    /// The parts of the hub that fill calendars.
    pub calendar_providers: hub_calendar::Providers,
    /// Which contacts come to events, and what is attached to them and to anything else.
    pub linked: hub_calendar::Linked,
    /// What the AI looks into for the person it works for.
    pub files: Files,
    /// Says in words where something is.
    pub atlas: Atlas,
    /// Whether an account has a mailbox on the hub.
    pub has_mail: HasMail,
    /// Hears of an account whose owner has chosen how much the AI does by itself, in everything or somewhere.
    pub on_levels: OnLevels,
    /// The devices that an account is signed in on.
    pub devices: Devices,
    /// Every account that somebody can sign in to, with the person it belongs to.
    pub owners: Owners,
    /// Everybody whom the home knows, and who looks after whom.
    pub people: People,
    /// The devices of the house, and whatever else plugins can do.
    pub plugins: Plugins,
    /// Servers outside of the home that people let their assistant use.
    pub connectors: Connectors,
    /// The homes that are connected with this one, and what they see here.
    pub homes: Homes,
    /// The pages that people and the AI made.
    pub screens: Screens,
    /// The libraries that programs on devices import.
    pub libraries: Libraries,
    /// Lets the AI work on the hub itself. None if a script can't be shut in here.
    pub workroom: Option<Arc<dyn Workroom>>,
    /// Everything that can be found.
    pub index: Index,
    /// How the hub and the app work, for whoever asks.
    pub source_code: Source,
    /// What everybody knows. The AI writes it, and asks it before every conversation.
    pub wikis: Wikis,
    /// What all parts of the hub noticed for somebody.
    pub notices: Notices,
    /// The lists of what people have to do.
    pub to_dos: ToDos,
    /// Where it says which part of it crashes again and again.
    pub crashes: Crashes,
}

/// Stands for everybody at home where an account would. It is not one, so nobody can sign in with it.
const FAMILY: Uuid = Uuid::from_bytes(*b"the family's hub");

pub type HasMail = Box<dyn Fn(Uuid) -> bool + Send + Sync>;

pub type OnLevels = Box<dyn Fn(Uuid) + Send + Sync>;

pub type Devices = Box<dyn Fn(Uuid) -> BoxFuture<'static, anyhow::Result<Vec<Device>>> + Send + Sync>;

pub type Owners = Box<dyn Fn() -> BoxFuture<'static, anyhow::Result<Vec<(Uuid, Uuid)>>> + Send + Sync>;

pub type People = Box<dyn Fn() -> BoxFuture<'static, anyhow::Result<Vec<PersonSummary>>> + Send + Sync>;

/// What a model said to a part of the hub.
pub struct Answered {
    pub reply: Reply,
    /// The one that answered. The first choice may not have been there.
    pub by: AiChoice,
    /// Under this id people can read what exactly it was asked, see [`Shared::note_request`].
    pub request: Uuid,
    /// What it cost.
    pub dollars: f64,
}

impl AsRef<Reply> for Answered {
    fn as_ref(&self) -> &Reply {
        &self.reply
    }
}

/// What the work for all accounts has in common.
pub struct Shared {
    era: Era,
    settings: Settings,
    spending: Spending,
    /// What the AI may look at without being asked to.
    consents: Consents,
    /// Whoever wants to see what a change leads to waits for a turn, see [`previews`].
    previews: Semaphore,
    /// The models that people brought for themselves.
    own: own::Shelf,
    standins: Standins,
    ready: ready::Ready,
    internet: Internet,
    engines: Engines,
    browsers: Browsers,
    programs: programs::Programs,
    seal: Seal,
    home: Space,
    calendar_providers: hub_calendar::Providers,
    linked: hub_calendar::Linked,
    files: Files,
    has_mail: HasMail,
    /// Hears when somebody has chosen how much the AI does by itself.
    on_levels: OnLevels,
    devices: Devices,
    owners: Owners,
    /// Who may use computers of others.
    lending: Lending,
    people: People,
    atlas: Atlas,
    plugins: Plugins,
    connectors: Connectors,
    homes: Homes,
    screens: Screens,
    workroom: Option<Arc<dyn Workroom>>,
    index: Index,
    source_code: Source,
    wikis: Wikis,
    notices: Notices,
    to_dos: ToDos,
    /// Where people can read what the AI did.
    journal: Journal,
    whereabouts: Whereabouts,
    post: Post,
    hands: deeds::Held,
    /// Tells the apps what is new.
    live: Live,
    /// Deeds that somebody has undone since the hub was started. What is done after that belongs to another one.
    undone: Mutex<HashSet<Uuid>>,
    crashes: Crashes,
    stopping: AtomicBool,
}

impl Shared {
    /// Asks a model, within the limit of the owner, and remembers whether it answered.
    async fn reply(
        &self,
        who: &Candidate,
        request: &Request<'_>,
        mut on_piece: impl FnMut(Piece) + Send,
    ) -> hub_ai::Result<Reply> {
        let _needed = match who.model.is_at_home() {
            true => Some(self.ready.needs(who, request).await),
            false => None,
        };
        // People can see what a step asks a model for, and what that model does.
        let mut recorded = recorder::Request::begin(&who.choice);
        let began = Instant::now();
        let on_piece = |piece| {
            if let Some(recorded) = &mut recorded {
                recorded.hear(&piece);
            }
            on_piece(piece);
        };
        let reply = self.ask(who, request, on_piece).await;
        if let Some(recorded) = recorded {
            let took = began.elapsed().as_millis() as u64;
            let answer = reply.as_ref().map(|reply| (reply, journal::made(who, request, reply.usage, took)));
            recorded.end(request, answer.map_err(ToString::to_string)).await;
        }
        match &reply {
            Ok(_) => self.standins.answered(who),
            Err(error) => self.standins.failed(who, error),
        }
        reply
    }

    async fn ask(
        &self,
        who: &Candidate,
        request: &Request<'_>,
        mut on_piece: impl FnMut(Piece) + Send,
    ) -> hub_ai::Result<Reply> {
        let (spending, limits, person) = self.purse(&who.payer);
        let Payer::Person(own) = &who.payer else {
            return spending.reply((limits, person), &who.model, request, on_piece).await;
        };
        for again in [false, true] {
            let model = Model { endpoint: own.endpoint_of(who, again).await?, ..who.model.clone() };
            match spending.reply((limits, person), &model, request, &mut on_piece).await {
                Err(hub_ai::Error::NotAllowed(_)) if model.endpoint.plan && !again => {}
                reply => return reply,
            }
        }
        unreachable!("the second time is the last")
    }

    /// Why there is no use in asking this one now.
    fn absence(&self, who: &Candidate) -> Option<Absence> {
        let (spending, limits, person) = self.purse(&who.payer);
        let is_too_expensive = || !spending.has_room(&who.model, limits, person);
        self.standins.absence(who).or_else(|| is_too_expensive().then_some(Absence::LimitReached))
    }

    /// Where it is counted what somebody pays, how much that may be, and for whom it is.
    fn purse<'a>(&'a self, payer: &'a Payer) -> (&'a Spending, Limits, Option<Uuid>) {
        match payer {
            Payer::Home(person) => (&self.spending, self.settings.limits(*person), *person),
            Payer::Person(own) => (&own.spending, own.limits(), None),
        }
    }

    /// Asks a model something that takes little thought. Searching the web would tell others what is in the request.
    async fn ask_once(
        &self,
        line: Vec<Candidate>,
        occasion: &Occasion,
        request: Request<'_>,
    ) -> Result<Answered, AskError> {
        let at_ease =
            |one: Candidate| Candidate { model: Model { effort: Effort::Low, web_search: false, ..one.model }, ..one };
        let line: Vec<_> = line.into_iter().map(at_ease).collect();
        let (who, reply, request) = self.reply_in_turn(&line, occasion, &request).await?;
        let dollars = hub_ai::cost(&who.model, reply.usage);
        Ok(Answered { reply, by: who.choice, request, dollars })
    }

    /// Asks one after the other until somebody answers, for jobs that nobody watches. When none of them is there, the
    /// first one says what is wrong, after a second try if that usually passes. People can read what it was for, and exactly
    /// what was asked.
    async fn reply_in_turn(
        &self,
        line: &[Candidate],
        occasion: &Occasion,
        request: &Request<'_>,
    ) -> Result<(Candidate, Reply, Uuid), AskError> {
        let mut failed = HashSet::new();
        let mut problem = AskError::NoModel;
        let mut has_waited = false;
        loop {
            let absence = |candidate: &Candidate| match failed.contains(&candidate.choice.name) {
                true => Some(Absence::Failed),
                false => self.absence(candidate),
            };
            let who = match standins::next(line, absence, |_| true) {
                Some(turn) => turn.who,
                None if failed.is_empty() && !line.is_empty() => &line[0],
                None => {
                    if let Some(moment) = a_moment(&problem).filter(|_| !has_waited) {
                        tokio::time::sleep(moment).await;
                        has_waited = true;
                        failed.clear();
                        continue;
                    }
                    // Without any model, nothing was tried.
                    if !line.is_empty() {
                        self.note_problem(occasion, problem.to_string()).await;
                    }
                    return Err(problem);
                }
            };
            match self.reply_and_note(who, occasion, request).await {
                Ok((reply, request)) => return Ok((who.clone(), reply, request)),
                Err(error) => problem = error.into(),
            }
            failed.insert(who.choice.name.clone());
        }
    }

    /// Also says under which id people can read what the model was asked.
    async fn reply_and_note(
        &self,
        who: &Candidate,
        occasion: &Occasion,
        request: &Request<'_>,
    ) -> hub_ai::Result<(Reply, Uuid)> {
        let began = Instant::now();
        let reply = self.reply(who, request, |_| {}).await?;
        let made = journal::made(who, request, reply.usage, began.elapsed().as_millis() as u64);
        let id = self.note_request(occasion, request, &reply, made).await;
        Ok((reply, id))
    }

    /// One short answer. A model at home gives it at once instead of thinking for minutes. Small ones decide worse if they
    /// have to give a reason first. An answer that finds no end is none, and that must never pass for “no” or for “nothing”.
    async fn few_words(
        &self,
        line: &[Candidate],
        job: &'static str,
        occasion: &Occasion,
        system: &str,
        asks: impl Into<Asks>,
    ) -> Result<String, AskError> {
        let Asks { question, among } = asks.into();
        let reply = self.a_few_words(line, job, occasion, system, std::slice::from_ref(&question)).await?;
        let answer = reply.text().trim().to_owned();
        if among.is_empty() {
            return Ok(answer);
        }
        if let Some(word) = the_word(&answer, among) {
            return Ok(word.into());
        }
        // It has made up its mind and only not said it in the way that it should.
        let again = Message::user(format!("Say that with one of these words and nothing else: {}", among.join(", ")));
        let messages = [question, Message::Assistant(reply), again];
        let answer = self.a_few_words(line, job, occasion, system, &messages).await?.text();
        Ok(the_word(&answer, among).map_or(answer, str::to_owned))
    }

    async fn a_few_words(
        &self,
        line: &[Candidate],
        job: &'static str,
        occasion: &Occasion,
        system: &str,
        messages: &[Message],
    ) -> Result<Reply, AskError> {
        const MOST: u32 = 6000;
        let request =
            Request { system, messages, job, max_output: Some(MOST), without_thinking: true, ..Request::default() };
        let (who, reply, _) = self.reply_in_turn(line, occasion, &request).await?;
        if reply.stop == Stop::Length {
            tracing::warn!(model = who.model.name, job, "The answer was cut off, because the model wrote too much");
            return Err(AskError::CutOff);
        }
        Ok(reply)
    }

    /// None until the hub has started.
    fn hands(&self) -> Option<Arc<dyn Hands>> {
        self.hands.read().clone()
    }

    fn is_stopping(&self) -> bool {
        self.stopping.load(Ordering::SeqCst)
    }
}

/// What a model is asked that answers with a few words.
struct Asks {
    question: Message,
    /// The only words that are an answer. Any will do if there are none.
    among: &'static [&'static str],
}

impl Asks {
    fn among(question: String, among: &'static [&'static str]) -> Self {
        Self { question: Message::user(question), among }
    }

    fn yes_or_no(question: String) -> Self {
        Self::among(question, &["yes", "no"])
    }
}

impl From<Message> for Asks {
    fn from(question: Message) -> Self {
        Self { question, among: &[] }
    }
}

impl From<String> for Asks {
    fn from(question: String) -> Self {
        Message::user(question).into()
    }
}

/// Which of these an answer is. Some say more before or after it, on another line.
fn the_word(answer: &str, among: &[&'static str]) -> Option<&'static str> {
    let is_it = |line: &str| {
        let word = line.trim_matches(|sign: char| !sign.is_alphabetic());
        among.iter().copied().find(|one| one.eq_ignore_ascii_case(word))
    };
    let mut lines = answer.lines().filter(|line| line.contains(char::is_alphabetic));
    let first = lines.next()?;
    lines.next_back().and_then(is_it).or_else(|| is_it(first))
}

/// Why [`Agents::ask`] has no answer.
#[derive(Debug, thiserror::Error)]
pub enum AskError {
    #[error("no AI model is available for this")]
    NoModel,
    #[error(transparent)]
    Ai(#[from] hub_ai::Error),
    #[error("the model wrote too much, so its answer was cut off")]
    CutOff,
}

/// How long to wait before the second try. None if that would be no use, or takes too long for a short answer.
fn a_moment(problem: &AskError) -> Option<Duration> {
    let AskError::Ai(hub_ai::Error::Unavailable { retry_after, .. }) = problem else { return None };
    Some(retry_after.unwrap_or(Duration::from_secs(2))).filter(|moment| *moment <= Duration::from_secs(10))
}

/// The AI of the hub, for everybody. Cheap to clone.
#[derive(Clone)]
pub struct Agents(Arc<Inner>);

struct Inner {
    shared: Arc<Shared>,
    books: PerAccount<Books>,
    private_homes: PrivateHomes,
    accounts: Mutex<HashMap<Uuid, Arc<OnceCell<Arc<Account>>>>>,
    /// What the AI says in chats without being asked right then.
    spoken: broadcast::Sender<Spoken>,
    /// Ends the streams of events, which would otherwise keep the web server from stopping.
    closing: broadcast::Sender<()>,
}

impl Agents {
    pub fn new(setup: Setup) -> anyhow::Result<Self> {
        let folder = setup.settings_file.parent().unwrap_or(Path::new("."));
        let this_computer = match (setup.only_public_web, setup.pretend_web) {
            (false, _) => ThisComputer::Everything,
            (true, Some(port)) => ThisComputer::Port(port),
            (true, None) => ThisComputer::Nothing,
        };
        let reach = Reach { this_computer, ..Reach::PUBLIC };
        let browsers = Browsers::new(setup.browser_folder, reach);
        let shared = Shared {
            era: setup.era,
            spending: Spending::open(setup.settings_file.with_file_name("ai-spending.json")),
            consents: Consents::open(setup.settings_file.with_file_name("ai-consents.json")),
            seal: Seal::new(setup.safe.clone()),
            own: own::Shelf::new(folder, setup.safe.clone(), setup.accounts, !setup.only_public_web)?,
            settings: Settings::open(setup.settings_file.clone(), setup.safe, settings::OF_THE_HOME)?,
            standins: Standins::default(),
            ready: ready::Ready::default(),
            internet: Internet::new(setup.only_public_web)?,
            engines: Engines::new()?,
            programs: programs::Programs::new(browsers.clone(), setup.libraries),
            browsers,
            journal: setup.journal,
            home: Space { home: setup.home, restore_points: setup.restore_points },
            calendar_providers: setup.calendar_providers,
            linked: setup.linked,
            files: setup.files,
            atlas: setup.atlas,
            has_mail: setup.has_mail,
            on_levels: setup.on_levels,
            devices: setup.devices,
            owners: setup.owners,
            lending: Lending::open(
                setup.settings_file.with_file_name("ai-computers.json"),
                setup.private_homes.circles().clone(),
            ),
            people: setup.people,
            plugins: setup.plugins,
            connectors: setup.connectors,
            homes: setup.homes,
            screens: setup.screens,
            workroom: setup.workroom,
            crashes: setup.crashes,
            previews: Semaphore::new(previews::AT_ONCE),
            index: setup.index,
            source_code: setup.source_code,
            wikis: setup.wikis,
            to_dos: setup.to_dos,
            notices: setup.notices,
            whereabouts: Whereabouts::new(),
            post: Post::default(),
            hands: Default::default(),
            live: setup.live,
            undone: Mutex::default(),
            stopping: AtomicBool::new(false),
        };
        let agents = Self(Arc::new(Inner {
            shared: Arc::new(shared),
            books: setup.databases.each("chats"),
            private_homes: setup.private_homes,
            accounts: Mutex::default(),
            spoken: broadcast::channel(256).0,
            closing: broadcast::channel(1).0,
        }));
        finds::add_to(&agents.0.shared.index, &agents);
        ideas::add_to(&agents);
        questions::add_to(&agents);
        agents.follow_lending();
        Ok(agents)
    }

    /// Goes on with everything that was planned or not finished when the hub was switched off. Takes the id of every
    /// account and of the person it belongs to.
    pub async fn resume(self, accounts: Vec<(Uuid, Uuid)>) {
        let mut profiles = Vec::new();
        let mut knows_all = true;
        for (user, person) in accounts {
            let resumed = async {
                // Whoever never used the AI has nothing to go on with.
                if self.0.books.is_there(user).await? {
                    profiles.extend(self.account(user, person).await?.browser_profiles().await?);
                }
                anyhow::Ok(())
            };
            if let Err(error) = resumed.await {
                tracing::error!("The AI cannot go on with the work for an account: {error:#}");
                knows_all = false;
            }
        }
        // Otherwise, somebody would have to sign in to their websites again.
        if knows_all {
            self.0.shared.browsers.tidy(&profiles).await;
        }
        self.start_keepers().await;
    }

    /// Stops working for an account that was removed. What is not finished goes on when it is restored.
    pub fn let_go(&self, user: Uuid) {
        let account = self.0.accounts.lock().remove(&user).and_then(|cell| cell.get().cloned());
        if let Some(account) = account {
            // Tools that are running get a moment.
            tokio::spawn(async move {
                account.hang_up(|_| true);
                account.stop().await;
                account.put_browsers_away().await;
            });
        }
    }

    /// Lets the AI look after the wiki of the family and those of groups, as soon as there is an AI.
    async fn start_keepers(&self) {
        if !self.is_ready() {
            return;
        }
        if let Err(error) = self.keeper().await {
            tracing::error!("Nobody looks after the wiki of the family: {error:#}");
        }
        for group in self.0.private_homes.circles().all() {
            if let Err(error) = self.keeper_if_needed(group.id).await {
                tracing::error!("Nobody looks after the wiki of a group: {error:#}");
            }
        }
    }

    /// Something is new in this group, if it is one, so somebody has to look after its wiki from now on.
    async fn look_after_group(&self, id: Uuid) {
        if self.is_ready()
            && self.0.private_homes.circles().is_there(id)
            && let Err(error) = self.keeper_of(id).await
        {
            tracing::error!("Nobody looks after the wiki of a group: {error:#}");
        }
    }

    /// Lets the AI do what people do in the app. For when the hub starts. They are let go when it stops.
    pub fn give_hands(&self, hands: Arc<dyn Hands>) {
        *self.0.shared.hands.write() = Some(hands);
    }

    /// Everybody who shares where they are and lets the AI know, whenever that changes.
    pub fn set_whereabouts(&self, all: Vec<Located>) {
        self.0.shared.whereabouts.set(all);
    }

    /// Whether the owner has chosen an AI, so that somebody can be asked.
    pub fn is_ready(&self) -> bool {
        self.0.shared.settings.has_models()
    }

    /// Whether it reads what people write for everyone at home, without being asked.
    pub fn reads_along(&self) -> bool {
        self.is_ready() && self.0.shared.settings.household().shared.highest() > Autonomy::OnlyWhenAsked
    }

    /// Who runs the models that may read something for this person, such as `Anthropic`. Those at home are left out, because
    /// nothing leaves the home on the way to them.
    pub async fn sends_to(&self, user: Uuid, person: Uuid) -> anyhow::Result<Vec<String>> {
        let wishes = self.account(user, person).await?.wishes().await?;
        Ok(self.0.shared.settings.sends_to(&AiUse::ALL, &wishes))
    }

    /// What all parts of the hub noticed for somebody, the AI among them.
    pub fn notices(&self) -> &Notices {
        &self.0.shared.notices
    }

    /// Asks a model once, for a part of the hub that needs something understood that is only for this person, such as their
    /// mail. The model sees nothing but this request, and what comes back does nothing by itself. It counts towards the limit
    /// of the owner. When they have chosen a model at home, it stays there. What is easy and comes up often is a small job.
    pub async fn ask_for(
        &self,
        who: (Uuid, Uuid),
        is_small: bool,
        occasion: &Occasion,
        system: &str,
        tools: &[ToolDefinition],
        messages: &[Message],
    ) -> Result<Answered, AskError> {
        let what = if is_small { AiUse::Reading } else { AiUse::Assistant };
        let line = self.line_for(Some(who), what).await?;
        self.0
            .shared
            .ask_once(line, occasion, Request { system, tools, messages, job: "part of the hub", ..Request::default() })
            .await
    }

    /// The same about photos of `whose`. That is one person, who comes with their account, or a group or everybody at home.
    /// Nothing is sent unless they have allowed it.
    pub async fn ask_about_photos(
        &self,
        (whose, who): (Whose, Option<(Uuid, Uuid)>),
        occasion: &Occasion,
        system: &str,
        tools: &[ToolDefinition],
        messages: &[Message],
    ) -> Result<Answered, AskError> {
        let line = self.line_that_sees(AiSees::Photos, whose, who).await?;
        self.0
            .shared
            .ask_once(line, occasion, Request { system, tools, messages, job: "photos", ..Request::default() })
            .await
    }

    /// Who looks at these photos, and what that costs. None if nobody may, and no price if it costs nothing.
    pub async fn looks_at_photos(
        &self,
        (whose, who): (Whose, Option<(Uuid, Uuid)>),
    ) -> Option<(AiChoice, Option<Price>)> {
        let first = self.line_that_sees(AiSees::Photos, whose, who).await.ok()?.into_iter().next()?;
        Some((first.choice, Price::of(&first.model)))
    }

    /// The models that may look at something that nobody shows them right now.
    async fn line_that_sees(
        &self,
        what: AiSees,
        whose: Whose,
        who: Option<(Uuid, Uuid)>,
    ) -> Result<Vec<Candidate>, AskError> {
        let line = self.0.shared.consents.allowed(what, whose, self.line_for(who, what.is_for()).await?);
        if line.is_empty() { Err(AskError::NoModel) } else { Ok(line) }
    }

    /// Whether the AI may look at everything of `whose` that there is to ask about. Says nothing about who decides it.
    async fn may_see(&self, whose: Whose, who: Option<(Uuid, Uuid)>) -> Vec<AiMaySee> {
        let mut all = Vec::new();
        // Nobody uploads something for others without choosing them.
        for what in AiSees::ALL.into_iter().filter(|what| *what != AiSees::Uploads || who.is_some()) {
            let line = self.line_for(who, what.is_for()).await.unwrap_or_default();
            let (model, price) = line.into_iter().next().map(|one| (one.choice, Price::of(&one.model))).unzip();
            let consents = &self.0.shared.consents;
            let (allowed, asks) = model.as_ref().map_or((false, false), |model| {
                let allowed = consents.allows(what, whose, model);
                (allowed, !allowed && consents.answer(what, whose, model).is_none())
            });
            let most = match what {
                AiSees::Photos => price.flatten().map(|_| hub_files::FREELY),
                AiSees::Uploads | AiSees::Other => None,
            };
            let space = match (whose, who) {
                (_, Some(_)) => Audience::Private,
                (Some(circle), None) => Audience::Circle(circle),
                (None, None) => Audience::Home,
            };
            all.push(AiMaySee { what, space, model, allowed, asks, yours: true, most });
        }
        all
    }

    /// Lets somebody choose other models. Whoever goes to another provider agrees that it looks at what the last one was
    /// allowed to look at, because they choose who that is. For everybody else that provider is a new one.
    async fn choosing<T, E>(
        &self,
        (whose, who): (Whose, Option<(Uuid, Uuid)>),
        person: Uuid,
        choose: impl Future<Output = Result<T, E>>,
    ) -> Result<T, E> {
        let consents = &self.0.shared.consents;
        let said_yes = |one: &AiMaySee| {
            one.model.as_ref().is_some_and(|model| consents.answer(one.what, whose, model) == Some(true))
        };
        let before: Vec<_> = self.may_see(whose, who).await.into_iter().filter(said_yes).map(|one| one.what).collect();
        let done = choose.await?;
        for now in self.may_see(whose, who).await.iter().filter(|one| before.contains(&one.what) && !said_yes(one)) {
            if let Err(error) = consents.set((now.what, whose), true, now.model.as_ref(), person) {
                tracing::error!("Cannot keep what the AI may look at, so people are asked again: {error}");
            }
        }
        Ok(done)
    }

    async fn line_for(&self, who: Option<(Uuid, Uuid)>, what: AiUse) -> Result<Vec<Candidate>, AskError> {
        let Some((user, person)) = who else { return Ok(self.0.shared.settings.line(what, &Wishes::default())) };
        let line = async { anyhow::Ok(self.account(user, person).await?.line_for(what).await?) };
        // Without knowing what they have chosen, nobody else may see it.
        line.await.map_err(|error| {
            tracing::error!("Cannot say which model somebody has chosen: {error:#}");
            AskError::NoModel
        })
    }

    /// One short answer from the model for small jobs, such as a better name for something that is only for this person. None
    /// without an AI, or when the limit of the owner is reached, so whoever asks needs a way to do without. When they have
    /// chosen a model at home, it stays there.
    pub async fn ask_briefly_for(
        &self,
        (user, person): (Uuid, Uuid),
        occasion: &Occasion,
        system: &str,
        facts: String,
    ) -> Option<String> {
        let line = self.account(user, person).await.ok()?.line_for(AiUse::Small).await.ok()?;
        // Searching the web would tell others what is in the request.
        let alone = |one: Candidate| Candidate { model: Model { web_search: false, ..one.model }, ..one };
        let line: Vec<_> = line.into_iter().map(alone).collect();
        let answer = self.0.shared.few_words(&line, "few words", occasion, system, Message::user(facts)).await;
        answer.ok().filter(|text| !text.is_empty())
    }

    async fn account(&self, user: Uuid, person: Uuid) -> anyhow::Result<Arc<Account>> {
        anyhow::ensure!(!self.0.shared.is_stopping(), "the hub is being switched off");
        let cell = self.0.accounts.lock().entry(user).or_default().clone();
        Ok(cell.get_or_try_init(|| self.open(user, WorksFor::Person { user, person })).await?.clone())
    }

    /// The AI as the one who looks after the wiki of the family. It works for nobody in particular.
    async fn keeper(&self) -> anyhow::Result<Arc<Account>> {
        anyhow::ensure!(!self.0.shared.is_stopping(), "the hub is being switched off");
        let cell = self.0.accounts.lock().entry(FAMILY).or_default().clone();
        Ok(cell.get_or_try_init(|| self.open(FAMILY, WorksFor::Home)).await?.clone())
    }

    /// The AI as the one who looks after the wiki of a group. It knows nothing but what is in the group and what everybody at
    /// home may know.
    async fn keeper_of(&self, group: Uuid) -> anyhow::Result<Arc<Account>> {
        anyhow::ensure!(!self.0.shared.is_stopping(), "the hub is being switched off");
        let circles = self.0.private_homes.circles();
        anyhow::ensure!(circles.is_there(group), "this group is gone");
        let works_for = || WorksFor::Group(Group::new(group, circles.clone()));
        let cell = self.0.accounts.lock().entry(group).or_default().clone();
        Ok(cell.get_or_try_init(|| self.open(group, works_for())).await?.clone())
    }

    /// Whoever looks after what a group shares, or after what everybody at home does. None if there is nothing yet.
    async fn who_looks_after(&self, group: Option<Uuid>) -> anyhow::Result<Option<Arc<Account>>> {
        match group {
            Some(group) => self.keeper_if_needed(group).await,
            None if self.0.books.is_there(FAMILY).await? => Ok(Some(self.keeper().await?)),
            None => Ok(None),
        }
    }

    /// The same, as long as there is something to look after. Most groups only share a photo or an event.
    async fn keeper_if_needed(&self, group: Uuid) -> anyhow::Result<Option<Arc<Account>>> {
        let is_needed = self.0.books.is_there(group).await? || self.0.shared.wikis.is_there(group).await?;
        Ok(if is_needed { Some(self.keeper_of(group).await?) } else { None })
    }

    async fn open(&self, id: Uuid, works_for: WorksFor) -> anyhow::Result<Arc<Account>> {
        let books = self.0.books.open(id, Books::open).await?;
        let private = match works_for {
            // Whoever works for everybody has nothing that others may not see.
            WorksFor::Home => self.0.shared.home.clone(),
            _ => self.0.private_homes.open(id).await?.into(),
        };
        let person = match works_for {
            WorksFor::Person { person, .. } => Some(person),
            WorksFor::Chat(_) | WorksFor::Home | WorksFor::Group(_) => None,
        };
        let groups = Groups::new(&works_for, self.0.shared.home.home.clone(), self.0.private_homes.clone());
        let own = person.map(|person| self.0.shared.own.open(id, person)).transpose()?;
        let account = Account::new((id, person), works_for, self.0.shared.clone(), books, private, groups, own);
        account.load_autonomy().await?;
        account.note_the_hub().await?;
        account.resume().await?;
        Ok(account)
    }

    /// Tells somebody something that no conversation is about.
    pub async fn tell(&self, user: Uuid, person: Uuid, title: &str, text: &str) -> anyhow::Result<()> {
        Ok(self.account(user, person).await?.notify(None, title, text, false).await?)
    }

    /// Somebody has given one of their devices another name.
    pub async fn devices_renamed(&self, user: Uuid, person: Uuid) -> anyhow::Result<()> {
        self.account(user, person).await?.names_of_computers().await
    }

    /// Says when somebody has to put money into the account with a provider, or a new key into the settings.
    pub fn troubles(&self) -> watch::Receiver<Option<AiTrouble>> {
        self.0.shared.standins.listen()
    }

    /// Work that waits for a model tries again, because the owner has changed something about the models.
    async fn go_on_everywhere(&self) -> sqlx::Result<()> {
        self.0.shared.standins.forget(None);
        for account in self.opened() {
            account.go_on().await?;
        }
        Ok(())
    }

    /// Everybody who has used the AI since the hub was started.
    fn opened(&self) -> Vec<Arc<Account>> {
        self.0.accounts.lock().values().filter_map(|cell| cell.get().cloned()).collect()
    }

    /// Finishes what only takes a moment. Everything else goes on after the next start.
    pub async fn stop(&self) {
        self.0.shared.stopping.store(true, Ordering::SeqCst);
        let _ = self.0.closing.send(());
        *self.0.shared.hands.write() = None;
        let accounts = self.opened();
        futures::future::join_all(accounts.iter().map(|account| account.stop())).await;
        // What they remember goes into the books.
        self.0.shared.browsers.stop().await;
        futures::future::join_all(self.0.books.opened().iter().map(|books| books.pool.close())).await;
    }
}

#[cfg(test)]
mod tests {
    use super::the_word;

    #[test]
    fn one_word_is_found_in_an_answer() {
        for (answer, word) in [
            ("did", Some("did")),
            ("**Did.**", Some("did")),
            ("<answer>\nOther\n</answer>\n\nother", Some("other")),
            ("Other\n\nThe answer only explains something.", Some("other")),
            ("The assistant did it.", None),
            ("", None),
        ] {
            assert_eq!(the_word(answer, &["did", "cannot", "other"]), word, "{answer}");
        }
    }
}
