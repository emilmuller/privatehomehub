//! Photos, videos, folders and albums.
//!
//! `hub-blobs` keeps the bytes. This crate remembers what they are called and decides who may see them. Everything
//! belongs to one audience: the household or a single user. Every query goes through [`Viewer`], which only knows
//! the two audiences of the person asking, so other people's private files do not exist as far as anyone can tell.

mod access;
mod albums;
mod error;
mod items;
mod media;
mod routes;
mod sweep;
mod uploads;

use std::{collections::HashSet, sync::Arc, time::Duration};

use hub_blobs::{Key, Store};
use hub_home::{Home, RestorePoints};
use sqlx::PgPool;
use tokio::sync::Notify;
use uuid::Uuid;

pub use access::Viewer;
pub use error::{FilesError, Result};
pub use routes::router;

/// Everything about files. Cheap to clone.
#[derive(Clone)]
pub struct Files(Arc<Inner>);

struct Inner {
    pool: PgPool,
    store: Store,
    /// Seals the keys of all audiences. It lies with the hub's other secrets, not in the database.
    key: Key,
    home: Home,
    restore_points: RestorePoints,
    new_pictures: Notify,
    /// Uploads that are receiving or finishing right now, because two requests must not write to one file.
    busy: std::sync::Mutex<HashSet<Uuid>>,
}

impl Files {
    pub async fn open(
        pool: PgPool,
        store: Store,
        key: Key,
        home: Home,
        restore_points: RestorePoints,
    ) -> anyhow::Result<Self> {
        sqlx::migrate!().run(&pool).await?;
        let (new_pictures, busy) = Default::default();
        Ok(Self(Arc::new(Inner { pool, store, key, home, restore_points, new_pictures, busy })))
    }

    /// Makes previews and tidies up for as long as the hub runs.
    pub async fn work(self) {
        let previews = async {
            loop {
                if let Err(error) = self.make_previews().await {
                    tracing::error!("Making previews failed: {error}");
                }
                let _ = tokio::time::timeout(Duration::from_secs(10 * 60), self.0.new_pictures.notified()).await;
            }
        };
        let sweeping = async {
            let mut hours = tokio::time::interval(Duration::from_secs(60 * 60));
            loop {
                hours.tick().await;
                if let Err(error) = self.sweep().await {
                    tracing::error!("Emptying the trash failed: {error}");
                }
            }
        };
        tokio::join!(previews, sweeping);
    }
}
