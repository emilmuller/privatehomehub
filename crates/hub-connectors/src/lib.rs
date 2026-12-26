//! Connectors: MCP servers that people let their assistant use, such as the one of GitHub or Notion.
//!
//! - Whoever adds a server owns it. It is private unless they share it, and even then everybody signs in as themselves,
//!   and says for themselves what the assistant may do there.
//! - Everything about it is in the safe of the hub and in no database: where it goes, the keys, and what people allowed.
//!   So neither the AI nor a restore point can point somebody's key at something it was not meant for.
//! - The hub speaks the newest version of MCP and every one before it, see [`line`].
//! - What a server says never decides anything. Its descriptions, results and questions come from somebody else, and the
//!   AI hears so. A tool that somebody has allowed asks again when the server says something new about it.
//!
//! [`Connectors::offered`] is what the assistant of a person can use, and [`Connectors::call`] uses it.

mod ask;
mod call;
mod catalog;
mod find;
mod line;
mod old;
mod outside;
mod routes;
mod sign_in;
mod store;
#[cfg(test)]
mod tests;

use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock},
    time::{Duration, Instant},
};

use hub_agent_files::servers::{self, Server, Way};
use hub_internet::{is_at_home, owner_of};
use hub_live::{Live, To};
use hub_protocol::{
    Audience,
    accounts::{FinishSignIn, SignInPage},
    connectors::{
        Answers, BeginConnectorSignIn, Blank, CONNECTORS, ChangeConnector, Connector, ConnectorPlace, ConnectorSignIn,
        ConnectorSignInStep, ConnectorState, ConnectorTool, Does, NewConnector, Offer, Question, Right,
    },
};
use hub_safe::Safe;
use jiff::Timestamp;
use rmcp::{ServiceError, model::JsonObject};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

pub use ask::Said;
use call::Failed;
pub use call::{Asks, File, Kept, Open, Outcome, Output, Then};
pub use catalog::words;
use catalog::{Catalog, Listed};
use find::Found;
pub use find::REGISTRY;
use line::{Line, NoLine};
use outside::Outside;
pub use routes::router;
use sign_in::{Keeper, NoVisit, PATIENCE, Visit, Wish};
use store::{Added, Allowed, Mine, Store};

/// Describes the hub to services where people sign in, see `page/client.json`. `.github/workflows/pages.yml` publishes it.
pub const PAGE: &str = "https://emilmuller.github.io/privatehomehub/connectors/client.json";

/// A connection that nobody uses is closed after this.
const IDLE: Duration = Duration::from_secs(5 * 60);
/// After trouble, the hub waits this long before it tries again by itself.
const REST: Duration = Duration::from_secs(60);
const MOST_CONNECTORS: usize = 100;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("there is no such connector")]
    NotFound,
    /// Words for people.
    #[error("{0}")]
    Refused(String),
    #[error("{0}")]
    Invalid(String),
    /// Somebody has to sign in, or again.
    #[error("{0}")]
    SignIn(String),
    /// It may work later.
    #[error("{0}")]
    Later(String),
    #[error(transparent)]
    Safe(#[from] hub_safe::Error),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

/// Whoever asks.
#[derive(Debug, Clone, Copy)]
pub struct Who {
    pub user: Uuid,
    pub person: Uuid,
    /// An administrator, who can let the hub reach other devices at home.
    pub is_in_charge: bool,
}

/// Whether a person is in a circle.
pub type IsIn = Arc<dyn Fn(Uuid, Uuid) -> bool + Send + Sync>;

pub struct Setup {
    pub safe: Safe,
    /// Says whether a circle has a person in it.
    pub is_in: IsIn,
    pub live: Live,
    /// For what the servers say about themselves.
    pub folder: PathBuf,
    /// Only ever false in tests, which run the servers on the same computer.
    pub only_public: bool,
    /// The address of the page that describes the hub to services where people sign in.
    pub page: Option<String>,
    /// Where servers are found by their name, normally [`REGISTRY`].
    pub registry: String,
}

/// Cheap to clone.
#[derive(Clone)]
pub struct Connectors(Arc<Inner>);

struct Inner {
    store: Store,
    is_in: IsIn,
    live: Live,
    folder: PathBuf,
    outside: Outside,
    page: Option<String>,
    registry: String,
    /// How each server is doing for each person.
    used: Mutex<HashMap<Use, Arc<Used>>>,
    /// Who is signing in somewhere right now.
    visits: Mutex<HashMap<Uuid, Visit>>,
    /// Whose accounts here were removed.
    resting: Mutex<HashSet<Uuid>>,
}

/// A server, and the person with whose key the hub gets in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct Use {
    connector: Uuid,
    user: Uuid,
}

struct Used {
    /// Taken while the hub connects, so that it does so only once.
    line: tokio::sync::Mutex<Option<Arc<Line>>>,
    now: RwLock<Now>,
}

/// What the hub knows about a server right now.
#[derive(Clone)]
struct Now {
    catalog: Option<Arc<Catalog>>,
    state: State,
    last_used: Instant,
}

