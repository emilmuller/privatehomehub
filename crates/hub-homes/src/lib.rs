//! Homes that are connected with this one.
//!
//! Two homes connect with an invitation, a link that works once. From then on their hubs stay in touch (`hub-bridge`),
//! and everything social between homes builds on that: chats, calls, photos, calendars, and AIs that ask each other.
//!
//! **Nothing is shared by connecting.** What another home may see is one list for the whole hub ([`Homes::share`]), so
//! people find all of it in one place and can take it back there. A feature with things that people can share
//!
//! - is [`Shareable`], which gives it the dialog, the lists on both sides and news about changes,
//! - exports a router whose handlers take [`FromHome`], and asks [`Homes::given`] in every one of them,
//! - shows what [`Homes::got`] says that others share, and looks again at [`HomeNews::Shared`].
//!
//! What is not a thing of its own, such as who can be found, uses [`Homes::share`] and [`Homes::stop_sharing`] directly.
//!
//! To talk to another home it has
//!
//! - [`Homes::ask`], [`Homes::get`] and [`Homes::post`] for requests that need an answer now,
//! - [`Homes::post_later`] for what has to arrive one day, in order,
//! - [`Homes::tell`] to say that something changed, like `hub_live` does for apps,
//! - [`Homes::news`] to hear when homes come, go and change something,
//! - [`Homes::learn`] to look at what changed there, and keep a copy that is always right in the end,
//! - [`Homes::flow`] for packets that may get lost, for calls.
//!
//! And because people should know what leaves their home, it says so with [`Homes::gave`] and [`Homes::sent`].
//!
//! The hub only goes out into the internet while it is connected with somebody or has an open invitation.

mod activity;
mod door;
mod learn;
mod routes;
mod sharing;
mod store;
mod work;

use std::{
    collections::{BTreeSet, HashMap, HashSet},
    sync::{
        Arc, Mutex, PoisonError, RwLock,
        atomic::{AtomicUsize, Ordering},
    },
    task::Poll,
    time::Duration,
};

use aws_lc_rs::digest::{SHA256, digest};
use axum::{
    Router,
    body::{Body, to_bytes},
    extract::Request,
    http::{Method, Uri, header::CONTENT_TYPE},
    response::Response,
};
use futures::{FutureExt, StreamExt, future::BoxFuture, stream};
use hub_bridge::{Bridge, BridgeError, Doorkeeper, LAST_WORDS, Place, Reach, Welcome};
use hub_crypto::secret::new_secret;
use hub_home::{Circles, Home, Journal};
use hub_live::{Live, To};
use hub_protocol::{
    Audience, HubKey, Problem, ProblemCode, clean_name,
    homes::{
        Access, ConnectHome, HOMES, HomeInvitation, HomeLink, HomeShare, HomeState, INVITATION_DAYS, LetFind,
        OpenInvitation, OtherHome, PEOPLE, PersonElsewhere, Received,
    },
};
use hub_tls::HubIdentity;
use hub_vault::Vault;
use jiff::{SignedDuration, Timestamp};
use serde::{Serialize, de::DeserializeOwned};
use sqlx::PgPool;
use tokio::sync::{Notify, broadcast, oneshot};
use uuid::Uuid;

pub use activity::{Content, Gave, Parcel};
pub use door::{FromHome, between_homes};
pub use hub_bridge::{Flow, FlowSender, Reach as HowFar, Relays};
pub use routes::router;
pub use sharing::{Around, Extent, Given, Got, Shareable, Shared, Sharer, Thing, stays_here};

use door::{Card, Meet, Resident};
use sharing::SHARED;
use store::{ShareRow, Store};

/// How long another hub gets to begin an answer.
const PATIENCE: Duration = Duration::from_secs(20);
/// The same once it has a large file, which it has to put away first.
const PATIENCE_WITH_FILES: Duration = Duration::from_secs(10 * 60);

