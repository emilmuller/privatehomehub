//! For parts of the hub that rest on what others keep, such as the wiki, which says where it knows something from.

use std::collections::{HashMap, HashSet};

use hub_search::{Key, Thing};
use uuid::Uuid;

use crate::{
    Audience, HIDDEN, Index, Reader, Source,
    source::{is_private, mark},
};

impl Index {
    /// The whole of these things as they are now, for whoever may see them. The others are missing.
    pub async fn things(&self, reader: &Reader, keys: &[Key]) -> anyhow::Result<Vec<(Audience, Thing)>> {
        let mut things = Vec::new();
        let audiences = self.audiences(reader);
        for (name, ids) in by_source(keys) {
            let Some(source) = self.source(&name) else { continue };
            for audience in &audiences {
                let read = source.read(*audience, &ids).await?;
                things.extend(read.into_iter().map(|mut thing| {
                    mark(*audience, &mut thing);
                    (*audience, thing)
                }));
            }
        }
        let is_hidden = |thing: &Thing| thing.labels.iter().any(|label| label == HIDDEN);
        things.retain(|(_, thing)| {
            (!reader.only_open || !is_private(thing)) && (reader.with_hidden || !is_hidden(thing))
        });
        Ok(things)
    }

    /// The thing with this id, whatever part of the hub keeps it. The AI knows things by nothing but that.
    pub async fn named(&self, reader: &Reader, id: Uuid) -> Option<Key> {
        let keys: Vec<Key> = self.sources().iter().map(|source| Key::new(source.name(), id)).collect();
        let there = self.are_there(reader, &keys).await;
        keys.into_iter().find(|key| there.contains(key))
    }

    /// Which of these are still there for this reader. If nobody can say, they are not.
    pub async fn are_there(&self, reader: &Reader, keys: &[Key]) -> HashSet<Key> {
        let sources = by_source(keys).into_iter().filter_map(|(name, ids)| Some((self.source(&name)?, ids)));
        let audiences = &self.audiences(reader);
        let asked = sources.flat_map(|(source, ids)| {
            audiences.iter().map(move |audience| {
                let (source, ids) = (source.clone(), ids.clone());
                async move { there(reader, &*source, *audience, &ids).await }
            })
        });
        futures::future::join_all(asked).await.into_iter().flatten().collect()
    }
}

/// Leaves out what is hidden from this reader. If nobody can say, all of it is.
pub(crate) async fn shown(reader: &Reader, source: &dyn Source, audience: Audience, ids: Vec<Uuid>) -> Vec<Uuid> {
    if reader.with_hidden || ids.is_empty() {
        return ids;
    }
    match source.hidden(audience, &ids).await {
        Ok(hidden) => ids.into_iter().filter(|id| !hidden.contains(id)).collect(),
        Err(error) => {
            tracing::error!("Nobody knows whether something from {} is hidden: {error:#}", source.name());
            Vec::new()
        }
    }
}

async fn there(reader: &Reader, source: &dyn Source, audience: Audience, ids: &[Uuid]) -> Vec<Key> {
    match source.still_there(audience, ids).await {
        Ok(there) => {
            let there = shown(reader, source, audience, there).await;
            there.into_iter().map(|id| Key::new(source.name(), id)).collect()
        }
        Err(error) => {
            tracing::error!("Nobody knows whether something from {} is still there: {error:#}", source.name());
            Vec::new()
        }
    }
}

fn by_source(keys: &[Key]) -> HashMap<String, Vec<Uuid>> {
    let mut by_source: HashMap<String, Vec<Uuid>> = HashMap::new();
    for key in keys {
        by_source.entry(key.source.to_string()).or_default().push(key.id);
    }
    by_source
}
