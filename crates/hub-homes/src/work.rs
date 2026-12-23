//! What goes on without anybody asking: staying in touch, passing on what changed, and delivering what waits.

use std::{
    sync::{PoisonError, atomic::Ordering},
    time::Duration,
};

use axum::{
    body::{Body, to_bytes},
    extract::Request,
};
use futures::{FutureExt, future::BoxFuture};
use hub_bridge::{Bridge, BridgeError, News};
use hub_live::Changed;
use hub_protocol::{HubKey, homes::PEOPLE};
use tokio::sync::broadcast::error::RecvError;
use uuid::Uuid;

use crate::{
    FromHome, HomeNews, Homes, HomesError, Porter, Result,
    door::{Changes, Resident},
    json,
};

/// Looks after what nobody noticed.
const ROUND: Duration = Duration::from_secs(60);

/// A picture that is larger than this is none of ours.
const LARGEST_PICTURE: usize = 512 * 1024;

/// Nobody has that many people at home.
const MOST_PEOPLE: usize = 200;

/// The topics after which other homes may see something else of the people here.
const ABOUT_PEOPLE: [&str; 4] = ["entities", "people", "pictures", "accounts"];

impl Homes {
    /// Stays in touch with other homes for as long as the hub runs.
    pub async fn work(self) {
        if let Err(error) = self.0.store.forget_old_invitations().await {
            tracing::warn!(%error, "old invitations could not be thrown away");
        }
        let rounds = async {
            loop {
                self.tend().await;
                tokio::time::sleep(ROUND).await;
            }
        };
        tokio::join!(rounds, self.follow_people());
    }

    pub async fn stop(&self) {
        self.0.router.write().unwrap_or_else(PoisonError::into_inner).take();
        let _building = self.0.building.lock().await;
        self.close_bridge().await;
    }

    async fn close_bridge(&self) {
        let bridge = self.0.bridge.write().unwrap_or_else(PoisonError::into_inner).take();
        if let Some(bridge) = bridge {
            bridge.close().await;
        }
    }

