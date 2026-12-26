//! How to get to a hub.
//!
//! At home the app talks to it directly, at one of its addresses. Anywhere else it goes through the internet
//! (`hub-away`), if the owner of the hub wants that and this device has been there before. The app does not have to
//! know: it looks for the hub, and whatever answers first is the way to go. When it was the long one, the app keeps
//! looking for the short one.

use std::{
    collections::HashMap,
    pin::pin,
    sync::{Arc, LazyLock, Mutex, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard, Weak},
    time::Duration,
};

use futures::{
    FutureExt,
    future::{Either, select, select_ok},
};
use hub_away::{Flow, Network, Way};
use hub_crypto::away::AwayKey;
use hub_protocol::{HubInfo, HubKey, Place};
use hub_tls::{LearnedKey, Trust, client_config};
use reqwest::{Client, ClientBuilder};
use tokio::sync::watch;

use crate::{
    Error,
    hub::{read, url},
    nearby,
};

/// How long a hub that is not where it used to be gets to say where it is now.
const PATIENCE: Duration = Duration::from_secs(2);

/// What was reached a moment ago, or what a network says about itself, is not always true yet.
const SETTLING: Duration = Duration::from_millis(500);

/// How long the short ways get until the next longer one is tried as well.
const NEARBY: Duration = Duration::from_millis(250);
const AWAY: Duration = Duration::from_millis(400);

/// When to look for the short way again, first and at the most.
const SOON: Duration = Duration::from_secs(10);
const LATER: Duration = Duration::from_secs(5 * 60);

/// How long an address that somebody typed may take to answer.
const TYPED: Duration = Duration::from_secs(6);

/// How many addresses of a hub are worth remembering.
const MOST: usize = 12;

pub(crate) struct Road {
    http: Client,
    key: HubKey,
    /// What the hub knows this device by when it is not at home. Nothing before somebody has been there.
    name: Option<AwayKey>,
    state: RwLock<State>,
    /// Rings when the app goes another way than before.
    turned: watch::Sender<()>,
    /// Rings when there is something new to remember about where the hub is.
    learned: watch::Sender<()>,
}

struct State {
    /// `host:port` that worked last, followed by the others that are known.
    addresses: Vec<String>,
    place: Option<Place>,
    /// While this device is somewhere else.
    afar: Option<Afar>,
}

#[derive(Clone)]
struct Afar {
    way: Arc<Way>,
    http: Client,
    /// A connection of its own for what is large. The way gives each connection its share.
    large: Client,
}

/// Where the hub answered.
enum Found {
    Here(String),
    Afar(Afar),
}

/// Everything to know about where a hub may be.
#[derive(Default)]
pub(crate) struct Whereabouts {
    pub addresses: Vec<String>,
    pub place: Option<Place>,
    pub name: Option<AwayKey>,
}

impl Road {
    /// Finds the hub with this key at one of the addresses, wherever else on this network it is now, or through the
    /// internet.
    pub async fn find(whereabouts: Whereabouts, key: HubKey) -> Result<(Arc<Self>, HubInfo), Error> {
        let road = Self::to(whereabouts, key)?;
        let info = road.look().await?;
        Ok((road, info))
    }

    /// Finds the hub with this key at one of the addresses and nowhere else.
    pub async fn find_at(addresses: Vec<String>, key: HubKey) -> Result<(Arc<Self>, HubInfo), Error> {
        let road = Self::to(Whereabouts { addresses, ..Default::default() }, key)?;
        let (found, info) = road.ask(&road.addresses()).await?;
        road.take(found);
        Ok((road, info))
    }

    /// Without looking for it yet.
    pub fn to(Whereabouts { addresses, place, name }: Whereabouts, key: HubKey) -> Result<Arc<Self>, Error> {
        Ok(Arc::new(Self {
            http: direct(key)?,
            key,
            name,
            state: RwLock::new(State { addresses, place, afar: None }),
            turned: watch::Sender::default(),
            learned: watch::Sender::default(),
        }))
    }

    /// The same hub for a device that goes by another name from now on.
    pub async fn known_as(self: Arc<Self>, name: AwayKey) -> Result<Arc<Self>, Error> {
        if self.name.as_ref() == Some(&name) {
            return Ok(self);
        }
        let whereabouts = Whereabouts { addresses: self.addresses(), place: self.place(), name: Some(name) };
        let road = Self::to(whereabouts, self.key)?;
        let afar = self.state().afar.clone();
        if let Some(afar) = afar {
            // Whoever came with an invitation has used it up, so what it opened does not stay open for long.
            let afar = road.go_away().await.map_or(Found::Afar(afar), |(found, _)| found);
            road.take(afar);
        }
        Ok(road)
    }

    /// Looks for the hub again whenever this device comes to another network, for as long as anybody needs it.
    pub fn follow(self: &Arc<Self>) {
        hub_tasks::spawn(follow(Arc::downgrade(self), self.turned()));
    }

    pub fn key(&self) -> HubKey {
        self.key
    }

