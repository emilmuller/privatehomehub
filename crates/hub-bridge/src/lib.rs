//! Connects the hubs of different homes, wherever they are.
//!
//! Most homes cannot be called from the internet: their router lets nobody in. So both hubs go out, meet at a relay,
//! and from there find a direct way through their routers (iroh does that). If there is none, the relay goes on passing
//! packets on, and cannot open them.
//!
//! - [`Bridge::keep`] keeps one connection to another hub for as long as both are there.
//! - [`Bridge::request`] asks another hub something, over HTTP. What comes in goes to the router, with a [`Caller`].
//! - [`Bridge::flow`] sends packets that may get lost, for calls.
//!
//! Every connection is sealed with X25519 and ML-KEM-768 together, and both hubs prove who they are with the key of
//! their hub ([`hello`]). This crate knows nothing about people, invitations or what homes share.

mod hello;
mod http;

use std::{
    collections::{HashMap, HashSet},
    fmt,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use axum::{Router, extract::Request, response::Response};
use futures::{StreamExt, future::BoxFuture};
use hub_protocol::{HubKey, homes::Way};
use hub_reach::{Flows, ReachError};
use hub_tls::HubIdentity;
use iroh::{
    Endpoint, TransportAddr, Watcher,
    endpoint::{
        ConnectError, ConnectingError, Connection, ConnectionError, Incoming, QuicTransportConfig, TransportErrorCode,
        VarInt,
    },
};
use serde::{Deserialize, Serialize};
use tokio::{
    sync::{Notify, Semaphore, broadcast},
    task::JoinHandle,
};

use hello::Run;
pub use http::Caller;
pub use hub_protocol::Place;
pub use hub_reach::{Flow, FlowSender, Reach, Relays};

/// How a connection begins and what a request is. Everything else can grow without another number, see
/// `docs/between-homes.md`. A hub that knows two of them offers both, for as long as there are homes that only know one.
const PROTOCOL: &[u8] = b"homehub/home/1";

/// How often to try to reach a home that does not answer. It calls as well when it is back, so this may be rare.
const FIRST_PAUSE: Duration = Duration::from_secs(1);
const LONGEST_PAUSE: Duration = Duration::from_secs(5 * 60);

/// How long a hub may stay that comes with an invitation, or without one.
const VISIT: Duration = Duration::from_secs(60);

/// Two hubs that call each other at the same moment have two connections for that long.
const TWICE: Duration = Duration::from_secs(5);

/// What is on its way to a home that is forgotten has this long to arrive.
pub const LAST_WORDS: Duration = Duration::from_secs(1);

/// Strangers that prove who they are at the same time. Checking them costs something.
const KNOCKING: usize = 16;

#[derive(Debug, thiserror::Error)]
pub enum BridgeError {
    #[error("the other home can't be reached right now")]
    Away,
    #[error("the connection to the other home was lost: {0}")]
    Lost(String),
    #[error("{0}")]
    Hello(&'static str),
    /// One of the two hubs is too old for the other one.
    #[error("the other home has a version that this one can't connect to")]
    OtherVersion,
    #[error("the other home doesn't recognize this one")]
    TurnedAway,
    #[error("this is not an internet address")]
    Place,
    #[error("other homes can't be reached from here: {0}")]
    Setup(String),
}

impl From<ReachError> for BridgeError {
    fn from(error: ReachError) -> Self {
        Self::Setup(error.to_string())
    }
}

impl BridgeError {
    fn lost(error: impl fmt::Display) -> Self {
        Self::Lost(error.to_string())
    }
}

pub type Result<T, E = BridgeError> = std::result::Result<T, E>;

/// How another hub is received here. One that hears something else than this does not take it for a goodbye: it tries
/// again later.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Welcome {
    /// A connected home.
    Home,
    /// One that may show an invitation, and has to leave soon if it does not.
    Guest,
    /// One that has no business here.
    Nobody,
}

/// Decides who is let in. Asked for every new connection.
pub trait Doorkeeper: Send + Sync + 'static {
    fn welcomes(&self, hub: HubKey) -> BoxFuture<'_, Welcome>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum News {
    /// There is a new connection to this home, maybe next to another one. Either side may have missed what happened
    /// before.
    Came(HubKey),
    Went(HubKey),
    /// This home does not know us any more. It is not called again.
    TurnedAway(HubKey),
    /// What is sent to this home takes another way now, see [`Bridge::way`].
    Rerouted(HubKey),
    /// Its hub answers, but the two have no version in common, see [`Bridge::is_other_version`].
    OtherVersion(HubKey),
    /// This hub can be found somewhere else now, see [`Bridge::place`].
    Moved,
}

/// Cheap to clone.
#[derive(Clone)]
pub struct Bridge(Arc<Inner>);

