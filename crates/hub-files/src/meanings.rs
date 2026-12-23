//! What all pictures show, kept in memory, so that a search among a hundred thousand of them takes no time.

use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, Instant},
};

use futures::TryStreamExt;
use hub_vision::Vector;
use tokio::sync::RwLock;
use uuid::Uuid;

use crate::{Files, Result};

pub(crate) struct Meaning {
    pub source: [u8; 32],
    pub audience: Uuid,
    pub vector: Vector,
}

/// Read from the database when somebody searches, and forgotten a while later: a hub can be a small device.
#[derive(Default)]
pub(crate) struct Meanings {
    known: RwLock<Option<Vec<Meaning>>>,
    /// Since when nobody has searched.
    quiet: Mutex<Option<Instant>>,
}

const REST: Duration = Duration::from_secs(10 * 60);

impl Meanings {
    /// The model has looked at one more. If nobody has searched yet, it is read with all others.
    pub async fn add(&self, source: &[u8], audience: Uuid, vector: Vector) {
        if let (Some(all), Ok(source)) = (&mut *self.known.write().await, source.try_into()) {
            all.push(Meaning { source, audience, vector });
        }
    }

    /// Called now and then.
    pub fn rest(&self) {
        let quiet = *self.quiet.lock().unwrap_or_else(|e| e.into_inner());
        if quiet.is_some_and(|since| since.elapsed() > REST)
            && let Ok(mut known) = self.known.try_write()
        {
            *known = None;
        }
    }
}

impl Files {
    /// The pictures of some audiences that are at least this close to a meaning, and how close. Some of them may have been
    /// deleted by now.
    pub(crate) async fn similar(
        &self,
        audiences: &[Uuid],
        meaning: &Vector,
        least: f32,
    ) -> Result<HashMap<[u8; 32], f32>> {
        let meanings = &self.0.eyes.meanings.known;
        *self.0.eyes.meanings.quiet.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
        if meanings.read().await.is_none() {
            let mut known = meanings.write().await;
            if known.is_none() {
                *known = Some(self.read_meanings().await?);
            }
        }
        let known = meanings.read().await;
        let ours = known.iter().flatten().filter(|one| audiences.contains(&one.audience));
        let similar = ours.map(|one| (one.source, one.vector.similarity(meaning)));
        Ok(similar.filter(|(_, similarity)| *similarity >= least).collect())
    }

    async fn read_meanings(&self) -> Result<Vec<Meaning>> {
        let mut rows = sqlx::query_as::<_, (Vec<u8>, Uuid, Vec<u8>)>(
            "select m.source, b.audience, m.vector from meanings m join blobs b on b.id = m.source
             where m.model = $1 and m.vector <> ''",
        )
        .bind(self.0.eyes.kind.name)
        .fetch(&self.0.pool);
        let mut all = Vec::new();
        while let Some((source, audience, vector)) = rows.try_next().await? {
            if let Ok(source) = source.try_into() {
                all.push(Meaning { source, audience, vector: Vector::from_bytes(&vector) });
            }
        }
        Ok(all)
    }
}
