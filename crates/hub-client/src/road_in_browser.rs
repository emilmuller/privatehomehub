//! How a page gets to its hub: over a WebSocket to the address that the page itself came from. See [`hub_web_way`].

use std::{
    io,
    sync::{Arc, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard, Weak},
};

use futures::{FutureExt, future::BoxFuture};
use hub_crypto::away::AwayKey;
use hub_protocol::{HubInfo, HubKey, Place};
use hub_tls::{LearnedKey, Trust};
use hub_web_way::{Page, Way};
use reqwest::{Client, Dial, Stream};
use tokio::sync::watch;

use crate::{
    Error,
    hub::{read, url},
    online::Online,
};

/// What stands in for the address of the hub. Nobody looks it up.
const HUB: &str = "hub";

pub(crate) struct Road {
    key: HubKey,
    name: Option<AwayKey>,
    http: Client,
    /// A WebSocket of its own for what is large, so that nothing else has to wait.
    large: Client,
    ways: [Arc<Way>; 2],
    state: RwLock<State>,
    turned: watch::Sender<()>,
    learned: watch::Sender<()>,
}

struct State {
    addresses: Vec<String>,
    place: Option<Place>,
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
        let way = || way(Trust::Only(key), name.clone());
        let ways = [way()?, way()?];
        let [http, large] = ways.clone().map(|way| Client::new(Along(way)));
        Ok(Arc::new(Self {
            key,
            name,
            http,
            large,
            ways,
            state: RwLock::new(State { addresses, place }),
            turned: watch::Sender::default(),
            learned: watch::Sender::default(),
        }))
    }

    /// The same hub for a device that goes by another name from now on.
    pub async fn known_as(self: Arc<Self>, name: AwayKey) -> Result<Arc<Self>, Error> {
        if self.name.as_ref() == Some(&name) {
            return Ok(self);
        }
        Self::to(Whereabouts { addresses: self.addresses(), place: self.place(), name: Some(name) }, self.key)
    }

    /// Looks for the hub again when the browser is online again, for as long as anybody needs it.
    pub fn follow(self: &Arc<Self>) {
        hub_tasks::spawn(follow(Arc::downgrade(self)));
    }

    pub fn key(&self) -> HubKey {
        self.key
    }

    pub fn now(&self, is_large: bool) -> (Client, String) {
        (if is_large { &self.large } else { &self.http }.clone(), HUB.into())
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

    /// Never rings, because there is only one way.
    pub fn turned(&self) -> watch::Receiver<()> {
        self.turned.subscribe()
    }

    pub fn learned(&self) -> watch::Receiver<()> {
        self.learned.subscribe()
    }

    pub fn learn_addresses(&self, all: &[String]) {
        self.state_mut().addresses = all.to_vec();
    }

    pub fn learn_place(&self, place: Option<Place>) {
        self.state_mut().place = place;
    }

    /// What the hub should know this device by.
    pub fn name(&self) -> Option<&AwayKey> {
        self.name.as_ref()
    }

    /// Somebody who is not signed in hears nothing about the home, not even its name.
    pub async fn look(self: &Arc<Self>) -> Result<HubInfo, Error> {
        if self.name.is_some() {
            return read(self.http.get(url(HUB, "/hub")).send().await?).await;
        }
        self.ways[0].check().await.map_err(unreachable)?;
        Ok(HubInfo { name: String::new(), version: String::new(), claimed: true, proof: None })
    }

    fn state(&self) -> RwLockReadGuard<'_, State> {
        self.state.read().unwrap_or_else(PoisonError::into_inner)
    }

    fn state_mut(&self) -> RwLockWriteGuard<'_, State> {
        self.state.write().unwrap_or_else(PoisonError::into_inner)
    }
}

/// What was open before the browser went offline is of no use after that, and it may take a while until that shows.
async fn follow(road: Weak<Road>) {
    let Some(mut online) = Online::watch() else { return };
    loop {
        online.again().await;
        let Some(road) = road.upgrade() else { return };
        for way in &road.ways {
            way.hang_up().await;
        }
        _ = road.look().await;
    }
}

/// The key of the hub that serves this page. Whoever signs in finds out whether it is the right one.
pub(crate) async fn key_at(_: &str) -> Result<HubKey, Error> {
    let learned = LearnedKey::default();
    way(Trust::Learn(learned.clone()), None)?.check().await.map_err(unreachable)?;
    learned.get().ok_or(Error::Protocol)
}

fn way(trust: Trust, name: Option<AwayKey>) -> Result<Arc<Way>, Error> {
    Way::new(Page, trust, name).map(Arc::new).map_err(|_| Error::Protocol)
}

fn unreachable(error: hub_web_way::WayError) -> Error {
    tracing::warn!(%error, "the page did not get to its hub");
    Error::Unreachable
}

struct Along(Arc<Way>);

impl Dial for Along {
    fn dial(&self) -> BoxFuture<'_, io::Result<Box<dyn Stream>>> {
        async { Ok(Box::new(self.0.stream().await.map_err(io::Error::other)?) as _) }.boxed()
    }
}