#[derive(Debug, Clone, PartialEq)]
enum State {
    /// Nobody has asked since the hub was started.
    Quiet,
    Connecting,
    Ready,
    SignIn {
        /// What the server said about it.
        challenge: Option<String>,
    },
    Trouble {
        what: line::Trouble,
        since: Instant,
    },
}

/// A server that somebody's assistant can use now.
#[derive(Debug, Clone)]
pub struct Offered {
    pub id: Uuid,
    pub name: String,
    /// Its name in letters, numbers and `_` alone, for the names of its tools. No two servers of a person have the same.
    pub handle: String,
    /// Who may know what comes from it. `None` if each person uses it as themselves.
    pub shared_with: Option<Audience>,
    pub about: Option<String>,
    /// How to use it, in its own words.
    pub instructions: Option<String>,
    /// Whose site it is, or where it is at home.
    pub site: String,
    pub is_at_home: bool,
    /// Nobody knows its tools before the person has signed in.
    pub needs_sign_in: bool,
    /// With [`READ`] at the end, if it has things to read.
    pub tools: Vec<OfferedTool>,
}

/// Not a tool of the server, but the other thing that servers have: files and pages with addresses of their own.
pub const READ: &str = "resources/read";

/// How to read what a result names by its address.
fn reading() -> OfferedTool {
    let address = serde_json::json!({ "type": "string", "description": "Exactly as a result names it" });
    let input = serde_json::json!({ "type": "object", "properties": { "uri": address }, "required": ["uri"] });
    OfferedTool {
        name: READ.into(),
        title: "Read".into(),
        about: Some("Reads a file or page that a result of these tools links to.".into()),
        input,
        does: Does::Reads,
        is_open: false,
        mark: String::new(),
        right: Right::Allow,
    }
}

#[derive(Debug, Clone)]
pub struct OfferedTool {
    /// The way the server calls it.
    pub name: String,
    pub title: String,
    pub about: Option<String>,
    pub input: Value,
    pub does: Does,
    /// Reaches people or places outside of this service.
    pub is_open: bool,
    /// Changes whenever the server says something else about it.
    pub mark: String,
    /// Never [`Right::Block`].
    pub right: Right,
}

/// Whether the same server is there already, also if the way to it is another one.
fn has(all: &[Found], server: &Server) -> bool {
    let site = |server: &Server| match &server.way {
        Way::Address { url, .. } => url::Url::parse(url).ok()?.host_str().map(str::to_owned),
        Way::Program { .. } => None,
    };
    all.iter().any(|one| one.server.name.eq_ignore_ascii_case(&server.name) && site(&one.server) == site(server))
}

