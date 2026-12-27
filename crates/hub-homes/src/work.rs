//! What goes on without anybody asking: staying in touch, passing on what changed, and delivering what waits.

use std::{sync::atomic::Ordering, time::Duration};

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
    ask::json,
    door::{Card, Resident},
    learn::{FIRST_PAUSE, LONGEST_PAUSE, MOST_TOPICS},
    sharing::SHARED,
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
        if let Err(error) = self.0.store.forget_ended().await {
            tracing::warn!(%error, "what was shared a long time ago could not be thrown away");
        }
        let rounds = async {
            loop {
                self.tend().await;
                match self.0.store.forget_links().await {
                    // One that is over disappears from the screen.
                    Ok(true) => self.changed(),
                    Ok(false) => {}
                    Err(error) => tracing::warn!(%error, "links that are over could not be thrown away"),
                }
                tokio::time::sleep(ROUND).await;
            }
        };
        tokio::join!(rounds, self.follow_people(), self.follow_shares());
    }

    pub async fn stop(&self) {
        self.0.router.write().take();
        self.offers(Vec::new());
        let _building = self.0.building.lock().await;
        self.close_bridge().await;
    }

    async fn close_bridge(&self) {
        let bridge = self.0.bridge.write().take();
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
        let router = self.0.router.read().clone();
        let router = router.ok_or(BridgeError::Setup("the hub is starting or stopping".into()))?;
        let porter = std::sync::Arc::new(Porter(self.clone()));
        let bridge = Bridge::open(self.0.identity.clone(), &self.0.secret, &self.0.reach, porter, router).await?;
        *self.0.bridge.write() = Some(bridge.clone());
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
                Ok(News::Rerouted(_) | News::OtherVersion(_)) => self.changed(),
                Ok(News::Moved) => self.introduce_everywhere(),
                Err(RecvError::Lagged(_)) => {
                    self.changed();
                    for home in self.connected().into_iter().filter(|home| self.is_here(home.id)) {
                        tokio::spawn(self.clone().came(home.key));
                    }
                }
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
        self.learn_people(&home);
        self.learn_shared(home.id);
        _ = self.0.news.send(HomeNews::Came(home.id));
        self.deliver(home.id);
    }

    fn introduce_everywhere(&self) {
        for home in self.connected() {
            let homes = self.clone();
            tokio::spawn(async move { homes.introduce(&home).await });
        }
    }

    /// Says what this home is called, where it is now and what its hub can do, and hears the same from them.
    async fn introduce(&self, home: &FromHome) {
        let Ok(bridge) = self.bridge() else { return };
        if !bridge.is_here(home.key) {
            return;
        }
        let introduced = async {
            let theirs: Card = self.post(home.id, "/card", &self.card(bridge.place()).await?).await?;
            self.introduced(home, theirs).await
        };
        match introduced.await {
            Ok(()) => self.note_introduced(home),
            Err(error) => tracing::debug!(%error, "another home does not know where this one is now"),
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

    pub(crate) fn heard(&self, home: &FromHome, topics: Vec<String>) {
        for topic in topics.into_iter().filter(|topic| topic.len() <= 100).take(MOST_TOPICS) {
            if topic == PEOPLE {
                self.learn_people(home);
            }
            if topic == PEOPLE || topic == SHARED {
                self.learn_shared(home.id);
            }
            _ = self.0.news.send(HomeNews::Changed(home.id, topic));
        }
    }

    fn learn_people(&self, home: &FromHome) {
        let (homes, from) = (self.clone(), home.clone());
        self.learn(home.id, PEOPLE, move || {
            let (homes, from) = (homes.clone(), from.clone());
            async move { homes.try_learn_people(&from).await }
        });
    }

    async fn try_learn_people(&self, home: &FromHome) -> Result<()> {
        let mut people: Vec<Resident> = self.list(home.id, "/people", MOST_PEOPLE).await?;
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
        let mut delivering = self.0.delivering.lock();
        if let Some(more) = delivering.get_mut(&home) {
            *more = true;
            return;
        }
        delivering.insert(home, false);
        let homes = self.clone();
        tokio::spawn(async move {
            let mut pause = FIRST_PAUSE;
            loop {
                let failed = homes.deliver_all(home).await.err();
                if let Some(error) = &failed {
                    tracing::debug!(%error, "something still waits for another home");
                }
                // Once they are back, somebody begins again.
                let is_again = failed.is_some() && homes.is_here(home);
                {
                    let mut delivering = homes.0.delivering.lock();
                    if !delivering.insert(home, false).unwrap_or(false) && !is_again {
                        delivering.remove(&home);
                        return;
                    }
                }
                match is_again {
                    true => {
                        tokio::time::sleep(pause).await;
                        pause = (pause * 2).min(LONGEST_PAUSE);
                    }
                    false => pause = FIRST_PAUSE,
                }
            }
        });
    }

    async fn deliver_all(&self, home: Uuid) -> Result<()> {
        while let Some(first) = self.0.store.first_waiting(home).await? {
            let answer = self.ask(home, json(&first.path, first.body)?).await?;
            if let Err(error) = Self::read::<()>(answer).await {
                // It understood and does not want it, or it will not understand it tomorrow either. Asking again would only
                // hold up the rest. So would a hub that is broken for good, or pretends to be.
                if !error.is_final() && !self.0.store.fails(first.number).await? {
                    return Err(error);
                }
                tracing::warn!(id = %first.id, path = first.path, %error, "another home did not take something");
            }
            self.0.store.arrived(first.number).await?;
        }
        Ok(())
    }
}
