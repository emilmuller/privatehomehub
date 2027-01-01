//! For parts of the hub that rest on what others keep, such as the wiki, which says where it knows something from.

use std::collections::{HashMap, HashSet};

use hub_protocol::{
    self as protocol,
    search::{Entry, EntryPart, Found},
};
use hub_search::{Key, Part, Thing};
use uuid::Uuid;

use crate::{Audience, HIDDEN, Index, Reader, Source, called, source::is_private};

impl Index {
    /// The whole of these things as they are now, for whoever may see them. The others are missing.
    pub async fn things(&self, reader: &Reader, keys: &[Key]) -> anyhow::Result<Vec<(Audience, Thing)>> {
        self.those(reader, keys, false).await
    }

    async fn those(&self, reader: &Reader, keys: &[Key], only_named: bool) -> anyhow::Result<Vec<(Audience, Thing)>> {
        let mut things = Vec::new();
        let audiences = self.audiences(reader);
        for (name, ids) in by_source(keys) {
            let Some(source) = self.source(&name) else { continue };
            for audience in &audiences {
                let read = if only_named { source.name_them(*audience, &ids) } else { source.read(*audience, &ids) };
                things.extend(read.await?.into_iter().map(|mut thing| {
                    self.label(*audience, &mut thing);
                    (*audience, thing)
                }));
            }
        }
        things.retain(|(_, thing)| is_for(reader, thing));
        Ok(things)
    }

    /// Who can see each of these, and what it is called now, in the words of this reader, without what is written in it.
    /// The others are missing. What stands on several shelves, such as a page with a part that is only for its owner, is
    /// once in it, with the most people.
    pub async fn standing(&self, reader: &Reader, keys: &[Key]) -> anyhow::Result<Vec<(protocol::Audience, Thing)>> {
        let things = self.those(reader, keys, true).await?.into_iter();
        let mut things: Vec<_> = things.map(|(shelf, thing)| (called(reader, shelf), thing)).collect();
        things.sort_by_key(|(audience, _)| match audience {
            protocol::Audience::Home => 0,
            protocol::Audience::Circle(_) => 1,
            protocol::Audience::Private => 2,
        });
        let mut known = HashSet::new();
        things.retain(|(_, thing)| known.insert(thing.key.clone()));
        Ok(things)
    }

    /// These the way a search shows them, by their keys. The ones that this reader cannot see are missing.
    pub async fn shown(&self, reader: &Reader, keys: &[Key]) -> anyhow::Result<HashMap<Key, Found>> {
        let standing = self.standing(reader, keys).await?.into_iter();
        Ok(standing.map(|(audience, thing)| (thing.key.clone(), about(thing, audience))).collect())
    }

    /// Everything that there is to read about one of them, for a person.
    pub async fn entry(&self, reader: &Reader, key: &Key) -> anyhow::Result<Option<Entry>> {
        let Some(source) = self.source(&key.source) else { return Ok(None) };
        for audience in self.audiences(reader) {
            let Some(mut thing) = source.read_out(audience, key.id).await? else { continue };
            self.label(audience, &mut thing);
            if !is_for(reader, &thing) {
                continue;
            }
            let parts = std::mem::take(&mut thing.parts).into_iter().filter(|part| !part.text.is_empty());
            return Ok(Some(Entry {
                parts: parts.map(|Part { name, text, .. }| EntryPart { name, text }).collect(),
                about: about(thing, called(reader, audience)),
            }));
        }
        Ok(None)
    }

    /// The thing with this id, whatever part of the hub keeps it. The AI knows things by nothing but that.
    pub async fn named(&self, reader: &Reader, id: Uuid) -> Option<Key> {
        let keys: Vec<Key> = self.sources().iter().map(|source| Key::new(source.name(), id)).collect();
        let there = self.are_there(reader, &keys).await;
        keys.into_iter().find(|key| there.contains(key))
    }

    /// Which of these are still there for this reader, whatever part of the hub keeps them.
    pub async fn seen_by(&self, reader: &Reader, ids: &[Uuid]) -> HashSet<Uuid> {
        let sources = self.sources();
        let keys = sources.iter().flat_map(|source| ids.iter().map(|id| Key::new(source.name(), *id)));
        self.are_there(reader, &keys.collect::<Vec<_>>()).await.into_iter().map(|key| key.id).collect()
    }

    /// Who has each of these, of everybody whose things can be found. If nobody can say, nobody has them.
    pub async fn who_has(&self, keys: &[Key]) -> HashMap<Key, Vec<Audience>> {
        let audiences: Vec<Audience> = self.0.places.lock().keys().copied().collect();
        let sources = by_source(keys).into_iter().filter_map(|(name, ids)| Some((self.source(&name)?, ids)));
        let asked = sources.flat_map(|(source, ids)| {
            let ask = move |audience: &Audience| {
                let (source, ids, audience) = (source.clone(), ids.clone(), *audience);
                async move {
                    let there = source.still_there(audience, &ids).await.unwrap_or_else(|error| {
                        tracing::error!("Nobody knows who has something from {}: {error:#}", source.name());
                        Vec::new()
                    });
                    there.into_iter().map(|id| (Key::new(source.name(), id), audience)).collect::<Vec<_>>()
                }
            };
            audiences.iter().map(ask)
        });
        let mut who: HashMap<Key, Vec<Audience>> = HashMap::new();
        for (key, audience) in futures::future::join_all(asked).await.into_iter().flatten() {
            who.entry(key).or_default().push(audience);
        }
        who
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

/// What there is to say of something without looking for any words in it.
fn about(thing: Thing, audience: protocol::Audience) -> Found {
    Found {
        private: is_private(&thing),
        source: thing.key.source.into_owned(),
        id: thing.key.id,
        kind: thing.kind.into(),
        title: thing.title,
        within: thing.within,
        at: thing.at,
        page: None,
        part: None,
        part_id: None,
        text: String::new(),
        marks: Vec::new(),
        audience,
        score: 1.,
    }
}

/// Whether this reader may see something that is on one of their shelves.
fn is_for(reader: &Reader, thing: &Thing) -> bool {
    let is_hidden = thing.labels.iter().any(|label| label == HIDDEN);
    (!reader.only_open || !is_private(thing)) && (reader.with_hidden || !is_hidden)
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