fn lock<T>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    what.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Used {
    fn now(&self) -> Now {
        self.now.read().unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn change<T>(&self, change: impl FnOnce(&mut Now) -> T) -> T {
        change(&mut self.now.write().unwrap_or_else(PoisonError::into_inner))
    }
}

/// What goes back and forth between the app and the hub while somebody adds a server.
#[derive(Serialize, Deserialize)]
struct Source {
    server: Server,
    /// What was filled in already in what they pasted.
    answers: Answers,
}

impl Connectors {
    pub fn open(setup: Setup) -> anyhow::Result<Self> {
        let Setup { safe, is_in, live, folder, only_public, page, registry } = setup;
        std::fs::create_dir_all(&folder)?;
        let outside = Outside::new(only_public)?;
        let (used, visits, resting) = Default::default();
        let store = Store::new(safe);
        Ok(Self(Arc::new(Inner { store, is_in, live, folder, outside, page, registry, used, visits, resting })))
    }

    /// What somebody could add: what is in the text that they have pasted, or what has the name that they are looking for.
    /// Without any text these are the best known ones.
    pub async fn look(&self, who: Who, text: &str) -> Result<Vec<Offer>> {
        if let Some((name, repository)) = find::repository(text) {
            let published = find::published(&self.0.registry, &name, &self.0.outside.reach(false)).await;
            let published = published.unwrap_or_default().into_iter();
            let made_there = published.filter(|found| found.repository.as_ref() == Some(&repository));
            return Ok(made_there.map(|found| self.offer(who, found)).collect());
        }
        let pasted = servers::read(text).into_iter();
        let mut found: Vec<_> = pasted.map(Found::from).collect();
        if found.is_empty() && (text.trim().is_empty() || find::is_a_name(text)) {
            found = find::known(text);
        }
        if find::is_a_name(text) && found.iter().all(|found| found.publisher.is_some()) {
            match find::published(&self.0.registry, text, &self.0.outside.reach(false)).await {
                Ok(published) => {
                    let new: Vec<_> = published.into_iter().filter(|one| !has(&found, &one.server)).collect();
                    found.extend(new);
                }
                Err(error) => {
                    tracing::info!("The registry of MCP servers does not answer: {error}");
                    if found.is_empty() {
                        let words = "The hub can't search the MCP registry right now. You can paste a link instead";
                        return Err(Error::Later(words.into()));
                    }
                }
            }
        }
        Ok(found.into_iter().map(|found| self.offer(who, found)).collect())
    }

    /// The servers that come with something else, such as a skill.
    pub fn offers(&self, who: Who, servers: Vec<Server>) -> Vec<Offer> {
        servers.into_iter().map(|server| self.offer(who, server.into())).collect()
    }

    fn offer(&self, who: Who, Found { mut server, website, publisher, .. }: Found) -> Offer {
        let answers = server.take_secrets();
        let place = place(&server);
        let refused = self.refused(who, &server).err().map(|error| error.to_string());
        let mut given: Vec<String> = answers.keys().cloned().collect();
        given.sort();
        Offer {
            name: server.name.clone(),
            about: server.about.clone(),
            place,
            blanks: server.blanks.iter().map(blank).collect(),
            given,
            refused,
            website,
            publisher,
            source: serde_json::to_value(Source { server, answers }).unwrap_or_default(),
        }
    }

    /// Why this person can't add a server.
    fn refused(&self, who: Who, server: &Server) -> Result<()> {
        let Way::Address { url, .. } = &server.way else {
            return Err(Error::Refused(
                "This server is a program that runs on a computer. The hub can only use servers with a web address"
                    .into(),
            ));
        };
        if is_at_home(url) {
            return match who.is_in_charge {
                true => Ok(()),
                false => Err(Error::Refused("Only administrators can add servers at home".into())),
            };
        }
        // What is still missing can be a part of the address.
        let filled = url.replace("${", "").replace('}', "");
        self.0.outside.reach(false).check(&filled).map(drop).map_err(Error::Refused)
    }

    pub async fn add(&self, who: Who, new: NewConnector) -> Result<Connector> {
        let Source { server, answers } = serde_json::from_value(new.source)
            .map_err(|_| Error::Invalid("This server was looked up with another version. Please try again".into()))?;
        self.refused(who, &server)?;
        self.can_share_with(who, new.audience)?;
        if self.0.store.all()?.iter().filter(|added| added.owner == who.user).count() >= MOST_CONNECTORS {
            return Err(Error::Refused(format!("You can add up to {MOST_CONNECTORS} connectors")));
        }
        let is_at_home = matches!(&server.way, Way::Address { url, .. } if is_at_home(url));
        let is_address = matches!(&server.way, Way::Address { url, .. }
            if servers::read(url).first().is_some_and(|plain| plain.name == server.name));
        let has_no_name = is_at_home && is_address && name(&new.name, &server.name) == server.name;
        let added = Added {
            id: Uuid::now_v7(),
            owner: who.user,
            person: who.person,
            name: name(&new.name, &server.name),
            server,
            audience: new.audience,
            is_access_shared: false,
            is_at_home,
            has_no_name,
            added_at: Timestamp::now(),
        };
        let mut answers = answers;
        answers.extend(new.answers.into_iter().filter(|(_, answer)| !answer.trim().is_empty()));
        self.0.store.change_mine(who.user, added.id, |mine| mine.answers = answers)?;
        self.0.store.put(&added)?;
        self.tell(&added);
        self.check(added.used_by(who.user), &added).await;
        let added = self.0.store.get(added.id)?.ok_or(Error::NotFound)?;
        self.view(who, &added)
    }

    fn can_share_with(&self, who: Who, audience: Audience) -> Result<()> {
        match audience {
            Audience::Circle(id) if !(self.0.is_in)(id, who.person) => Err(Error::NotFound),
            _ => Ok(()),
        }
    }

    fn may_use(&self, who: Who, added: &Added) -> bool {
        let is_resting = {
            let resting = lock(&self.0.resting);
            resting.contains(&added.owner) || resting.contains(&who.user)
        };
        if is_resting {
            return false;
        }
        added.owner == who.user
            || match added.audience {
                Audience::Private => false,
                Audience::Home => true,
                Audience::Circle(id) => (self.0.is_in)(id, who.person),
            }
    }

    fn get(&self, who: Who, id: Uuid) -> Result<Added> {
        self.0.store.get(id)?.filter(|added| self.may_use(who, added)).ok_or(Error::NotFound)
    }

    /// Every connector of this person, the oldest first.
    fn all(&self, who: Who) -> Result<Vec<Added>> {
        let mut all = self.0.store.all()?;
        all.retain(|added| self.may_use(who, added));
        all.sort_by_key(|added| added.id);
        Ok(all)
    }

    pub fn list(&self, who: Who) -> Result<Vec<Connector>> {
        let all = self.all(who)?;
        for added in &all {
            // Whoever looks at the page wants to know how it is now.
            self.keep_fresh(added.used_by(who.user), added);
        }
        all.iter().map(|added| self.view(who, added)).collect()
    }

    pub fn one(&self, who: Who, id: Uuid) -> Result<Connector> {
        self.view(who, &self.get(who, id)?)
    }

    fn view(&self, who: Who, added: &Added) -> Result<Connector> {
        let mine = self.0.store.mine(who.user, added.id)?;
        let using = added.used_by(who.user);
        let answers = if using.user == who.user { mine.answers.clone() } else { Answers::new() };
        let keeper = self.keeper(using);
        let now = self.used(using).now();
        let is_signed_in = keeper.is_there();
        let is_missing = using.user == who.user && added.server.clone().filled(&answers).is_err();
        let state = match &now.state {
            _ if is_missing => ConnectorState::Unfinished,
            State::Connecting => ConnectorState::Connecting,
            State::SignIn { challenge } => ConnectorState::SignIn {
                reason: challenge
                    .as_ref()
                    .filter(|said| said.contains("insufficient_scope"))
                    .map(|_| "The service wants you to allow more before the assistant can go on".to_owned()),
            },
            State::Trouble { what, .. } => {
                ConnectorState::Trouble { reason: what.why.clone(), details: what.said.clone() }
            }
            State::Quiet if now.catalog.is_none() => ConnectorState::Connecting,
            State::Quiet | State::Ready => ConnectorState::Ready,
        };
        let sign_in = match (&now.state, is_signed_in) {
            (_, true) => ConnectorSignIn::SignedIn,
            (State::SignIn { .. }, false) => ConnectorSignIn::SignedOut,
            _ => ConnectorSignIn::NotNeeded,
        };
        let tool = |tool: &Listed| {
            let (right, has_changed) = mine.right(tool);
            ConnectorTool {
                name: tool.name.clone(),
                title: tool.title.clone(),
                about: tool.about.clone(),
                does: tool.does,
                right,
                has_changed,
            }
        };
        let is_secret = |name: &String| {
            added.server.blanks.iter().any(|blank| blank.name == *name && blank.kind == servers::Kind::Secret)
        };
        let given = answers.iter().map(|(name, answer)| (name.clone(), (!is_secret(name)).then(|| answer.clone())));
        Ok(Connector {
            id: added.id,
            name: added.name.clone(),
            about: added.server.about.clone().or(now.catalog.as_ref().and_then(|catalog| catalog.about.clone())),
            is_mine: added.owner == who.user,
            added_by: added.person,
            audience: added.audience,
            is_access_shared: added.is_access_shared,
            place: place(&added.server),
            blanks: added.server.blanks.iter().map(blank).collect(),
            given: given.collect(),
            sign_in,
            state,
            is_off: mine.is_off,
            tools: now.catalog.iter().flat_map(|catalog| &catalog.tools).map(tool).collect(),
            protocol: now.catalog.as_ref().map(|catalog| catalog.protocol.clone()).filter(|text| !text.is_empty()),
            added_at: added.added_at,
        })
    }

    pub async fn change(&self, who: Who, id: Uuid, change: ChangeConnector) -> Result<Connector> {
        let mut added = self.get(who, id)?;
        let is_for_all = change.name.is_some() || change.audience.is_some() || change.is_access_shared.is_some();
        if is_for_all && added.owner != who.user {
            return Err(Error::Refused("Only the person who added a connector can change it for everyone".into()));
        }
        let before = added.clone();
        if let Some(new) = &change.name {
            (added.name, added.has_no_name) = (name(new, &added.name), false);
        }
        if let Some(audience) = change.audience {
            self.can_share_with(who, audience)?;
            added.audience = audience;
        }
        if let Some(is_shared) = change.is_access_shared {
            added.is_access_shared = is_shared;
        }
        if is_for_all {
            self.0.store.put(&added)?;
        }
        let catalog = self.used(added.used_by(who.user)).now().catalog;
        let has_answers = change.answers.is_some();
        self.0.store.change_mine(who.user, id, |mine| {
            mine.is_off = change.is_off.unwrap_or(mine.is_off);
            for (name, answer) in change.answers.unwrap_or_default() {
                // Nobody has to type a key again to change something else.
                match answer.trim() {
                    "" => mine.answers.remove(&name),
                    answer => mine.answers.insert(name, answer.to_owned()),
                };
            }
            for (name, right) in change.rights.unwrap_or_default() {
                let tool = catalog.iter().flat_map(|catalog| &catalog.tools).find(|tool| tool.name == name);
                if let Some(tool) = tool {
                    mine.rights.insert(name, Allowed { right, mark: tool.mark.clone() });
                }
            }
        })?;
        self.tell(&before);
        self.tell(&added);
        if has_answers {
            let using = added.used_by(who.user);
            self.hang_up(using).await;
            self.check(using, &added).await;
        }
        self.view(who, &added)
    }

    /// Removes a connector for everybody, with all the keys.
    pub async fn remove(&self, who: Who, id: Uuid) -> Result<()> {
        let added = self.get(who, id)?;
        if added.owner != who.user {
            return Err(Error::Refused("Only the person who added a connector can remove it".into()));
        }
        self.take_out(&added).await
    }

    async fn take_out(&self, added: &Added) -> Result<()> {
        let reach = self.0.outside.reach(added.is_at_home);
        for user in self.0.store.users_of(added.id) {
            let using = Use { connector: added.id, user };
            self.hang_up(using).await;
            self.keeper(using).throw_away(&reach).await?;
            self.0.store.forget_mine(user, added.id)?;
            lock(&self.0.used).remove(&using);
            let _ = std::fs::remove_file(self.file(using));
        }
        self.0.store.remove(added.id)?;
        self.tell(added);
        Ok(())
    }

    /// Whether the hub leaves everything of this person alone, because their account here was removed.
    pub fn set_resting(&self, user: Uuid, rests: bool) {
        let mut resting = lock(&self.0.resting);
        if rests {
            resting.insert(user)
        } else {
            resting.remove(&user)
        };
    }

    /// Forgets everything of somebody who is gone for good.
    pub async fn forget(&self, user: Uuid) -> Result<()> {
        for added in self.0.store.all()? {
            if added.owner == user {
                self.take_out(&added).await?;
            } else {
                let using = Use { connector: added.id, user };
                self.hang_up(using).await;
                self.keeper(using).throw_away(&self.0.outside.reach(added.is_at_home)).await?;
                self.0.store.forget_mine(user, added.id)?;
                let _ = std::fs::remove_file(self.file(using));
            }
        }
        Ok(())
    }

    /// Asks the server again what it can do, because somebody wants to know.
    pub async fn refresh(&self, who: Who, id: Uuid) -> Result<Connector> {
        let added = self.get(who, id)?;
        let using = added.used_by(who.user);
        self.hang_up(using).await;
        self.check(using, &added).await;
        self.view(who, &added)
    }

    pub async fn begin_sign_in(&self, who: Who, id: Uuid, wanted: BeginConnectorSignIn) -> Result<ConnectorSignInStep> {
        let added = self.get(who, id)?;
        let using = added.used_by(who.user);
        if using.user != who.user {
            return Err(Error::Refused("This connector is used with the access of the person who added it".into()));
        }
        let mut added = added;
        if let (Some(client), true) = (&wanted.client, added.owner == who.user) {
            // Everybody else signs in through the same registration.
            if let Way::Address { client: known, .. } = &mut added.server.way {
                let client = client.clone();
                *known = Some(servers::Client { id: client.id, secret: client.secret.filter(|s| !s.is_empty()) });
            }
            self.0.store.put(&added)?;
        }
        let (address, scopes, client) = match self.filled(&added, using)?.way {
            Way::Address { url, scopes, client, .. } => (url, scopes, client),
            Way::Program { .. } => return Err(Error::NotFound),
        };
        let challenge = match self.used(using).now().state {
            State::SignIn { challenge } => challenge,
            _ => None,
        };
        let known = client.map(|client| hub_protocol::connectors::HubThere { id: client.id, secret: client.secret });
        let wish = Wish {
            user: who.user,
            connector: id,
            address: &address,
            port: wanted.port,
            challenge: challenge.as_deref(),
            scopes: &scopes,
            client: known.or(wanted.client),
            page: self.0.page.as_deref(),
        };
        let reach = self.0.outside.reach(added.is_at_home);
        match sign_in::begin(&self.keeper(using), &reach, wish).await {
            Ok(visit) => {
                let page =
                    SignInPage { id: Uuid::now_v7(), address: visit.address.clone(), state: visit.state.clone() };
                let mut visits = lock(&self.0.visits);
                visits.retain(|_, visit| visit.since.elapsed() < PATIENCE);
                visits.insert(page.id, visit);
                Ok(ConnectorSignInStep::Page(page))
            }
            Err(NoVisit::Register { site, go_back_to }) => {
                let page = find::where_to_register(&address, &go_back_to);
                Ok(ConnectorSignInStep::Register { site, go_back_to, page })
            }
            Err(NoVisit::Trouble(why)) => Err(Error::Later(why)),
        }
    }

    pub async fn finish_sign_in(&self, who: Who, finish: &FinishSignIn) -> Result<Connector> {
        let visit = {
            let mut visits = lock(&self.0.visits);
            let is_theirs = visits.get(&finish.id).is_some_and(|visit| visit.user == who.user);
            visits.remove(&finish.id).filter(|visit| is_theirs && visit.since.elapsed() < PATIENCE)
        };
        let visit = visit.ok_or_else(|| Error::SignIn("The sign-in timed out. Please try again".into()))?;
        let added = self.get(who, visit.connector)?;
        visit.finish(&finish.answer).await.map_err(Error::SignIn)?;
        let using = added.used_by(who.user);
        self.hang_up(using).await;
        self.check(using, &added).await;
        self.view(who, &added)
    }

    pub async fn sign_out(&self, who: Who, id: Uuid) -> Result<Connector> {
        let added = self.get(who, id)?;
        let using = Use { connector: id, user: who.user };
        self.hang_up(using).await;
        self.keeper(using).throw_away(&self.0.outside.reach(added.is_at_home)).await?;
        self.check(using, &added).await;
        self.view(who, &added)
    }

    /// Everything that somebody's assistant can use now. Asks no server, so that nothing has to wait for one.
    pub fn offered(&self, who: Who) -> Vec<Offered> {
        let all = self.all(who).unwrap_or_else(|error| {
            tracing::error!("Nobody knows which connectors there are: {error}");
            Vec::new()
        });
        let mut handles = HashSet::new();
        let mut offered = Vec::new();
        for added in all {
            let using = added.used_by(who.user);
            // Counts also when it is not offered, so that no other server gets its name.
            let handle = handle(&added.name, &mut handles);
            let Ok(mine) = self.0.store.mine(who.user, added.id) else { continue };
            if mine.is_off {
                continue;
            }
            self.keep_fresh(using, &added);
            let Now { catalog, state, .. } = self.used(using).now();
            let needs_sign_in = catalog.is_none() && matches!(state, State::SignIn { .. });
            if catalog.is_none() && !needs_sign_in {
                continue;
            }
            let says = |what: fn(&Catalog) -> Option<String>| catalog.as_deref().and_then(what);
            let tool = |tool: &Listed| {
                let (right, _) = mine.right(tool);
                (right != Right::Block).then(|| OfferedTool {
                    name: tool.name.clone(),
                    title: tool.title.clone(),
                    about: tool.about.clone(),
                    input: tool.input.clone(),
                    does: tool.does,
                    is_open: tool.is_open,
                    mark: tool.mark.clone(),
                    right,
                })
            };
            let site = match place(&added.server) {
                ConnectorPlace::Internet { site, .. } => site,
                ConnectorPlace::AtHome { address } => address,
                _ => String::new(),
            };
            offered.push(Offered {
                id: added.id,
                handle,
                shared_with: added.is_access_shared.then_some(added.audience),
                about: added.server.about.clone().or_else(|| says(|catalog| catalog.about.clone())),
                name: added.name,
                instructions: says(|catalog| catalog.instructions.clone()),
                site,
                is_at_home: added.is_at_home,
                needs_sign_in,
                tools: catalog
                    .iter()
                    .flat_map(|catalog| &catalog.tools)
                    .filter(|listed| listed.name != READ)
                    .filter_map(tool)
                    .chain(catalog.as_ref().filter(|catalog| catalog.has_resources).map(|_| reading()))
                    .collect(),
            });
        }
        offered
    }

    /// The person lets their assistant use a tool from now on without asking, as the server describes it now.
    pub fn allow(&self, who: Who, id: Uuid, tool: &str) -> Result<()> {
        let (using, added) = self.usable(who, id)?;
        let catalog = self.used(using).now().catalog;
        let listed = catalog.iter().flat_map(|catalog| &catalog.tools).find(|listed| listed.name == tool);
        let mark = listed.ok_or(Error::NotFound)?.mark.clone();
        self.0.store.change_mine(who.user, id, |mine| {
            mine.rights.insert(tool.to_owned(), Allowed { right: Right::Allow, mark });
        })?;
        self.tell(&added);
        Ok(())
    }

    /// Whether the hub can get in now, after somebody had to sign in first.
    pub fn is_open(&self, who: Who, id: Uuid) -> bool {
        self.usable(who, id).is_ok_and(|(using, _)| matches!(self.used(using).now().state, State::Ready))
    }

    /// Lets the server do something. The caller has made sure that the person wants it.
    pub async fn call(&self, who: Who, id: Uuid, tool: &str, input: JsonObject) -> Result<Outcome> {
        let (using, added) = self.usable(who, id)?;
        let mine = self.0.store.mine(who.user, id)?;
        let is_off = || Error::Refused("The person has turned this off for the assistant".into());
        if mine.is_off {
            return Err(is_off());
        }
        if tool == READ {
            let address = input.get("uri").and_then(Value::as_str);
            let address = address.ok_or_else(|| Error::Invalid("The uri is missing".into()))?;
            return self.read(using, &added, address).await.map(Outcome::Done);
        }
        let catalog = self.used(using).now().catalog;
        let listed = catalog.iter().flat_map(|catalog| &catalog.tools).find(|listed| listed.name == tool);
        if listed.is_none_or(|listed| mine.right(listed).0 == Right::Block) {
            return Err(is_off());
        }
        let line = self.line(using, &added).await?;
        let outcome = call::begin(&line, tool, input).await;
        self.after(using, &added, outcome)
    }

    /// Goes on with a call after somebody has answered the questions of the server.
    pub async fn go_on(&self, who: Who, id: Uuid, questions: &[Question], then: Then, said: &Said) -> Result<Outcome> {
        let (using, added) = self.usable(who, id)?;
        let line = self.line(using, &added).await?;
        let outcome = call::go_on(&line, questions, then, said).await;
        self.after(using, &added, outcome)
    }

    /// Reads something that a server has besides its tools.
    async fn read(&self, using: Use, added: &Added, address: &str) -> Result<Output> {
        let line = self.line(using, added).await?;
        let read = call::read(&line, address).await;
        self.after(using, added, read)
    }

    fn usable(&self, who: Who, id: Uuid) -> Result<(Use, Added)> {
        let added = self.get(who, id)?;
        Ok((added.used_by(who.user), added))
    }

    /// Notices when a server does not let the hub in any more.
    fn after<T>(&self, using: Use, added: &Added, result: Result<T, Failed>) -> Result<T> {
        let error = match result {
            Ok(outcome) => {
                self.used(using).change(|now| now.last_used = Instant::now());
                return Ok(outcome);
            }
            Err(Failed::Said(why)) => return Err(Error::Later(why)),
            Err(Failed::Service(error)) => error,
        };
        if let Some(challenge) = error.auth_challenge() {
            let state = State::SignIn { challenge: Some(challenge.to_owned()) };
            self.set_state(using, added, state);
            return Err(sign_in_first(&added.name));
        }
        Err(Error::Later(match error {
            ServiceError::McpError(error) => format!("The server says: {}", error.message),
            ServiceError::TransportSend(error) => {
                tracing::info!("A server did not get a request: {error}");
                "The server can't be reached".into()
            }
            other => format!("The server did not answer properly: {other}"),
        }))
    }

    fn keeper(&self, using: Use) -> Keeper {
        self.0.store.keeper(using.user, using.connector)
    }

    fn file(&self, using: Use) -> PathBuf {
        self.0.folder.join(format!("{}-{}.json", using.connector, using.user))
    }

    fn used(&self, using: Use) -> Arc<Used> {
        let mut used = lock(&self.0.used);
        let new = || {
            let catalog = Catalog::open(&self.file(using));
            let now = Now { catalog, state: State::Quiet, last_used: Instant::now() };
            Arc::new(Used { line: Default::default(), now: RwLock::new(now) })
        };
        used.entry(using).or_insert_with(new).clone()
    }

    fn set_state(&self, using: Use, added: &Added, state: State) {
        let used = self.used(using);
        let has_changed = used.change(|now| {
            let has_changed = std::mem::discriminant(&now.state) != std::mem::discriminant(&state);
            now.state = state;
            has_changed
        });
        if has_changed {
            self.tell(added);
        }
    }

    /// Everything filled in with what the person has said.
    fn filled(&self, added: &Added, using: Use) -> Result<Server> {
        let mine = self.0.store.mine(using.user, using.connector)?;
        added.server.clone().filled(&mine.answers).map_err(|missing| {
            let label = |name: &String| {
                added.server.blanks.iter().find(|blank| blank.name == *name).map_or(name.clone(), |b| b.label.clone())
            };
            let missing: Vec<String> = missing.iter().map(label).collect();
            Error::Invalid(format!("{} is not set up yet. Missing: {}", added.name, missing.join(", ")))
        })
    }

    /// The connection to a server, the one that is there or a new one.
    async fn line(&self, using: Use, added: &Added) -> Result<Arc<Line>> {
        let used = self.used(using);
        used.change(|now| now.last_used = Instant::now());
        let mut line = used.line.lock().await;
        if let Some(line) = line.as_ref().filter(|line| !line.is_closed()) {
            return Ok(line.clone());
        }
        *line = None;
        let Way::Address { url, headers, is_old, .. } = self.filled(added, using)?.way else {
            return Err(Error::NotFound);
        };
        let reach = self.0.outside.reach(added.is_at_home);
        let is_old = used.now().catalog.map_or(is_old, |catalog| catalog.is_old);
        let way = line::Way { address: url, headers, is_old };
        let connected = match self.keeper(using).open(&reach, &way.address).await {
            Ok(key) => Line::connect(&way, &reach, key).await,
            Err(error) => {
                tracing::info!("The key for a server can't be used: {error}");
                Err(NoLine::Trouble("The service where you signed in can't be reached".into()))
            }
        };
        match connected {
            Ok(new) => {
                let new = Arc::new(new);
                *line = Some(new.clone());
                self.set_state(using, added, State::Ready);
                self.close_when_idle(using);
                Ok(new)
            }
            Err(NoLine::SignIn(challenge)) => {
                self.set_state(using, added, State::SignIn { challenge });
                Err(sign_in_first(&added.name))
            }
            Err(NoLine::Trouble(what)) => {
                self.set_state(using, added, State::Trouble { what: what.clone(), since: Instant::now() });
                Err(Error::Later(what.why))
            }
        }
    }

    fn close_when_idle(&self, using: Use) {
        let inner = Arc::downgrade(&self.0);
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(IDLE).await;
                let Some(inner) = inner.upgrade() else { return };
                let used = Self(inner).used(using);
                let mut line = used.line.lock().await;
                // Somebody who waits for an answer holds on to it, too.
                let is_in_use = line.as_ref().is_some_and(|line| Arc::strong_count(line) > 1);
                if line.is_none() || (!is_in_use && used.now().last_used.elapsed() >= IDLE) {
                    *line = None;
                    return;
                }
            }
        });
    }

    async fn hang_up(&self, using: Use) {
        *self.used(using).line.lock().await = None;
    }

    /// Asks a server what it can do, and remembers it. Goes on even if nobody waits for it any more, because an app can
    /// be closed at any time.
    async fn check(&self, using: Use, added: &Added) {
        self.set_state(using, added, State::Connecting);
        let (all, added) = (self.clone(), added.clone());
        let checking = tokio::spawn(async move {
            match all.line(using, &added).await {
                Ok(line) => all.read_catalog(using, &added, &line).await,
                Err(Error::Invalid(_)) => all.set_state(using, &added, State::Quiet),
                Err(_) => {}
            }
        });
        if let Err(error) = checking.await {
            tracing::error!("A server could not be checked: {error}");
        }
    }

    async fn read_catalog(&self, using: Use, added: &Added, line: &Arc<Line>) {
        let catalog = match self.after(using, added, Catalog::read(line).await.map_err(Failed::from)) {
            Ok(catalog) => Arc::new(catalog),
            Err(Error::SignIn(_)) => return,
            Err(error) => {
                let state = State::Trouble { what: error.to_string().into(), since: Instant::now() };
                return self.set_state(using, added, state);
            }
        };
        catalog.save(&self.file(using));
        if let Some(title) = &catalog.title
            && let Ok(Some(now)) = self.0.store.get(added.id)
            && now.has_no_name
        {
            let named = Added { name: name(title, &now.name), has_no_name: false, ..now };
            if let Err(error) = self.0.store.put(&named) {
                tracing::error!("A connector keeps its address as its name: {error}");
            }
        }
        let has_changed = self.used(using).change(|now| {
            let is_same = now.catalog.as_ref().is_some_and(|before| before.is_same(&catalog));
            now.catalog = Some(catalog);
            now.state = State::Ready;
            !is_same
        });
        if has_changed {
            self.tell(added);
        }
    }

    /// Asks a server again what it can do, if that is long ago. Nobody waits for it.
    fn keep_fresh(&self, using: Use, added: &Added) {
        let now = self.used(using).now();
        let is_due = match &now.state {
            State::Connecting | State::SignIn { .. } => false,
            State::Trouble { since, .. } => since.elapsed() >= REST,
            State::Quiet | State::Ready => now.catalog.as_ref().is_none_or(|catalog| !catalog.is_fresh()),
        };
        // Somebody has to fill in something first.
        if !is_due || self.filled(added, using).is_err() {
            return;
        }
        self.used(using).change(|now| now.state = State::Connecting);
        let (all, added) = (self.clone(), added.clone());
        tokio::spawn(async move { all.check(using, &added).await });
    }

    /// Everybody who can see a connector hears that something is new.
    fn tell(&self, added: &Added) {
        let to = match added.audience {
            Audience::Private => To::User(added.owner),
            Audience::Home => To::Everyone,
            Audience::Circle(id) => To::User(id),
        };
        self.0.live.tell(to, CONNECTORS);
        if matches!(added.audience, Audience::Circle(_)) {
            self.0.live.tell(To::User(added.owner), CONNECTORS);
        }
    }
}