/// The largest answer that is read in one piece. What may be larger goes through [`Homes::ask`].
const LARGEST_ANSWER: usize = 8 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum HomesError {
    #[error("not found")]
    NotFound,
    #[error("only someone else can change that")]
    NotAllowed,
    #[error("the invitation is no longer valid")]
    LinkNotValid,
    /// Words for people.
    #[error("{0}")]
    Refused(String),
    /// What the other hub answered instead.
    #[error("the other home responded: {0}")]
    Answered(Problem),
    #[error("the other home sent an invalid response")]
    Nonsense,
    #[error(transparent)]
    Bridge(#[from] BridgeError),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
    #[error(transparent)]
    Home(#[from] hub_home::HomeError),
    #[error(transparent)]
    Vault(#[from] hub_vault::VaultError),
    /// The part of the hub that knows a thing could not say what it is.
    #[error(transparent)]
    Thing(#[from] anyhow::Error),
}

impl HomesError {
    /// Whether it may work later, because the other home was only not there.
    pub fn is_away(&self) -> bool {
        matches!(self, Self::Bridge(_))
    }
}

pub type Result<T, E = HomesError> = std::result::Result<T, E>;

/// What happens with other homes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HomeNews {
    /// There is a connection now, and anything may have changed there since the last one. Can be said twice.
    Came(Uuid),
    Went(Uuid),
    /// Something with this topic changed there.
    Changed(Uuid, String),
    /// It shares something else with this home now, see [`Homes::got`].
    Shared(Uuid),
    /// These homes are not connected any more, whoever ended it.
    Ended(Uuid),
}

/// Something that another home may see from now on.
#[derive(Debug, Clone, Copy)]
pub struct Share<'a> {
    /// The part of the hub it belongs to, always the same word.
    pub area: &'a str,
    /// What it is there, usually an id.
    pub item: &'a str,
    /// What people call it.
    pub label: &'a str,
    /// The account that shares it.
    pub by: Uuid,
    /// Who at home may know. If it is private, only `by` sees it in the list.
    pub audience: Audience,
    /// What the other home can do with it.
    pub access: Access,
    /// See [`Thing::shows`].
    pub shows: &'a [String],
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Viewer {
    pub account: Uuid,
    pub person: Uuid,
    pub is_owner: bool,
}

/// Cheap to clone.
#[derive(Clone)]
pub struct Homes(Arc<Inner>);

struct Inner {
    store: Store,
    vault: Vault,
    home: Home,
    circles: Circles,
    journal: Journal,
    live: Live,
    identity: Arc<HubIdentity>,
    /// What the network layer knows this hub by.
    secret: [u8; 32],
    reach: Reach,
    /// Taken away when the hub stops, because it holds on to everything that answers.
    router: RwLock<Option<Router>>,
    /// The parts of the hub with things that can be shared, by their areas. Taken away like the router.
    kinds: RwLock<HashMap<&'static str, Arc<dyn Shareable>>>,
    bridge: RwLock<Option<Bridge>>,
    /// How many are inviting or connecting somebody right now, and need the bridge.
    needed: AtomicUsize,
    /// Held while the bridge is opened or closed.
    building: tokio::sync::Mutex<()>,
    /// The connected ones, without those that have ended it.
    known: RwLock<HashMap<HubKey, FromHome>>,
    news: broadcast::Sender<HomeNews>,
    telling: Mutex<HashMap<Uuid, BTreeSet<String>>>,
    /// What somebody looks at in other homes right now, and how to have them look once more.
    learning: Mutex<HashMap<(Uuid, String), Arc<Notify>>>,
    /// Homes that somebody brings the waiting requests to, and whether there are more by now.
    delivering: Mutex<HashMap<Uuid, bool>>,
    today: Mutex<activity::Today>,
}

/// Keeps the bridge open for as long as it is there.
struct Needs(Homes);

impl Drop for Needs {
    fn drop(&mut self) {
        self.0.0.needed.fetch_sub(1, Ordering::SeqCst);
        let homes = self.0.clone();
        tokio::spawn(async move { homes.tend().await });
    }
}

/// Decides who may talk to this hub.
struct Porter(Homes);

impl Doorkeeper for Porter {
    fn welcomes(&self, hub: HubKey) -> BoxFuture<'_, Welcome> {
        async move {
            if self.0.known(hub).is_some() {
                return Welcome::Home;
            }
            match self.0.0.store.open_invitations().await {
                Ok(open) if !open.is_empty() => Welcome::Guest,
                _ => Welcome::Nobody,
            }
        }
        .boxed()
    }
}

fn fingerprint(secret: &str) -> Vec<u8> {
    digest(&SHA256, secret.as_bytes()).as_ref().to_vec()
}

/// Somebody whom another home can find.
fn findable<'a>(person: &'a str, name: &'a str, by: Uuid) -> Share<'a> {
    Share { area: PEOPLE, item: person, label: name, by, audience: Audience::Home, access: Access::Read, shows: &[] }
}

impl Homes {
    pub async fn open(
        pool: PgPool,
        vault: Vault,
        (home, circles, journal): (Home, Circles, Journal),
        live: Live,
        identity: HubIdentity,
        secret: [u8; 32],
        reach: Reach,
    ) -> anyhow::Result<Self> {
        sqlx::migrate!().run(&pool).await?;
        let homes = Self(Arc::new(Inner {
            store: Store(pool),
            vault,
            home,
            circles,
            journal,
            live,
            identity: Arc::new(identity),
            secret,
            reach,
            router: RwLock::default(),
            kinds: RwLock::default(),
            bridge: RwLock::default(),
            needed: AtomicUsize::new(0),
            building: tokio::sync::Mutex::default(),
            known: RwLock::default(),
            news: broadcast::channel(1024).0,
            telling: Mutex::default(),
            learning: Mutex::default(),
            delivering: Mutex::default(),
            today: Mutex::default(),
        }));
        homes.remember().await?;
        Ok(homes)
    }

    /// What other homes can ask for, from [`between_homes`]. Nobody is let in before this.
    pub fn opens(&self, router: Router) {
        *self.0.router.write().unwrap_or_else(PoisonError::into_inner) = Some(router);
    }

    pub(crate) fn vault(&self) -> &Vault {
        &self.0.vault
    }

    fn bridge(&self) -> Result<Bridge> {
        let bridge = self.0.bridge.read().unwrap_or_else(PoisonError::into_inner).clone();
        bridge.ok_or(HomesError::Bridge(BridgeError::Away))
    }

    fn needs_bridge(&self) -> Needs {
        self.0.needed.fetch_add(1, Ordering::SeqCst);
        Needs(self.clone())
    }

    fn changed(&self) {
        self.0.live.tell(To::Everyone, HOMES);
    }

    async fn remember(&self) -> Result<()> {
        let homes = self.0.store.homes().await?;
        let connected = homes.into_iter().filter(|home| home.ended_at.is_none());
        let known = connected.map(|home| (home.key.0, FromHome { id: home.id, key: home.key.0, name: home.name }));
        *self.0.known.write().unwrap_or_else(PoisonError::into_inner) = known.collect();
        Ok(())
    }

    pub(crate) fn known(&self, hub: HubKey) -> Option<FromHome> {
        self.0.known.read().unwrap_or_else(PoisonError::into_inner).get(&hub).cloned()
    }

    /// All homes that are connected, also those that are away.
    pub fn connected(&self) -> Vec<FromHome> {
        self.0.known.read().unwrap_or_else(PoisonError::into_inner).values().cloned().collect()
    }

    fn key(&self, home: Uuid) -> Result<HubKey> {
        let homes = self.0.known.read().unwrap_or_else(PoisonError::into_inner);
        homes.values().find(|known| known.id == home).map(|known| known.key).ok_or(HomesError::NotFound)
    }

    // Talking to them

    pub fn news(&self) -> broadcast::Receiver<HomeNews> {
        self.0.news.subscribe()
    }

    /// Whether there is a connection to that home right now.
    pub fn is_here(&self, home: Uuid) -> bool {
        self.key(home).and_then(|key| Ok(self.bridge()?.is_here(key))).unwrap_or(false)
    }

    /// The homes that this one has not reached for so many days. They may share something else by now, and cannot say so.
    pub async fn silent_for(&self, days: i32) -> Result<Vec<Uuid>> {
        let mut silent = self.0.store.silent_for(days).await?;
        silent.retain(|home| !self.is_here(*home));
        Ok(silent)
    }

    /// Sends a request to a route that the other hub opens for homes, such as `/people`. Both bodies can be streams of
    /// any length. It fails at once if the home is away, and does not look at what the answer says.
    pub async fn ask(&self, home: Uuid, request: Request) -> Result<Response> {
        self.ask_hub(self.key(home)?, request, tokio::time::sleep(PATIENCE)).await
    }

    /// Like [`Self::ask`], for a body that takes a while to get there. The other hub has time until all of it has
    /// arrived, and to do something with it.
    pub async fn hand_over(&self, home: Uuid, request: Request) -> Result<Response> {
        let (last, all_sent) = oneshot::channel::<()>();
        let mut last = Some(last);
        let end = stream::poll_fn(move |_| {
            last.take();
            Poll::Ready(None)
        });
        let request = request.map(|body| Body::from_stream(body.into_data_stream().chain(end)));
        let too_long = async {
            _ = all_sent.await;
            tokio::time::sleep(PATIENCE_WITH_FILES).await;
        };
        self.ask_hub(self.key(home)?, request, too_long).await
    }

    async fn ask_hub(&self, hub: HubKey, mut request: Request, too_long: impl Future) -> Result<Response> {
        let path = request.uri().path_and_query().map_or("/", |path| path.as_str());
        *request.uri_mut() = Uri::try_from(format!("/v1{path}")).map_err(|_| HomesError::NotFound)?;
        let bridge = self.bridge()?;
        tokio::select! {
            answer = bridge.request(hub, request) => Ok(answer?),
            _ = too_long => Err(BridgeError::Away.into()),
        }
    }

    /// What another hub answered, or what it says went wrong.
    pub async fn read<T: DeserializeOwned>(answer: Response) -> Result<T> {
        let status = answer.status();
        let body = to_bytes(answer.into_body(), LARGEST_ANSWER).await.map_err(|_| HomesError::Nonsense)?;
        if status.is_success() {
            let body: &[u8] = if body.is_empty() { b"null" } else { &body };
            return serde_json::from_slice(body).map_err(|_| HomesError::Nonsense);
        }
        Err(serde_json::from_slice(&body).map_or(HomesError::Nonsense, HomesError::Answered))
    }

    pub async fn get<T: DeserializeOwned>(&self, home: Uuid, path: &str) -> Result<T> {
        let request = Request::get(path).body(Body::empty()).map_err(|_| HomesError::NotFound)?;
        Self::read(self.ask(home, request).await?).await
    }

    pub async fn post<T: DeserializeOwned>(&self, home: Uuid, path: &str, body: &impl Serialize) -> Result<T> {
        self.send(home, Method::POST, path, body).await
    }

    pub async fn send<T: DeserializeOwned>(
        &self,
        home: Uuid,
        method: Method,
        path: &str,
        body: &impl Serialize,
    ) -> Result<T> {
        let mut request = json(path, serde_json::to_vec(body).expect("plain data"))?;
        *request.method_mut() = method;
        Self::read(self.ask(home, request).await?).await
    }

    /// Like [`Self::post`], but it waits here until the other hub has taken it, also through restarts. What is sent this
    /// way to one home arrives in order. It can arrive twice, so the other side has to know it again.
    pub async fn post_later(&self, home: Uuid, path: &str, body: &impl Serialize) -> Result<()> {
        self.0.store.wait(home, path, &serde_json::to_vec(body).expect("plain data")).await?;
        self.deliver(home);
        Ok(())
    }

    /// Packets that may get lost. Both hubs open the flow with the same number.
    pub fn flow(&self, home: Uuid, number: u64) -> Result<Flow> {
        Ok(self.bridge()?.flow(self.key(home)?, number))
    }

    // Who may see what

    pub async fn share(&self, home: Uuid, share: Share<'_>) -> Result<()> {
        let earlier = self.0.store.given(home, share.area, share.item).await?;
        if self.share_quietly(home, share).await? {
            self.note_shared(home, &share, earlier).await;
        }
        Ok(())
    }

    /// Answers whether anything about it is new.
    async fn share_quietly(&self, home: Uuid, share: Share<'_>) -> Result<bool> {
        self.key(home)?;
        let is_new = self.0.store.share(home, &share).await?;
        if is_new {
            self.changed();
            self.tell(home, share.area);
            self.tell(home, SHARED);
        }
        Ok(is_new)
    }

    /// For something that people call something else now.
    pub async fn rename_share(&self, area: &str, item: &str, label: &str) -> Result<()> {
        if self.0.store.rename_share(area, item, label).await? {
            self.changed();
        }
        Ok(())
    }

    pub async fn stop_sharing(&self, home: Uuid, area: &str, item: &str) -> Result<()> {
        let stopped = self.0.store.stop_sharing(Some(home), area, item).await?;
        self.note_all_stopped(stopped, false).await;
        Ok(())
    }

    /// For something that is gone.
    pub async fn stop_sharing_everywhere(&self, area: &str, item: &str) -> Result<()> {
        let stopped = self.0.store.stop_sharing(None, area, item).await?;
        self.note_all_stopped(stopped, true).await;
        Ok(())
    }

    async fn note_all_stopped(&self, stopped: Vec<ShareRow>, is_gone: bool) {
        for share in stopped {
            self.changed();
            self.tell(share.home, &share.area);
            self.tell(share.home, SHARED);
            self.note_stopped(share, is_gone).await;
        }
    }

    /// Which of the connected homes may see what of one area.
    pub async fn who_sees(&self, area: &str) -> Result<HashMap<String, Vec<Uuid>>> {
        let connected: HashSet<Uuid> = self.connected().iter().map(|home| home.id).collect();
        let mut seen: HashMap<String, Vec<Uuid>> = HashMap::new();
        for (item, home) in self.0.store.who_sees(area).await? {
            if connected.contains(&home) {
                seen.entry(item).or_default().push(home);
            }
        }
        Ok(seen)
    }

    /// Which homes see something, each with the account that shared it.
    pub async fn shares(&self, area: &str, item: &str) -> Result<Vec<(Uuid, Uuid)>> {
        Ok(self.0.store.shares_of(area, item).await?.into_iter().map(|share| (share.home, share.by)).collect())
    }

    /// Everything of one area that a home may see.
    pub async fn shared(&self, home: Uuid, area: &str) -> Result<Vec<String>> {
        self.0.store.shared(home, area).await
    }

    /// Whether a home may see this. Everything that nobody shared is a no.
    pub async fn may(&self, home: Uuid, area: &str, item: &str) -> Result<bool> {
        self.0.store.may(home, area, item).await
    }

    pub(crate) async fn let_find(&self, account: Uuid, home: Uuid, find: LetFind) -> Result<()> {
        let LetFind { person, on } = find;
        if self.0.vault.decides_for(account, &[person]).await?.is_empty() {
            return Err(HomesError::NotAllowed);
        }
        if !on {
            return self.stop_sharing(home, PEOPLE, &person.to_string()).await;
        }
        let person = self.0.home.person(person).await?.ok_or(HomesError::NotFound)?;
        self.share(home, findable(&person.id.to_string(), &person.name, account)).await
    }

    /// Answers with their names.
    async fn let_people_find(&self, home: Uuid, by: Uuid, find: &[Uuid]) -> Result<Vec<String>> {
        let mut people = self.0.home.people().await?;
        people.retain(|person| find.contains(&person.id));
        for person in &people {
            self.share_quietly(home, findable(&person.id.to_string(), &person.name, by)).await?;
        }
        Ok(people.into_iter().map(|person| person.name).collect())
    }

    /// Everybody in connected homes who can be found from here.
    pub async fn people_elsewhere(&self) -> Result<Vec<(FromHome, PersonElsewhere)>> {
        let homes = self.connected();
        let people = self.0.store.people().await?.into_iter();
        Ok(people
            .filter_map(|person| {
                let home = homes.iter().find(|home| home.id == person.home)?.clone();
                Some((home, person.person()))
            })
            .collect())
    }

    /// How other hubs know this one.
    pub fn my_key(&self) -> HubKey {
        self.0.identity.key()
    }

    /// Somebody of a home as that home knows them, and as this one does.
    pub async fn known_elsewhere(&self) -> Result<HashMap<(HubKey, Uuid), PersonElsewhere>> {
        let homes = self.connected();
        let people = self.0.store.people().await?.into_iter();
        let known = people.filter_map(|person| {
            let home = homes.iter().find(|home| home.id == person.home)?;
            Some(((home.key, person.theirs), person.person()))
        });
        Ok(known.collect())
    }

    /// Everybody here who can be found from that home.
    pub(crate) async fn residents(&self, home: Uuid) -> Result<Vec<Resident>> {
        let shared: HashSet<String> = self.shared(home, PEOPLE).await?.into_iter().collect();
        let accounts: HashMap<Uuid, Uuid> =
            self.0.vault.owners().await?.into_iter().map(|(account, person)| (person, account)).collect();
        let mut pictures: HashMap<Uuid, String> =
            self.0.vault.pictures().await?.into_iter().map(|picture| (picture.person, picture.version)).collect();
        let people = self.0.home.people().await?.into_iter().filter(|person| shared.contains(&person.id.to_string()));
        let resident = |person: hub_protocol::Person| Resident {
            id: person.id,
            account: accounts.get(&person.id).copied(),
            picture: pictures.remove(&person.id),
            name: person.name,
        };
        Ok(people.map(resident).collect())
    }

    pub(crate) async fn picture(&self, person: Uuid) -> Result<Option<Vec<u8>>> {
        self.0.store.picture(person).await
    }

    // What people see

    pub(crate) async fn overview(&self, viewer: Viewer) -> Result<hub_protocol::homes::Homes> {
        let store = &self.0.store;
        let accounts: HashMap<Uuid, Uuid> = self.0.vault.owners().await?.into_iter().collect();
        let mut people: HashMap<Uuid, Vec<_>> = HashMap::new();
        let mut known: HashMap<(Uuid, Uuid), Uuid> = HashMap::new();
        for person in store.people().await? {
            known.insert((person.home, person.theirs), person.id);
            people.entry(person.home).or_default().push(person.person());
        }
        let mut received: HashMap<Uuid, Vec<_>> = HashMap::new();
        for got in store.received().await? {
            received.entry(got.home).or_default().push(Received {
                id: got.id,
                access: got.access(),
                by: got.by.and_then(|by| known.get(&(got.home, by)).copied()),
                since: got.since.to_jiff(),
                is_hidden: got.hidden,
                area: got.area,
                name: got.name,
                icon: got.icon,
            });
        }
        let all_shares = store.shares().await?;
        let family: Vec<Uuid> = self.0.home.people().await?.into_iter().map(|person| person.id).collect();
        let mine = self.0.vault.decides_for(viewer.account, &family).await?;
        let mut shares: HashMap<Uuid, Vec<_>> = HashMap::new();
        let sees = |share: &ShareRow| match share.audience {
            Audience::Home => true,
            Audience::Private => share.by == viewer.account,
            // Also not whoever shared it, once they are not in there any more.
            Audience::Circle(id) => self.0.circles.for_person(id, viewer.person).is_some(),
        };
        for share in all_shares.into_iter().filter(sees) {
            // Whether somebody can be found is their own decision, also if the owner of the hub looks.
            let is_mine = match share.area.as_str() {
                PEOPLE => share.item.parse().is_ok_and(|person: Uuid| mine.contains(&person)),
                // Everybody who sees something decides who else does.
                _ => true,
            };
            shares.entry(share.home).or_default().push(HomeShare {
                id: share.id,
                by: accounts.get(&share.by).copied(),
                since: share.since.to_jiff(),
                area: share.area,
                item: share.item,
                label: share.label,
                access: share.access.0,
                is_mine,
            });
        }
        let bridge = self.bridge().ok();
        let homes = store.homes().await?.into_iter().map(|home| OtherHome {
            id: home.id,
            number: home.key.0.short(),
            since: home.since.to_jiff(),
            state: match home.ended_at {
                Some(at) => HomeState::Ended { at: at.to_jiff() },
                None if bridge.as_ref().is_some_and(|bridge| bridge.is_here(home.key.0)) => HomeState::Here,
                None => HomeState::Away { since: home.seen_at.map(|at| at.to_jiff()) },
            },
            way: bridge.as_ref().and_then(|bridge| bridge.way(home.key.0)),
            people: people.remove(&home.id).unwrap_or_default(),
            shares: shares.remove(&home.id).unwrap_or_default(),
            received: received.remove(&home.id).unwrap_or_default(),
            name: home.name,
        });
        let homes = homes.collect();
        let mut invitations = Vec::new();
        if viewer.is_owner {
            invitations.extend(store.open_invitations().await?.into_iter().map(|open| OpenInvitation {
                id: open.id,
                made_at: open.made_at.to_jiff(),
                expires_at: open.expires_at.to_jiff(),
            }));
        }
        Ok(hub_protocol::homes::Homes {
            homes,
            invitations,
            decides_for: family.into_iter().filter(|person| mine.contains(person)).collect(),
            number: self.0.identity.key().short(),
            is_online: matches!(self.0.reach, Reach::Internet { .. }),
        })
    }

    // Connecting

    async fn card(&self, place: Place) -> Result<Card> {
        Ok(Card { name: self.0.vault.hub().await?.name, place })
    }

    /// Whom of these people the account can let others find.
    async fn may_let_find(&self, account: Uuid, find: &[Uuid]) -> Result<Vec<Uuid>> {
        Ok(self.0.vault.decides_for(account, find).await?.into_iter().collect())
    }

    pub(crate) async fn invite(&self, by: Uuid, find: &[Uuid]) -> Result<HomeInvitation> {
        let _needs = self.needs_bridge();
        let bridge = self.open_bridge().await?;
        let (id, secret) = (Uuid::now_v7(), new_secret());
        let expires_at = Timestamp::now() + SignedDuration::from_hours(24 * INVITATION_DAYS);
        let find = self.may_let_find(by, find).await?;
        let mut place = bridge.settled_place().await;
        // From a relay the hubs find out the rest themselves, and people have to handle this link.
        if !place.relays.is_empty() {
            place.addresses.clear();
        } else if matches!(self.0.reach, Reach::Internet { .. }) {
            let why =
                "Your hub isn't connected to the internet right now, so other homes can't find it. Try again later";
            return Err(HomesError::Refused(why.into()));
        }
        let link = HomeLink {
            name: self.0.vault.hub().await?.name,
            hub_key: self.0.identity.key(),
            secret,
            place: serde_json::to_value(place).expect("plain data"),
            expires_at: expires_at.as_second(),
        };
        self.0.store.invite(id, &fingerprint(&link.secret), by, &find, expires_at).await?;
        self.changed();
        Ok(HomeInvitation { id, link: link.to_string(), expires_at })
    }

    pub(crate) async fn take_back(&self, invitation: Uuid) -> Result<()> {
        self.0.store.take_back(invitation).await?;
        self.changed();
        self.tend().await;
        Ok(())
    }

    /// Accepts the invitation of another home.
    pub(crate) async fn connect(
        &self,
        Viewer { account: by, person, .. }: Viewer,
        new: ConnectHome,
    ) -> Result<OtherHome> {
        let refused = |words: &str| HomesError::Refused(words.into());
        let link: HomeLink = new.link.parse().map_err(|_| refused("This isn't an invitation from another home"))?;
        if link.hub_key == self.0.identity.key() {
            return Err(refused("This invitation is from your own home. Send it to the other family"));
        }
        if link.is_expired() {
            return Err(HomesError::LinkNotValid);
        }
        let place: Place = serde_json::from_value(link.place)
            .map_err(|_| refused("This invitation is incomplete. Ask for a new one"))?;
        let _needs = self.needs_bridge();
        let bridge = self.open_bridge().await?;
        let id = self.meet(&bridge, by, link.hub_key, link.secret, place, &new.find).await?;
        let overview = self.overview(Viewer { account: by, person, is_owner: true }).await?;
        overview.homes.into_iter().find(|home| home.id == id).ok_or(HomesError::NotFound)
    }

    async fn meet(
        &self,
        bridge: &Bridge,
        by: Uuid,
        hub: HubKey,
        secret: String,
        place: Place,
        find: &[Uuid],
    ) -> Result<Uuid> {
        let not_there = "Their hub isn't responding. It has to be online while you connect";
        let visit = tokio::time::timeout(PATIENCE, bridge.visit(hub, &place)).await;
        match visit {
            Ok(Ok(_)) => {}
            // No invitation is open there, so this one is used or taken back.
            Ok(Err(BridgeError::TurnedAway)) => return Err(HomesError::LinkNotValid),
            Ok(Err(error)) => {
                tracing::info!(%error, "a home that invited this one cannot be reached");
                return Err(HomesError::Refused(not_there.into()));
            }
            Err(_) => return Err(HomesError::Refused(not_there.into())),
        }
        let card = self.card(bridge.settled_place().await).await?;
        let meet = json("/meet", serde_json::to_vec(&Meet { secret, card }).expect("plain data"))?;
        let theirs: Card = match Self::read(self.ask_hub(hub, meet, tokio::time::sleep(PATIENCE)).await?).await {
            Err(HomesError::Answered(problem)) if problem.code == ProblemCode::LinkNotValid => {
                return Err(HomesError::LinkNotValid);
            }
            other => other?,
        };
        let id = self.now_connected(hub, theirs, by, find, false).await?;
        // Only now do both know each other. Should this get lost, the next connection makes up for it.
        self.post::<()>(id, "/ready", &())
            .await
            .unwrap_or_else(|error| tracing::debug!(%error, "they do not know yet"));
        tokio::spawn(self.clone().came(hub));
        Ok(id)
    }

    async fn now_connected(
        &self,
        hub: HubKey,
        theirs: Card,
        by: Uuid,
        find: &[Uuid],
        is_invited: bool,
    ) -> Result<Uuid> {
        let name = clean_name(&theirs.name).map_err(|_| HomesError::Nonsense)?;
        let id = self.0.store.connect(hub, &name, &theirs.place, by).await?;
        self.remember().await?;
        let find = self.may_let_find(by, find).await?;
        let found = self.let_people_find(id, by, &find).await?;
        self.changed();
        if let Ok(bridge) = self.bridge() {
            bridge.keep(hub, theirs.place);
        }
        let inviter = if is_invited { Some(self.name_of(by).await?) } else { None };
        self.note_connected(id, inviter.as_deref(), &found).await;
        Ok(id)
    }

    /// What somebody with an account here is called.
    async fn name_of(&self, account: Uuid) -> Result<String> {
        let person = self.0.vault.owners().await?.into_iter().find(|(owner, _)| *owner == account);
        let person = match person {
            Some((_, person)) => self.0.home.person(person).await?,
            None => None,
        };
        Ok(person.map_or_else(|| "your home".into(), |person| person.name))
    }

    /// Another hub shows an invitation of ours.
    pub(crate) async fn met(&self, hub: HubKey, meet: Meet) -> Result<Card> {
        let accepted = self.0.store.accept(&fingerprint(&meet.secret), hub).await?;
        let accepted = accepted.ok_or(HomesError::LinkNotValid)?;
        let mine = self.card(self.bridge()?.place()).await?;
        self.now_connected(hub, meet.card, accepted.by, &accepted.find, true).await?;
        Ok(mine)
    }

    pub(crate) async fn introduced(&self, home: &FromHome, card: Card) -> Result<()> {
        let name = clean_name(&card.name).map_err(|_| HomesError::Nonsense)?;
        if let Ok(bridge) = self.bridge() {
            bridge.keep(home.key, card.place.clone());
        }
        if self.0.store.moved(home.id, &name, &card.place).await? {
            self.remember().await?;
            self.changed();
        }
        Ok(())
    }

    /// Ends the connection, or forgets a home that has ended it.
    pub(crate) async fn end(&self, home: Uuid) -> Result<()> {
        let found = self.0.store.homes().await?.into_iter().find(|known| known.id == home);
        let hub = found.ok_or(HomesError::NotFound)?.key.0;
        // From here on they get nothing any more, whatever else goes wrong.
        let was_connected = self.known(hub);
        self.0.store.remove(home).await?;
        self.remember().await?;
        self.changed();
        if let Ok(bridge) = self.bridge() {
            if was_connected.is_some() && bridge.is_here(hub) {
                let too_long = tokio::time::sleep(Duration::from_secs(3));
                _ = self.ask_hub(hub, json("/goodbye", Vec::new())?, too_long).await;
            }
            bridge.forget(hub);
        }
        _ = self.0.news.send(HomeNews::Ended(home));
        if let Some(home) = was_connected {
            self.note_ended(&home, false).await;
        }
        self.tend().await;
        Ok(())
    }

    /// The other home ended it.
    pub(crate) async fn ended_there(&self, hub: HubKey) -> Result<()> {
        let Some(home) = self.known(hub) else { return Ok(()) };
        self.0.store.ended(home.id).await?;
        self.remember().await?;
        self.changed();
        _ = self.0.news.send(HomeNews::Ended(home.id));
        self.note_ended(&home, true).await;
        if let Ok(bridge) = self.bridge() {
            bridge.forget(hub);
        }
        let homes = self.clone();
        tokio::spawn(async move {
            // The answer to what they said still has to go out.
            tokio::time::sleep(LAST_WORDS).await;
            homes.tend().await;
        });
        Ok(())
    }
}

fn json(path: &str, body: Vec<u8>) -> Result<Request> {
    let request = Request::builder().method(Method::POST).uri(path).header(CONTENT_TYPE, "application/json");
    request.body(body.into()).map_err(|_| HomesError::NotFound)
}
