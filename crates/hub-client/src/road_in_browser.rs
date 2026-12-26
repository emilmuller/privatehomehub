//! How a page gets to a hub: always through the internet, because a browser only talks to addresses that have a name and
//! a certificate, and a hub at home has neither. A relay passes on what both have sealed.

use std::{
    io,
    sync::{Arc, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard, Weak},
};

use futures::{FutureExt, future::BoxFuture};
use hub_away::{Flow, Network, Way};
use hub_crypto::away::AwayKey;
use hub_protocol::{HubInfo, HubKey, Place};
use hub_tls::{LearnedKey, Trust, client_config};
use reqwest::{Client, Dial, Stream};
use tokio::sync::{Mutex, watch};

use crate::{
    Error,
    hub::{read, url},
};

/// What stands in for the address of the hub. Nobody looks it up.
const HUB: &str = "hub";

pub(crate) struct Road {
    key: HubKey,
    name: Option<AwayKey>,
    state: RwLock<State>,
    /// Only one looks for the hub at a time, and the others take what it finds.
    looks: Mutex<()>,
    /// Answers every request with an error, until the hub has been found.
    nowhere: Client,
    turned: watch::Sender<()>,
    learned: watch::Sender<()>,
}

struct State {
    addresses: Vec<String>,
    place: Option<Place>,
    afar: Option<Afar>,
}

#[derive(Clone)]
struct Afar {
    way: Arc<Way>,
    http: Client,
    /// Lines of its own for what is large, so that nothing else has to wait.
    large: Client,
}

/// Everything to know about where a hub may be.
#[derive(Default)]
pub(crate) struct Whereabouts {
    pub addresses: Vec<String>,
    pub place: Option<Place>,
    pub name: Option<AwayKey>,
}

impl Road {
    pub async fn find(whereabouts: Whereabouts, key: HubKey) -> Result<(Arc<Self>, HubInfo), Error> {
        let road = Self::to(whereabouts, key)?;
        let info = road.look().await?;
        Ok((road, info))
    }

    pub async fn find_at(addresses: Vec<String>, key: HubKey) -> Result<(Arc<Self>, HubInfo), Error> {
        Self::find(Whereabouts { addresses, ..Default::default() }, key).await
    }

    /// Without looking for it yet.
    pub fn to(Whereabouts { addresses, place, name }: Whereabouts, key: HubKey) -> Result<Arc<Self>, Error> {
        Ok(Arc::new(Self {
            key,
            name,
            state: RwLock::new(State { addresses, place, afar: None }),
            looks: Mutex::default(),
            nowhere: client(Nowhere, Trust::Only(key))?,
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
        Self::find(whereabouts, self.key).await.map(|(road, _)| road)
    }

    /// Looks for the hub again when the browser is online again, for as long as anybody needs it.
    pub fn follow(self: &Arc<Self>) {
        hub_tasks::spawn(follow(Arc::downgrade(self)));
    }

    pub fn key(&self) -> HubKey {
        self.key
    }

    pub fn now(&self, is_large: bool) -> (Client, String) {
        let state = self.state();
        let client = match &state.afar {
            Some(Afar { large, .. }) if is_large => large,
            Some(Afar { http, .. }) => http,
            None => &self.nowhere,
        };
        (client.clone(), HUB.into())
    }

    pub fn flow(&self, number: u64) -> Option<Flow> {
        self.state().afar.as_ref().map(|afar| afar.way.flow(number))
    }

    pub fn is_away(&self) -> bool {
        true
    }

    /// Those at home. A page does not get there, but other devices of the same person may ask it.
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

    pub fn learn_addresses(&self, all: &[String]) {
        self.state_mut().addresses = all.to_vec();
    }

    /// Remembers where the hub says it is to be found.
    pub fn learn_place(&self, place: Option<Place>) {
        // Without one the hub does not want to be found any more, and this way ends with it.
        let Some(place) = place else { return };
        let mut state = self.state_mut();
        if let Some(afar) = &state.afar {
            afar.way.leads_to(place.clone());
        }
        state.place = Some(place);
    }

    /// What the hub should know this device by.
    pub fn name(&self) -> Option<&AwayKey> {
        self.name.as_ref()
    }

    pub async fn look(self: &Arc<Self>) -> Result<HubInfo, Error> {
        let _looks = self.looks.lock().await;
        let known = self.state().afar.clone();
        let is_new = known.is_none();
        let afar = match known {
            Some(afar) => {
                afar.way.check().await.map_err(unreachable)?;
                afar
            }
            None => self.go().await?,
        };
        let info = hello(&afar.http).await?;
        if is_new {
            self.state_mut().afar = Some(afar);
            self.turned.send_replace(());
        }
        Ok(info)
    }

    async fn go(&self) -> Result<Afar, Error> {
        let (Some(name), Some(place)) = (&self.name, self.place()) else { return Err(Error::Unreachable) };
        let way = Arc::new(Way::open(name.as_bytes(), place).await.map_err(unreachable)?);
        let [http, large] = [(); 2].map(|()| client(Along(way.clone()), Trust::Only(self.key)));
        Ok(Afar { http: http?, large: large?, way })
    }

    fn state(&self) -> RwLockReadGuard<'_, State> {
        self.state.read().unwrap_or_else(PoisonError::into_inner)
    }

    fn state_mut(&self) -> RwLockWriteGuard<'_, State> {
        self.state.write().unwrap_or_else(PoisonError::into_inner)
    }
}

async fn follow(road: Weak<Road>) {
    let Ok(mut network) = Network::watch().await else { return };
    while network.changed().await.is_ok() {
        let Some(road) = road.upgrade() else { return };
        _ = road.look().await;
    }
}

/// There are no addresses to type here.
pub(crate) async fn key_at(_: &str) -> Result<HubKey, Error> {
    Err(Error::Unreachable)
}

/// Asks a hub that does not know this browser, to sign in there. What it says first is who it is, and the one who signs
/// in finds out whether that is the right one.
pub(crate) async fn to_sign_in(name: &AwayKey, place: Place) -> Result<(Client, LearnedKey), Error> {
    let way = Way::to_sign_in(name.as_bytes(), place).await.map_err(unreachable)?;
    let learned = LearnedKey::default();
    Ok((client(Along(way.into()), Trust::Learn(learned.clone()))?, learned))
}

async fn hello(http: &Client) -> Result<HubInfo, Error> {
    read(http.get(url(HUB, "/hub")).send().await?).await
}

fn client(dial: impl Dial, trust: Trust) -> Result<Client, Error> {
    Ok(Client::new(dial, client_config(trust).map_err(|_| Error::Protocol)?))
}

fn unreachable(error: hub_away::AwayError) -> Error {
    tracing::debug!(%error, "the hub does not answer");
    Error::Unreachable
}

struct Along(Arc<Way>);

impl Dial for Along {
    fn dial(&self) -> BoxFuture<'_, io::Result<Box<dyn Stream>>> {
        async { Ok(Box::new(self.0.stream().await.map_err(io::Error::other)?) as _) }.boxed()
    }

    fn is_silent(&self) {
        self.0.hang_up();
    }
}

struct Nowhere;

impl Dial for Nowhere {
    fn dial(&self) -> BoxFuture<'_, io::Result<Box<dyn Stream>>> {
        async { Err(io::ErrorKind::HostUnreachable.into()) }.boxed()
    }
}