    /// Where to send requests now, and with what. Something large must not make everything else wait.
    pub fn now(&self, is_large: bool) -> (Client, String) {
        let state = self.state();
        match &state.afar {
            Some(Afar { way, http, large }) => (if is_large { large } else { http }.clone(), way.address().to_string()),
            None => (self.http.clone(), state.addresses.first().cloned().unwrap_or_default()),
        }
    }

    /// For packets that may get lost, while this device is not at home. At home it does not need that.
    pub fn flow(&self, number: u64) -> Option<Flow> {
        self.state().afar.as_ref().map(|afar| afar.way.flow(number))
    }

    pub fn is_away(&self) -> bool {
        self.state().afar.is_some()
    }

    /// The addresses at home, the one that worked last first.
    pub fn addresses(&self) -> Vec<String> {
        self.state().addresses.clone()
    }

    pub fn place(&self) -> Option<Place> {
        self.state().place.clone()
    }

    pub fn turned(&self) -> watch::Receiver<()> {
        self.turned.subscribe()
    }

    pub fn learned(&self) -> watch::Receiver<()> {
        self.learned.subscribe()
    }

    /// Remembers what the hub itself says about its addresses, for when it does not answer where it does now.
    pub fn learn_addresses(&self, more: &[String]) {
        let mut state = self.state_mut();
        // The one that works stays first, and the hub may not know every way that leads to it, so the others stay too.
        let mut addresses: Vec<_> = state.addresses.first().cloned().into_iter().collect();
        for address in more.iter().chain(&state.addresses) {
            if !addresses.contains(address) {
                addresses.push(address.clone());
            }
        }
        addresses.truncate(MOST);
        let is_news = addresses.iter().any(|address| !state.addresses.contains(address));
        state.addresses = addresses;
        drop(state);
        if is_news {
            self.learned.send_replace(());
        }
    }

    /// Remembers where the hub says it is to be found from elsewhere.
    pub fn learn_place(&self, place: Option<Place>) {
        let mut state = self.state_mut();
        if state.place == place {
            return;
        }
        if let (Some(place), Some(afar)) = (&place, &state.afar) {
            afar.way.leads_to(place.clone());
        }
        state.place = place;
        drop(state);
        self.learned.send_replace(());
    }

    /// What the hub should know this device by.
    pub fn name(&self) -> Option<&AwayKey> {
        self.name.as_ref()
    }

    /// Finds the hub, also after it stopped answering. This device may have moved to another network, or the hub got
    /// another address.
    pub async fn look(self: &Arc<Self>) -> Result<HubInfo, Error> {
        let from_afar = async {
            hub_tasks::sleep(AWAY).await;
            self.go_away().await
        };
        // Boxed, because most of what an app does goes through here, and would carry the room for both along.
        let (found, info) = first(self.look_here().boxed(), from_afar.boxed()).await?;
        self.take(found);
        Ok(info)
    }

    /// Looks everywhere on this network.
    async fn look_here(&self) -> Result<(Found, HubInfo), Error> {
        let addresses = self.addresses();
        let around = async {
            hub_tasks::sleep(NEARBY).await;
            self.ask(&nearby::whereabouts(self.key, PATIENCE).await.ok_or(Error::Unreachable)?).await
        };
        first(self.ask(&addresses), around).await
    }

    /// Asks at all addresses at once, and takes the first where the hub answers.
    async fn ask(&self, addresses: &[String]) -> Result<(Found, HubInfo), Error> {
        if addresses.is_empty() {
            return Err(Error::Unreachable);
        }
        let attempts = addresses.iter().map(|address| {
            async move { Ok((Found::Here(address.clone()), hello(&self.http, address).await?)) }.boxed()
        });
        select_ok(attempts).await.map(|(answer, _)| answer)
    }

    async fn go_away(&self) -> Result<(Found, HubInfo), Error> {
        let (Some(name), Some(place)) = (&self.name, self.place()) else { return Err(Error::Unreachable) };
        let way = way_of(name, place).await?;
        let known = self.state().afar.clone().filter(|afar| Arc::ptr_eq(&afar.way, &way));
        let afar = match known {
            Some(afar) => afar,
            None => Afar { http: patient(self.key)?, large: patient(self.key)?, way },
        };
        let info = hello(&afar.http, &afar.way.address().to_string()).await?;
        Ok((Found::Afar(afar), info))
    }

    /// From now on everything goes this way.
    fn take(self: &Arc<Self>, found: Found) {
        let mut state = self.state_mut();
        let is_other_way = match (&found, &state.afar) {
            (Found::Here(_), None) => false,
            (Found::Afar(new), Some(old)) => !Arc::ptr_eq(&new.way, &old.way),
            _ => true,
        };
        match found {
            Found::Here(address) => {
                state.addresses.retain(|other| *other != address);
                state.addresses.insert(0, address);
                state.afar = None;
            }
            Found::Afar(afar) => {
                if is_other_way {
                    hub_tasks::spawn(come_home(Arc::downgrade(self), Arc::downgrade(&afar.way)));
                }
                state.afar = Some(afar);
            }
        }
        drop(state);
        if is_other_way {
            tracing::info!(away = self.is_away(), "the hub is reached another way");
            self.turned.send_replace(());
        }
    }

