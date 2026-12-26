//! Connections to other systems with photos, such as Immich.
//!
//! People can go on using what they have. The hub asks it what is new, brings that over and remembers which photo is
//! which, so that a change there arrives here. It only ever reads from the other system.
//!
//! Unlike files that somebody exported (`hub-import`), this runs on the hub: it is always on, and the photos should
//! come over while everybody sleeps.
//!
//! 1. A [`Service`](service::Service) says what there is, and all of it is written down first.
//! 2. Then one after the other comes over. An interruption costs at most the photos that were on their way.
//!
//! The hub is where the photos live from then on. What somebody changes or deletes here stays that way, and what is
//! deleted there stays here. **Another system** is another `Service`.

mod immich;
mod routes;
mod service;
mod store;
mod work;

use std::{
    collections::HashSet,
    sync::{Arc, PoisonError},
};

use hub_files::Files;
use hub_live::{Live, To};
use hub_protocol::sources::{ChangeSource, NewSource, SOURCES, Source};
use hub_safe::Safe;
use sqlx::PgPool;
use tokio::sync::{Mutex, Notify, Semaphore};
use uuid::Uuid;

pub use routes::router;
use service::Trouble;
use store::Store;

/// Photos on their way at the same time, of all connections together. The hub has other things to do.
const AT_ONCE: usize = 2;

#[derive(Debug, thiserror::Error)]
pub enum SourcesError {
    #[error("there is no such connection")]
    NotFound,
    /// Words for people.
    #[error("{0}")]
    Refused(String),
    #[error(transparent)]
    Safe(#[from] hub_safe::Error),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

pub type Result<T, E = SourcesError> = std::result::Result<T, E>;

/// Whose connections to look at.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Who {
    pub user: Uuid,
    pub person: Uuid,
}

/// Cheap to clone.
#[derive(Clone)]
pub struct Sources(Arc<Inner>);

struct Inner {
    store: Store,
    safe: Safe,
    files: Files,
    live: Live,
    http: reqwest::Client,
    changed: Notify,
    slots: Semaphore,
    /// Connections that somebody works on right now.
    busy: Mutex<HashSet<Uuid>>,
    /// Those whose account was removed. Nothing comes over for them.
    resting: std::sync::Mutex<HashSet<Uuid>>,
}

/// What the key is called in the safe.
fn secret(id: Uuid) -> String {
    format!("source/{id}")
}

impl Sources {
    pub async fn open(pool: PgPool, safe: Safe, files: Files, live: Live) -> anyhow::Result<Self> {
        sqlx::migrate!().run(&pool).await?;
        Ok(Self(Arc::new(Inner {
            store: Store(pool),
            safe,
            files,
            live,
            http: service::client()?,
            changed: Notify::new(),
            slots: Semaphore::new(AT_ONCE),
            busy: Mutex::default(),
            resting: Default::default(),
        })))
    }

    /// Whether the hub leaves the connections of this account alone, because it was removed.
    pub fn set_resting(&self, user: Uuid, rests: bool) {
        let mut resting = self.0.resting.lock().unwrap_or_else(PoisonError::into_inner);
        if rests {
            resting.insert(user)
        } else {
            resting.remove(&user)
        };
        drop(resting);
        self.0.changed.notify_one();
    }

    fn rests(&self, user: Uuid) -> bool {
        self.0.resting.lock().unwrap_or_else(PoisonError::into_inner).contains(&user)
    }

    fn tell(&self, user: Uuid) {
        self.0.live.tell(To::User(user), SOURCES);
    }

    async fn list(&self, who: Who) -> Result<Vec<Source>> {
        self.0.store.list(who.user).await
    }

    async fn one(&self, who: Who, id: Uuid) -> Result<Source> {
        self.list(who).await?.into_iter().find(|source| source.id == id).ok_or(SourcesError::NotFound)
    }

    async fn add(&self, who: Who, new: NewSource) -> Result<Source> {
        let key = new.key.trim();
        let (address, account) = service::find(&self.0.http, new.service, &new.address, key).await?;
        let list = self.list(who).await?;
        let known = list.iter().find(|it| (it.service, &it.address, &it.account) == (new.service, &address, &account));
        if let Some(known) = known {
            // Somebody connects it again, perhaps with a new key.
            let change = ChangeSource {
                stay_connected: Some(new.stay_connected),
                paused: Some(false),
                key: Some(key.to_owned()),
            };
            return self.change(who, known.id, change).await;
        }
        let id = Uuid::now_v7();
        self.0.safe.put(&secret(id), key)?;
        if let Err(error) = self.0.store.add(id, who, &new, &address, &account).await {
            self.0.safe.remove(&secret(id))?;
            return Err(error);
        }
        self.tell(who.user);
        self.0.changed.notify_one();
        self.one(who, id).await
    }

    async fn change(&self, who: Who, id: Uuid, change: ChangeSource) -> Result<Source> {
        let source = self.one(who, id).await?;
        if let Some(key) = change.key.as_deref().map(str::trim) {
            let account = service::open(&self.0.http, source.service, &source.address, key).hello().await;
            if account.map_err(Trouble::for_people)? != source.account {
                return Err(SourcesError::Refused(format!(
                    "This API key belongs to someone other than {}",
                    source.account
                )));
            }
            self.0.safe.put(&secret(id), key)?;
        }
        self.0.store.change(id, &change).await?;
        self.tell(who.user);
        self.0.changed.notify_one();
        self.one(who, id).await
    }

    async fn look_now(&self, who: Who, id: Uuid) -> Result<()> {
        self.one(who, id).await?;
        self.0.store.look_now(id).await?;
        self.tell(who.user);
        self.0.changed.notify_one();
        Ok(())
    }

    async fn remove(&self, who: Who, id: Uuid) -> Result<()> {
        self.one(who, id).await?;
        self.0.store.remove(id).await?;
        self.0.safe.remove(&secret(id))?;
        self.tell(who.user);
        Ok(())
    }

    /// Ends all the connections of an account, because it is deleted.
    pub async fn forget(&self, user: Uuid) -> Result<()> {
        for source in self.0.store.list(user).await? {
            self.0.store.remove(source.id).await?;
            self.0.safe.remove(&secret(source.id))?;
        }
        Ok(())
    }
}