    /// Opens the way to other homes if anybody needs it, and closes it if nobody does.
    pub(crate) fn tend(&self) -> BoxFuture<'_, ()> {
        self.try_to_tend().boxed()
    }

    async fn is_bridge_needed(&self) -> bool {
        self.0.needed.load(Ordering::SeqCst) > 0
            || !self.connected().is_empty()
            || self.0.store.open_invitations().await.is_ok_and(|open| !open.is_empty())
    }

    async fn try_to_tend(&self) {
        if self.is_bridge_needed().await {
            if let Err(error) = self.open_bridge().await {
                tracing::warn!(%error, "other homes cannot be reached");
            }
            return;
        }
        let _building = self.0.building.lock().await;
        // Whoever needs it says so before opening it, and waits for us now.
        if !self.is_bridge_needed().await {
            self.close_bridge().await;
        }
    }

    pub(crate) async fn open_bridge(&self) -> Result<Bridge> {
        let _building = self.0.building.lock().await;
        if let Ok(bridge) = self.bridge() {
            return Ok(bridge);
        }
        let router = self.0.router.read().unwrap_or_else(PoisonError::into_inner).clone();
        let router = router.ok_or(BridgeError::Setup("the hub is starting or stopping".into()))?;
        let porter = std::sync::Arc::new(Porter(self.clone()));
        let bridge =
            Bridge::open(self.0.identity.clone(), &self.0.secret, &self.0.reach, porter, router).await?;
        *self.0.bridge.write().unwrap_or_else(PoisonError::into_inner) = Some(bridge.clone());
        tokio::spawn(self.clone().follow_bridge(bridge.clone()));
        for home in self.0.store.homes().await?.into_iter().filter(|home| home.ended_at.is_none()) {
            bridge.keep(home.key.0, home.place.0);
        }
        Ok(bridge)
    }

    async fn follow_bridge(self, bridge: Bridge) {
        let mut news = bridge.news();
        drop(bridge);
        loop {
            match news.recv().await {
                Ok(News::Came(hub)) => drop(tokio::spawn(self.clone().came(hub))),
                Ok(News::Went(hub)) => {
                    let Some(home) = self.known(hub) else { continue };
                    _ = self.0.store.seen(home.id).await;
                    self.changed();
                    _ = self.0.news.send(HomeNews::Went(home.id));
                }
                Ok(News::TurnedAway(hub)) => {
                    if let Err(error) = self.ended_there(hub).await {
                        tracing::warn!(%error, "it could not be noted that a connection has ended");
                    }
                }
                Ok(News::Moved) => self.introduce_everywhere(),
                Err(RecvError::Lagged(_)) => {}
                Err(RecvError::Closed) => return,
            }
        }
    }

    /// There is a connection to this hub. Anything may have happened since the last one.
    pub(crate) async fn came(self, hub: HubKey) {
        let Some(home) = self.known(hub) else { return };
        _ = self.0.store.seen(home.id).await;
        self.changed();
        self.introduce(&home).await;
        self.learn_people(&home).await;
        _ = self.0.news.send(HomeNews::Came(home.id));
        self.deliver(home.id);
    }

    fn introduce_everywhere(&self) {
        for home in self.connected() {
            let homes = self.clone();
            tokio::spawn(async move { homes.introduce(&home).await });
        }
    }

    /// Says what this home is called and where it is now.
    async fn introduce(&self, home: &FromHome) {
        let Ok(bridge) = self.bridge() else { return };
        if !bridge.is_here(home.key) {
            return;
        }
        let introduced = async {
            let card = self.card(bridge.place()).await?;
            self.post::<()>(home.id, "/card", &card).await
        };
        if let Err(error) = introduced.await {
            tracing::debug!(%error, "another home does not know where this one is now");
        }
    }

    /// People here got another name or picture, or the home did.
    async fn follow_people(&self) {
        let mut listening = self.0.live.listen_for_all();
        let mut name = self.0.vault.hub().await.map(|hub| hub.name).unwrap_or_default();
        let mut told: std::collections::HashMap<Uuid, Vec<Resident>> = Default::default();
        while let Some(changed) = listening.next().await {
            let concerns = match &changed {
                Changed::Everything => true,
                Changed::Topics(topics) => {
                    topics.iter().any(|topic| ABOUT_PEOPLE.contains(&&**topic) || &**topic == "hub")
                }
            };
            let homes = self.connected();
            if !concerns || homes.is_empty() {
                continue;
            }
            if let Ok(hub) = self.0.vault.hub().await
                && hub.name != name
            {
                name = hub.name;
                self.introduce_everywhere();
            }
            for home in homes {
                // The tables change for many reasons, and most are none of their business.
                let Ok(now) = self.residents(home.id).await else { continue };
                if told.get(&home.id) != Some(&now) {
                    told.insert(home.id, now);
                    self.tell(home.id, PEOPLE);
                }
            }
        }
    }

    // What changes

    pub(crate) async fn tell_all(self, home: Uuid) {
        loop {
            let topics = {
                let mut telling = self.0.telling.lock().unwrap_or_else(PoisonError::into_inner);
                match telling.get_mut(&home) {
                    Some(topics) if !topics.is_empty() => std::mem::take(topics),
                    _ => return drop(telling.remove(&home)),
                }
            };
            let changes = Changes { topics: topics.into_iter().collect() };
            // Whoever is away asks again for everything when they are back.
            if let Err(error) = self.post::<()>(home, "/changed", &changes).await
                && !error.is_away()
            {
                tracing::debug!(%error, "another home did not hear of a change");
            }
        }
    }

    pub(crate) fn heard(&self, home: &FromHome, topics: Vec<String>) {
        for topic in topics.into_iter().filter(|topic| topic.len() <= 100).take(100) {
            if topic == PEOPLE {
                let (homes, home) = (self.clone(), home.clone());
                tokio::spawn(async move { homes.learn_people(&home).await });
            }
            _ = self.0.news.send(HomeNews::Changed(home.id, topic));
        }
    }

    async fn learn_people(&self, home: &FromHome) {
        if let Err(error) = self.try_learn_people(home).await {
            tracing::debug!(%error, "it is not known who can be found in another home");
        }
    }

    async fn try_learn_people(&self, home: &FromHome) -> Result<()> {
        let mut people: Vec<Resident> = self.get(home.id, "/people").await?;
        people.truncate(MOST_PEOPLE);
        people.retain_mut(|person| {
            let name = hub_protocol::clean_name(&person.name);
            name.map(|name| person.name = name).is_ok()
        });
        let (is_different, missing) = self.0.store.learn_people(home.id, &people).await?;
        if is_different {
            self.changed();
        }
        for person in people.iter().filter(|person| missing.contains(&person.id)) {
            let Some(version) = &person.picture else { continue };
            let request = Request::get(format!("/people/{}/picture", person.id)).body(Body::empty());
            let answer = self.ask(home.id, request.map_err(|_| HomesError::Nonsense)?).await?;
            if !answer.status().is_success() {
                continue;
            }
            let picture = to_bytes(answer.into_body(), LARGEST_PICTURE).await.map_err(|_| HomesError::Nonsense)?;
            self.0.store.set_picture(home.id, person.id, version, &picture).await?;
            self.changed();
        }
        Ok(())
    }

    // What waits

    /// Brings a home everything that waits for it, unless somebody does already.
    pub(crate) fn deliver(&self, home: Uuid) {
        let mut delivering = self.0.delivering.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(more) = delivering.get_mut(&home) {
            *more = true;
            return;
        }
        delivering.insert(home, false);
        let homes = self.clone();
        tokio::spawn(async move {
            loop {
                if let Err(error) = homes.deliver_all(home).await {
                    tracing::debug!(%error, "something still waits for another home");
                }
                let mut delivering = homes.0.delivering.lock().unwrap_or_else(PoisonError::into_inner);
                if !delivering.insert(home, false).unwrap_or(false) {
                    delivering.remove(&home);
                    return;
                }
            }
        });
    }

    async fn deliver_all(&self, home: Uuid) -> Result<()> {
        while let Some(first) = self.0.store.first_waiting(home).await? {
            match Self::read::<serde_json::Value>(self.ask(home, json(&first.path, first.body)?).await?).await {
                // It understood, and does not want it. Asking again would only hold up the rest.
                Err(HomesError::Answered(problem)) if (400..500).contains(&problem.status) && problem.status != 429 => {
                    tracing::warn!(id = %first.id, path = first.path, %problem, "another home refused something");
                }
                other => drop(other?),
            }
            self.0.store.arrived(first.number).await?;
        }
        Ok(())
    }
}