struct Inner {
    endpoint: Endpoint,
    reach: Reach,
    identity: Arc<HubIdentity>,
    run: Run,
    doorkeeper: Arc<dyn Doorkeeper>,
    /// Empty once the bridge is closed, because it holds on to everything that answers.
    router: Mutex<Router>,
    lines: Mutex<HashMap<HubKey, Vec<Line>>>,
    kept: Mutex<HashMap<HubKey, Kept>>,
    /// Hubs that answered the last time, with a version that this one cannot talk to.
    other_versions: Mutex<HashSet<HubKey>>,
    flows: Flows,
    news: broadcast::Sender<News>,
    knocking: Semaphore,
}

struct Line {
    connection: Connection,
    /// Of the hub at the other end.
    run: Run,
}

/// A home to stay connected to.
struct Kept {
    place: Arc<Mutex<Place>>,
    hurry: Arc<Notify>,
    work: JoinHandle<()>,
}

impl Drop for Kept {
    fn drop(&mut self) {
        self.work.abort();
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Whether the other end is there and does not know [`PROTOCOL`].
fn is_unheard_of(error: &ConnectError) -> bool {
    /// What TLS says when two programs have no protocol in common (RFC 7301).
    const NO_APPLICATION_PROTOCOL: u8 = 120;
    let (ConnectError::Connecting { source: ConnectingError::ConnectionError { source, .. }, .. }
    | ConnectError::Connection { source, .. }) = error
    else {
        return false;
    };
    let is_alert = |code| code == TransportErrorCode::crypto(NO_APPLICATION_PROTOCOL);
    match source {
        ConnectionError::VersionMismatch => true,
        ConnectionError::ConnectionClosed(close) => is_alert(close.error_code),
        ConnectionError::TransportError(error) => is_alert(error.code),
        _ => false,
    }
}

fn way_of(connection: &Connection) -> Option<Way> {
    let paths = connection.paths();
    let path = paths.iter().find(|path| path.is_selected())?;
    Some(match path.remote_addr() {
        TransportAddr::Relay(url) => Way::Relay { host: url.host_str().unwrap_or_default().to_owned() },
        _ => Way::Direct,
    })
}

fn transport() -> QuicTransportConfig {
    hub_reach::with_calls(QuicTransportConfig::builder())
        .max_concurrent_bidi_streams(VarInt::from_u32(256))
        .max_concurrent_uni_streams(VarInt::from_u32(0))
        .build()
}

impl Bridge {
    /// `secret` is what the network layer knows this hub by. It has to stay the same, or nobody finds the hub again.
    pub async fn open(
        identity: Arc<HubIdentity>,
        secret: &[u8; 32],
        reach: &Reach,
        doorkeeper: Arc<dyn Doorkeeper>,
        router: Router,
    ) -> Result<Self> {
        let bridge = Self(Arc::new(Inner {
            endpoint: hub_reach::bind(secret, reach, PROTOCOL, transport()).await?,
            reach: reach.clone(),
            identity,
            run: Run::new(),
            doorkeeper,
            router: Mutex::new(router),
            lines: Mutex::default(),
            kept: Mutex::default(),
            other_versions: Mutex::default(),
            flows: Flows::default(),
            news: broadcast::channel(256).0,
            knocking: Semaphore::new(KNOCKING),
        }));
        tokio::spawn(bridge.clone().let_in());
        tokio::spawn(bridge.clone().notice_moves());
        Ok(bridge)
    }

    pub fn news(&self) -> broadcast::Receiver<News> {
        self.0.news.subscribe()
    }

    /// Where this hub can be found now.
    pub fn place(&self) -> Place {
        self.0.reach.place(&self.0.endpoint)
    }

    /// The same, but waits a moment for the outside world to say how this hub looks from there.
    pub async fn settled_place(&self) -> Place {
        // Without relays, nobody tells this hub how it looks from outside.
        if matches!(self.0.reach, Reach::Internet { .. }) {
            _ = tokio::time::timeout(Duration::from_secs(6), self.0.endpoint.online()).await;
        }
        self.place()
    }

    /// Says goodbye to everybody.
    pub async fn close(&self) {
        lock(&self.0.kept).clear();
        self.0.endpoint.close().await;
        *lock(&self.0.router) = Router::new();
    }

    /// Stays connected to this hub from now on, or looks for it at a new place.
    pub fn keep(&self, hub: HubKey, place: Place) {
        let mut kept = lock(&self.0.kept);
        if let Some(known) = kept.get(&hub).filter(|known| !known.work.is_finished()) {
            let is_news = std::mem::replace(&mut *lock(&known.place), place.clone()) != place;
            if is_news {
                known.hurry.notify_one();
            }
            return;
        }
        let place = Arc::new(Mutex::new(place));
        let hurry = Arc::new(Notify::new());
        let work = tokio::spawn(self.clone().stay_connected(hub, place.clone(), hurry.clone()));
        kept.insert(hub, Kept { place, hurry, work });
    }

    /// Does not call this hub again, and hangs up as soon as the last answers are out. A new connection to it may begin
    /// right away.
    pub fn forget(&self, hub: HubKey) {
        lock(&self.0.kept).remove(&hub);
        let lines = lock(&self.0.lines).remove(&hub).unwrap_or_default();
        let closed = self.0.endpoint.closed();
        tokio::spawn(async move {
            _ = tokio::time::timeout(LAST_WORDS, closed).await;
            lines.iter().for_each(|line| line.connection.close(VarInt::from_u32(0), b"goodbye"));
        });
    }

    pub fn is_here(&self, hub: HubKey) -> bool {
        self.connection(hub).is_some()
    }

    /// Whether this hub answers but one of the two needs an update before they can talk.
    pub fn is_other_version(&self, hub: HubKey) -> bool {
        lock(&self.0.other_versions).contains(&hub)
    }

    /// Whether packets go straight to this hub, or through a relay. Nothing if there is no connection.
    pub fn way(&self, hub: HubKey) -> Option<Way> {
        way_of(&self.connection(hub)?)
    }

    /// Calls a hub once, to show it an invitation.
    pub async fn visit(&self, hub: HubKey, place: &Place) -> Result<Welcome> {
        if self.is_here(hub) {
            return Ok(Welcome::Home);
        }
        let (welcome, line) = self.call(hub, place).await?;
        self.came(hub, line);
        Ok(welcome)
    }

    /// Asks another hub that there is a connection to. The path is one of its routes for other homes.
    pub async fn request(&self, hub: HubKey, request: Request) -> Result<Response> {
        let connection = self.connection(hub).ok_or(BridgeError::Away)?;
        http::request(&connection, request).await
    }

    /// Packets for a call. The other hub opens the flow with the same number.
    pub fn flow(&self, hub: HubKey, number: u64) -> Flow {
        let bridge = self.clone();
        self.0.flows.with(hub.0, move || bridge.connection(hub)).open(number)
    }

    /// The newest one, because an older one may be dead without knowing it.
    pub(crate) fn connection(&self, hub: HubKey) -> Option<Connection> {
        let lines = lock(&self.0.lines);
        let mut newest = lines.get(&hub)?.iter().rev().map(|line| &line.connection);
        newest.find(|connection| connection.close_reason().is_none()).cloned()
    }

    async fn stay_connected(self, hub: HubKey, place: Arc<Mutex<Place>>, hurry: Arc<Notify>) {
        let mut news = self.news();
        let mut pause = FIRST_PAUSE;
        loop {
            if self.is_here(hub) {
                pause = FIRST_PAUSE;
                // Whatever happens, look again.
                _ = tokio::time::timeout(LONGEST_PAUSE, async {
                    while !matches!(news.recv().await, Ok(News::Went(gone)) if gone == hub) {}
                })
                .await;
                continue;
            }
            let now = lock(&place).clone();
            match self.call(hub, &now).await {
                Ok((Welcome::Home, line)) => {
                    self.came(hub, line);
                    continue;
                }
                // It lets in strangers at the moment, and we are one of them by now.
                Ok(_) => {
                    _ = self.0.news.send(News::TurnedAway(hub));
                    return;
                }
                Err(BridgeError::TurnedAway) => {
                    _ = self.0.news.send(News::TurnedAway(hub));
                    return;
                }
                Err(BridgeError::OtherVersion) => {
                    if lock(&self.0.other_versions).insert(hub) {
                        tracing::warn!("the hub of another home has a version that this one can't connect to");
                        _ = self.0.news.send(News::OtherVersion(hub));
                    }
                }
                Err(error) => tracing::debug!(%error, "another home isn't responding"),
            }
            let arrives = async { while !matches!(news.recv().await, Ok(News::Came(who)) if who == hub) {} };
            tokio::select! {
                () = tokio::time::sleep(pause) => pause = (pause * 2).min(LONGEST_PAUSE),
                () = hurry.notified() => pause = FIRST_PAUSE,
                () = arrives => {}
            }
        }
    }

    async fn call(&self, hub: HubKey, place: &Place) -> Result<(Welcome, Line)> {
        let address = hub_reach::address(place).ok_or(BridgeError::Place)?;
        let connection =
            self.0.endpoint.connect(address, PROTOCOL).await.map_err(|error| match is_unheard_of(&error) {
                true => BridgeError::OtherVersion,
                false => BridgeError::lost(error),
            })?;
        let welcome = hello::call(&connection, &self.0.identity, self.0.run, hub).await;
        match welcome {
            Ok((_, Welcome::Nobody)) => {
                connection.close(VarInt::from_u32(0), b"goodbye");
                Err(BridgeError::TurnedAway)
            }
            Ok((run, welcome)) => Ok((welcome, Line { connection, run })),
            Err(error) => {
                connection.close(VarInt::from_u32(1), b"not who I was looking for");
                Err(error)
            }
        }
    }

    async fn let_in(self) {
        while let Some(incoming) = self.0.endpoint.accept().await {
            let bridge = self.clone();
            tokio::spawn(async move {
                if let Err(error) = bridge.receive(incoming).await {
                    tracing::debug!(%error, "somebody came to the door and left");
                }
            });
        }
    }

    async fn receive(&self, incoming: Incoming) -> Result<()> {
        let Ok(_place_at_the_door) = self.0.knocking.try_acquire() else {
            incoming.refuse();
            return Ok(());
        };
        let connection = incoming.await.map_err(BridgeError::lost)?;
        let doorkeeper = &self.0.doorkeeper;
        let welcomes = async |hub| doorkeeper.welcomes(hub).await;
        let (hub, run, welcome) = hello::answer(&connection, &self.0.identity, self.0.run, welcomes).await?;
        if welcome == Welcome::Nobody {
            connection.close(VarInt::from_u32(0), b"goodbye");
            return Ok(());
        }
        self.came(hub, Line { connection: connection.clone(), run });
        if welcome == Welcome::Guest {
            let bridge = self.clone();
            tokio::spawn(async move {
                // Whoever has left needs no goodbye, and a bridge that is closed must not stay around for one.
                if tokio::time::timeout(VISIT, connection.closed()).await.is_err()
                    && bridge.0.doorkeeper.welcomes(hub).await != Welcome::Home
                {
                    connection.close(VarInt::from_u32(0), b"goodbye");
                }
            });
        }
        Ok(())
    }

    /// From now on this line leads to that hub.
    fn came(&self, hub: HubKey, line: Line) {
        let connection = line.connection.clone();
        lock(&self.0.other_versions).remove(&hub);
        let is_first = {
            let mut lines = lock(&self.0.lines);
            let lines = lines.entry(hub).or_default();
            // It has started again, so nobody is at the other end of these. Whoever waits for an answer there hears that
            // now, and not only once the silence was long enough.
            for dead in lines.iter().filter(|older| older.run != line.run) {
                dead.connection.close(VarInt::from_u32(0), b"you started again");
            }
            lines.push(line);
            lines.len() == 1
        };
        // Only one of the two decides, or each would hang up what the other one keeps.
        if !is_first && self.0.identity.key().0 < hub.0 {
            tokio::spawn(self.clone().hang_up_older(hub));
        }
        tokio::spawn(self.clone().work(hub, connection));
        // Also if there is another one. It may be dead already, and nobody here has noticed.
        _ = self.0.news.send(News::Came(hub));
    }

    async fn hang_up_older(self, hub: HubKey) {
        if tokio::time::timeout(TWICE, self.0.endpoint.closed()).await.is_ok() {
            return;
        }
        if let Some((_, older)) = lock(&self.0.lines).get(&hub).and_then(|lines| lines.split_last()) {
            older.iter().for_each(|line| line.connection.close(VarInt::from_u32(0), b"there is a newer one"));
        }
    }

    /// Everything that arrives on a connection, until it ends.
    async fn work(self, hub: HubKey, connection: Connection) {
        let requests = async {
            while let Ok(streams) = connection.accept_bi().await {
                tokio::spawn(http::serve(hub, streams, lock(&self.0.router).clone()));
            }
        };
        tokio::join!(requests, self.0.flows.follow(hub.0, &connection), self.notice_ways(hub, &connection));
        let is_last = {
            let mut lines = lock(&self.0.lines);
            let Some(others) = lines.get_mut(&hub) else { return };
            others.retain(|other| other.connection.stable_id() != connection.stable_id());
            let is_last = others.is_empty();
            if is_last {
                lines.remove(&hub);
            }
            is_last
        };
        if is_last {
            _ = self.0.news.send(News::Went(hub));
        }
    }

    /// Hubs meet at a relay and find a direct way a moment later. They can also lose it again.
    async fn notice_ways(&self, hub: HubKey, connection: &Connection) {
        let mut last = way_of(connection);
        let mut events = connection.path_events();
        while events.next().await.is_some() {
            let now = way_of(connection);
            if now.is_some() && now != last {
                last = now;
                _ = self.0.news.send(News::Rerouted(hub));
            }
        }
    }

    async fn notice_moves(self) {
        let mut address = self.0.endpoint.watch_addr();
        let closed = self.0.endpoint.closed();
        tokio::pin!(closed);
        loop {
            tokio::select! {
                Ok(_) = address.updated() => {
                    _ = self.0.news.send(News::Moved);
                }
                _ = &mut closed => return,
                else => return,
            }
        }
    }
}