    fn state(&self) -> RwLockReadGuard<'_, State> {
        self.state.read().unwrap_or_else(PoisonError::into_inner)
    }

    fn state_mut(&self) -> RwLockWriteGuard<'_, State> {
        self.state.write().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Looks for the short way every now and then, until it is found or `way` is not the one to go any more.
async fn come_home(road: Weak<Road>, way: Weak<Way>) {
    let mut pause = SOON;
    loop {
        hub_tasks::sleep(pause).await;
        let goes_there = |road: &Arc<Road>| road.state().afar.as_ref().is_some_and(|afar| is(&way, &afar.way));
        let Some(road) = road.upgrade().filter(goes_there) else { return };
        if let Ok((found, _)) = road.look_here().await {
            return road.take(found);
        }
        pause = (pause * 2).min(LATER);
    }
}

async fn follow(road: Weak<Road>, mut turned: watch::Receiver<()>) {
    let mut network = match Network::watch().await {
        Ok(network) => network,
        Err(error) => return tracing::warn!(%error, "this device does not say when it is in another network"),
    };
    loop {
        tokio::select! {
            changed = network.changed() => if changed.is_err() { return },
            turned = turned.changed() => match turned {
                Ok(()) => continue,
                Err(_) => return, // Nobody needs it any more.
            },
        }
        hub_tasks::sleep(SETTLING).await;
        let Some(road) = road.upgrade() else { return };
        tracing::debug!("this device is in another network");
        _ = road.look().await;
    }
}

fn is(way: &Weak<Way>, other: &Arc<Way>) -> bool {
    std::ptr::eq(way.as_ptr(), Arc::as_ptr(other))
}

/// The first of both that works out. If none does, what went wrong with `one` says more.
async fn first<T>(
    one: impl Future<Output = Result<T, Error>>,
    other: impl Future<Output = Result<T, Error>>,
) -> Result<T, Error> {
    match select(pin!(one), pin!(other)).await {
        Either::Left((Ok(answer), _)) | Either::Right((Ok(answer), _)) => Ok(answer),
        Either::Left((Err(error), other)) => other.await.map_err(|_| error),
        Either::Right((Err(_), one)) => one.await,
    }
}

/// Who answers at an address that somebody typed.
pub(crate) async fn key_at(address: &str) -> Result<HubKey, Error> {
    let learned = LearnedKey::default();
    let http = client(Trust::Learn(learned.clone()))?.connect_timeout(TYPED).build().map_err(|_| Error::Protocol)?;
    hello(&http, address).await?;
    learned.get().ok_or(Error::Protocol)
}

async fn hello(http: &Client, address: &str) -> Result<HubInfo, Error> {
    read(http.get(url(address, "/hub")).send().await?).await
}

/// The network knows a device by its name, so there can only be one way for each. Everything in this program that needs
/// it shares it, and it is gone when nothing does.
async fn way_of(name: &AwayKey, place: Place) -> Result<Arc<Way>, Error> {
    type Ways = Mutex<HashMap<[u8; 32], Arc<tokio::sync::Mutex<Weak<Way>>>>>;
    static WAYS: LazyLock<Ways> = LazyLock::new(Default::default);
    let mine = WAYS.lock().unwrap_or_else(PoisonError::into_inner).entry(name.name()).or_default().clone();
    let mut mine = mine.lock().await;
    let unreachable = |error: hub_away::AwayError| {
        tracing::debug!(%error, "the hub does not answer from afar");
        Error::Unreachable
    };
    if let Some(way) = mine.upgrade() {
        way.leads_to(place);
        way.check().await.map_err(unreachable)?;
        return Ok(way);
    }
    let way = Arc::new(Way::open(name.as_bytes(), place).await.map_err(unreachable)?);
    *mine = Arc::downgrade(&way);
    Ok(way)
}

fn client(trust: Trust) -> Result<ClientBuilder, Error> {
    let tls = client_config(trust).map_err(|_| Error::Protocol)?;
    Ok(Client::builder()
        .tls_backend_preconfigured(tls)
        .https_only(true)
        .no_proxy() // The hub is at home. A proxy would only be in the way, or in the middle.
        .redirect(reqwest::redirect::Policy::none()))
}

/// Everything goes through one connection. Notice soon when it is gone, such as after the computer slept, and let
/// nothing hold up the rest because it is read slowly.
fn direct(key: HubKey) -> Result<Client, Error> {
    client(Trust::Only(key))?
        .connect_timeout(Duration::from_secs(6))
        .http2_keep_alive_interval(Duration::from_secs(5))
        .http2_keep_alive_timeout(Duration::from_secs(5))
        .http2_initial_connection_window_size(16 << 20)
        .build()
        .map_err(|_| Error::Protocol)
}

/// For the long way, which notices itself when the hub is gone. An answer may have to wait there for a photo that is on
/// its way, and that is no reason to hang up.
fn patient(key: HubKey) -> Result<Client, Error> {
    client(Trust::Only(key))?
        .connect_timeout(Duration::from_secs(20))
        .http2_initial_connection_window_size(4 << 20)
        .build()
        .map_err(|_| Error::Protocol)
}
