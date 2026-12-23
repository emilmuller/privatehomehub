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

mod flow;
mod hello;
mod http;
mod place;

use std::{
    collections::HashMap,
    fmt,
    net::{Ipv4Addr, Ipv6Addr},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use axum::{Router, extract::Request, response::Response};
use futures::future::BoxFuture;
use hub_protocol::HubKey;
use hub_tls::HubIdentity;
use iroh::{
    Endpoint, RelayMode, RelayUrl, SecretKey, Watcher,
    endpoint::{BindOpts, Connection, Incoming, PortmapperConfig, QuicTransportConfig, VarInt, presets::Empty},
    tls::CaTlsConfig,
};
use rustls::crypto::{CryptoProvider, aws_lc_rs};
use serde::{Deserialize, Serialize};
use tokio::{
    sync::{Notify, Semaphore, broadcast},
    task::JoinHandle,
};

pub use flow::{Flow, FlowSender};
pub use http::Caller;
pub use place::Place;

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
    #[error("the other home cannot be reached at the moment")]
    Away,
    #[error("the connection to the other home broke: {0}")]
    Lost(String),
    #[error("{0}")]
    Hello(&'static str),
    #[error("the other home does not know this one")]
    TurnedAway,
    #[error("this is not a place on the internet")]
    Place,
    #[error("other homes cannot be reached from here: {0}")]
    Setup(String),
}

impl BridgeError {
    fn lost(error: impl fmt::Display) -> Self {
        Self::Lost(error.to_string())
    }
}

pub type Result<T, E = BridgeError> = std::result::Result<T, E>;

/// How another hub is received here.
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

/// How far the hub may go to be found. `port` is the UDP port to use if it is free: other hubs look there first, and
/// people can open it in their router.
#[derive(Debug, Clone)]
pub enum Reach {
    /// Everywhere, with these relays.
    Internet { relays: Relays, port: u16 },
    /// Only hubs on the same computer, to try things out. Nothing leaves it.
    ThisComputer { port: u16 },
}

#[derive(Debug, Clone, Default)]
pub enum Relays {
    /// The ones of the makers of iroh. Everybody may use them, slowly and without a promise.
    #[default]
    Public,
    Own(Vec<String>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum News {
    /// There is a connection to this home now. It may have missed what happened before.
    Came(HubKey),
    Went(HubKey),
    /// This home does not know us any more. It is not called again.
    TurnedAway(HubKey),
    /// This hub can be found somewhere else now, see [`Bridge::place`].
    Moved,
}

/// Cheap to clone.
#[derive(Clone)]
pub struct Bridge(Arc<Inner>);

struct Inner {
    endpoint: Endpoint,
    /// Without any, nobody tells this hub how it looks from outside.
    has_relays: bool,
    identity: Arc<HubIdentity>,
    doorkeeper: Arc<dyn Doorkeeper>,
    /// Empty once the bridge is closed, because it holds on to everything that answers.
    router: Mutex<Router>,
    lines: Mutex<HashMap<HubKey, Vec<Connection>>>,
    kept: Mutex<HashMap<HubKey, Kept>>,
    flows: flow::Flows,
    news: broadcast::Sender<News>,
    knocking: Semaphore,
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

/// Hubs only accept a connection to each other that is also safe from quantum computers, see [`hello`]. The other kind
/// is there for relays, which pass on nothing but what the hubs have sealed.
fn cryptography() -> Arc<CryptoProvider> {
    let kinds = vec![aws_lc_rs::kx_group::X25519MLKEM768, aws_lc_rs::kx_group::X25519];
    Arc::new(CryptoProvider { kx_groups: kinds, ..aws_lc_rs::default_provider() })
}

/// A bridge that was closed a moment ago lets go of its port only when everything that used it is done.
const TRIES: usize = 6;
const BETWEEN_TRIES: Duration = Duration::from_millis(50);

async fn bind(secret: &[u8; 32], reach: &Reach) -> Result<Endpoint> {
    let (Reach::Internet { port, .. } | Reach::ThisComputer { port }) = *reach;
    for _ in 0..if port == 0 { 0 } else { TRIES } {
        match bind_to(port, secret, reach).await {
            Ok(endpoint) => return Ok(endpoint),
            Err(error) => tracing::debug!(%error, port, "the port is not free"),
        }
        tokio::time::sleep(BETWEEN_TRIES).await;
    }
    // Something else uses the port. Any other works as well.
    bind_to(0, secret, reach).await
}

async fn bind_to(port: u16, secret: &[u8; 32], reach: &Reach) -> Result<Endpoint> {
    let transport = QuicTransportConfig::builder()
        .max_concurrent_bidi_streams(VarInt::from_u32(256))
        .max_concurrent_uni_streams(VarInt::from_u32(0))
        // A voice that waits longer than this is of no use.
        .datagram_send_buffer_size(256 * 1024)
        .build();
    let builder = Endpoint::builder(Empty)
        .crypto_provider(cryptography())
        .secret_key(SecretKey::from_bytes(secret))
        .alpns(vec![PROTOCOL.to_vec()])
        .transport_config(transport)
        .clear_ip_transports();
    let setup = |error: &dyn fmt::Display| BridgeError::Setup(error.to_string());
    let builder = match reach {
        Reach::ThisComputer { .. } => builder
            .relay_mode(RelayMode::Disabled)
            .portmapper_config(PortmapperConfig::Disabled)
            .bind_addr((Ipv4Addr::LOCALHOST, port)),
        Reach::Internet { relays, .. } => {
            let relays = match relays {
                Relays::Public => RelayMode::Default,
                Relays::Own(relays) => {
                    let relays = relays.iter().map(|url| url.parse::<RelayUrl>()).collect::<Result<Vec<_>, _>>();
                    RelayMode::custom(relays.map_err(|error| setup(&error))?)
                }
            };
            // Whoever runs a relay with a certificate of their own makes the computer trust that.
            let builder = builder.relay_mode(relays).ca_tls_config(CaTlsConfig::system());
            let builder = builder.bind_addr((Ipv4Addr::UNSPECIFIED, port));
            // Not every home has IPv6.
            let if_possible = BindOpts::default().set_is_required(false);
            builder.and_then(|builder| builder.bind_addr_with_opts((Ipv6Addr::UNSPECIFIED, port), if_possible))
        }
    };
    builder.map_err(|error| setup(&error))?.bind().await.map_err(|error| setup(&error))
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
            endpoint: bind(secret, reach).await?,
            has_relays: matches!(reach, Reach::Internet { .. }),
            identity,
            doorkeeper,
            router: Mutex::new(router),
            lines: Mutex::default(),
            kept: Mutex::default(),
            flows: flow::Flows::default(),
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
        Place::of(&self.0.endpoint.addr())
    }

    /// The same, but waits a moment for the outside world to say how this hub looks from there.
    pub async fn settled_place(&self) -> Place {
        if self.0.has_relays {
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
            lines.iter().for_each(|line| line.close(VarInt::from_u32(0), b"goodbye"));
        });
    }

    pub fn is_here(&self, hub: HubKey) -> bool {
        self.connection(hub).is_some()
    }

    /// Whether packets go straight to this hub, or through a relay. Nothing if there is no connection.
    pub fn is_direct(&self, hub: HubKey) -> Option<bool> {
        let connection = self.connection(hub)?;
        Some(connection.paths().iter().any(|path| path.is_selected() && !path.is_relay()))
    }

    /// Calls a hub once, to show it an invitation.
    pub async fn visit(&self, hub: HubKey, place: &Place) -> Result<Welcome> {
        if self.is_here(hub) {
            return Ok(Welcome::Home);
        }
        let (welcome, connection) = self.call(hub, place).await?;
        self.came(hub, connection);
        Ok(welcome)
    }

    /// Asks another hub that there is a connection to. The path is one of its routes for other homes.
    pub async fn request(&self, hub: HubKey, request: Request) -> Result<Response> {
        let connection = self.connection(hub).ok_or(BridgeError::Away)?;
        http::request(&connection, request).await
    }

    /// Packets for a call. The other hub opens the flow with the same number.
    pub fn flow(&self, hub: HubKey, number: u64) -> Flow {
        Flow::open(self.clone(), hub, number)
    }

    pub(crate) fn flows(&self) -> &flow::Flows {
        &self.0.flows
    }

    /// The newest one, because an older one may be dead without knowing it.
    pub(crate) fn connection(&self, hub: HubKey) -> Option<Connection> {
        lock(&self.0.lines).get(&hub)?.iter().rev().find(|line| line.close_reason().is_none()).cloned()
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
                Ok((Welcome::Home, connection)) => {
                    self.came(hub, connection);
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
                Err(error) => tracing::debug!(%error, "another home does not answer"),
            }
            let arrives = async { while !matches!(news.recv().await, Ok(News::Came(who)) if who == hub) {} };
            tokio::select! {
                () = tokio::time::sleep(pause) => pause = (pause * 2).min(LONGEST_PAUSE),
                () = hurry.notified() => pause = FIRST_PAUSE,
                () = arrives => {}
            }
        }
    }

    async fn call(&self, hub: HubKey, place: &Place) -> Result<(Welcome, Connection)> {
        let connection = self.0.endpoint.connect(place.address()?, PROTOCOL).await.map_err(BridgeError::lost)?;
        let welcome = hello::call(&connection, &self.0.identity, hub).await;
        match welcome {
            Ok(Welcome::Nobody) => {
                connection.close(VarInt::from_u32(0), b"goodbye");
                Err(BridgeError::TurnedAway)
            }
            Ok(welcome) => Ok((welcome, connection)),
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
        let (hub, welcome) =
            hello::answer(&connection, &self.0.identity, async |hub| doorkeeper.welcomes(hub).await).await?;
        if welcome == Welcome::Nobody {
            connection.close(VarInt::from_u32(0), b"goodbye");
            return Ok(());
        }
        self.came(hub, connection.clone());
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

    /// From now on this connection leads to that hub.
    fn came(&self, hub: HubKey, connection: Connection) {
        let is_first = {
            let mut lines = lock(&self.0.lines);
            let lines = lines.entry(hub).or_default();
            lines.push(connection.clone());
            lines.len() == 1
        };
        // Only one of the two decides, or each would hang up what the other one keeps.
        if !is_first && self.0.identity.key().0 < hub.0 {
            tokio::spawn(self.clone().hang_up_older(hub));
        }
        tokio::spawn(self.clone().work(hub, connection));
        if is_first {
            _ = self.0.news.send(News::Came(hub));
        }
    }

    async fn hang_up_older(self, hub: HubKey) {
        if tokio::time::timeout(TWICE, self.0.endpoint.closed()).await.is_ok() {
            return;
        }
        if let Some((_, older)) = lock(&self.0.lines).get(&hub).and_then(|lines| lines.split_last()) {
            older.iter().for_each(|line| line.close(VarInt::from_u32(0), b"there is a newer one"));
        }
    }

    /// Everything that arrives on a connection, until it ends.
    async fn work(self, hub: HubKey, connection: Connection) {
        let requests = async {
            while let Ok(streams) = connection.accept_bi().await {
                tokio::spawn(http::serve(hub, streams, lock(&self.0.router).clone()));
            }
        };
        let packets = async {
            while let Ok(packet) = connection.read_datagram().await {
                self.0.flows.arrived(hub, packet);
            }
        };
        tokio::join!(requests, packets);
        let is_last = {
            let mut lines = lock(&self.0.lines);
            let Some(others) = lines.get_mut(&hub) else { return };
            others.retain(|other| other.stable_id() != connection.stable_id());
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