fn sign_in_first(name: &str) -> Error {
    Error::SignIn(format!("The person has to sign in to {name} first"))
}

fn name(wanted: &str, otherwise: &str) -> String {
    let wanted: String = wanted.trim().chars().take(60).collect();
    if wanted.is_empty() { otherwise.to_owned() } else { wanted }
}

/// `Home_Assistant` for `Home Assistant`, and `Home_Assistant_2` if somebody has two.
fn handle(name: &str, taken: &mut HashSet<String>) -> String {
    let mut plain = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            plain.push(c);
        } else if !plain.is_empty() && !plain.ends_with('_') {
            plain.push('_');
        }
    }
    let plain: String = plain.chars().take(20).collect();
    let plain = match plain.trim_end_matches('_') {
        "" => "Connector",
        plain => plain,
    };
    let mut all = std::iter::once(plain.to_owned()).chain((2..).map(|number| format!("{plain}_{number}")));
    // Nobody can tell two apart that differ only in their capitals.
    all.find(|one| taken.insert(one.to_lowercase())).expect("numbers never end")
}

fn place(server: &Server) -> ConnectorPlace {
    match &server.way {
        Way::Address { url, .. } if is_at_home(url) => ConnectorPlace::AtHome { address: url.clone() },
        Way::Address { url, .. } => {
            ConnectorPlace::Internet { address: url.clone(), site: owner_of(url).unwrap_or_default() }
        }
        Way::Program { command, args, .. } => {
            let words = std::iter::once(command).chain(args).map(String::as_str);
            ConnectorPlace::Program { command: words.collect::<Vec<_>>().join(" ") }
        }
    }
}

fn blank(blank: &servers::Blank) -> Blank {
    Blank {
        name: blank.name.clone(),
        label: blank.label.clone(),
        about: blank.about.clone(),
        is_secret: blank.kind == servers::Kind::Secret,
        default: blank.default.clone(),
        choices: blank.choices.clone(),
        is_needed: blank.is_needed,
    }
}

impl Mine {
    /// What the assistant may do with a tool, and whether the server has changed it since somebody said so.
    fn right(&self, tool: &Listed) -> (Right, bool) {
        let usual = if tool.does == Does::Reads { Right::Allow } else { Right::Ask };
        match self.rights.get(&tool.name) {
            None => (usual, false),
            // A no stays a no, whatever the server says.
            Some(allowed) if allowed.mark == tool.mark || allowed.right != Right::Allow => (allowed.right, false),
            Some(_) => (Right::Ask, true),
        }
    }
}
