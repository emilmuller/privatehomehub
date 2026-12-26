//! Finds skills for people who only know what they need. There is no official list of all skills, so the hub looks into
//! collections of publishers that many people know, and remembers for a day what is in there.

use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, PoisonError},
    time::{Duration, Instant},
};

use futures::future::join_all;
use hub_internet::Internet;
use hub_protocol::skills::Lead;

use crate::{
    fetch, included,
    link::{self, Place},
    read,
};

/// They hardly ever change.
const FRESH: Duration = Duration::from_secs(24 * 60 * 60);
/// Nobody waits longer than this for a search. What comes later is there for the next one.
const PATIENCE: Duration = Duration::from_secs(12);
const MOST_FOUND: usize = 12;

static KNOWN: LazyLock<Vec<Lead>> =
    LazyLock::new(|| serde_json::from_str(include_str!("known.json")).expect("a test reads this file"));

/// What is in the collections, by their links.
#[derive(Default)]
pub struct Leads(Mutex<HashMap<String, (Instant, Vec<Lead>)>>);

impl Leads {
    /// The skills that have all these words in them. For no words, these are those of the hub and the collections.
    pub async fn find(&self, internet: &Internet, text: &str) -> Vec<Lead> {
        let words: Vec<String> = text.split_whitespace().map(str::to_lowercase).collect();
        if words.is_empty() {
            return included::leads().iter().chain(KNOWN.iter()).cloned().collect();
        }
        let all = join_all(KNOWN.iter().map(|collection| self.inside(internet, collection))).await;
        let has = |text: &str| words.iter().all(|word| text.to_lowercase().contains(word));
        let mut found: Vec<(u8, Lead)> = Vec::new();
        for lead in included::leads().iter().chain(KNOWN.iter()).chain(all.iter().flatten()) {
            let rank = match () {
                () if lead.name.to_lowercase() == words.join(" ") => 0,
                () if has(&lead.name) => 1,
                () if has(&format!("{} {}", lead.name, lead.about)) => 2,
                () => continue,
            };
            found.push((rank, lead.clone()));
        }
        found.sort_by_key(|(rank, _)| *rank);
        found.truncate(MOST_FOUND);
        found.into_iter().map(|(_, lead)| lead).collect()
    }

    async fn inside(&self, internet: &Internet, collection: &Lead) -> Vec<Lead> {
        let kept = self.0.lock().unwrap_or_else(PoisonError::into_inner).get(&collection.link).cloned();
        if let Some((_, leads)) = kept.filter(|(at, _)| at.elapsed() < FRESH) {
            return leads;
        }
        let Some(Place::Repository(at)) = link::read(&collection.link) else { return Vec::new() };
        let fetched = match tokio::time::timeout(PATIENCE, fetch::repository(internet, &at)).await {
            Ok(Ok(fetched)) => fetched,
            Ok(Err(error)) => {
                tracing::info!("The skills of {} can't be searched: {error}", collection.name);
                return Vec::new();
            }
            Err(_) => return Vec::new(),
        };
        let lead = |skill: hub_protocol::skills::SkillOffer| Lead {
            link: at.link(None, read::home(&skill.path)),
            name: hub_connectors::words(&skill.name),
            about: skill.about,
            publisher: collection.publisher.clone(),
            is_collection: false,
        };
        let leads: Vec<Lead> = fetched.contents.skills.into_iter().map(lead).collect();
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        all.insert(collection.link.clone(), (Instant::now(), leads.clone()));
        leads
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_known_collection_is_a_repository() {
        for lead in KNOWN.iter() {
            assert!(
                matches!(link::read(&lead.link), Some(Place::Repository(_))) && lead.is_collection,
                "{}",
                lead.name
            );
        }
    }
}
