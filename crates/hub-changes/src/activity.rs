//! Everything that happened, in one list: what people changed, what the assistant did, and what the hub does automatically.
//!
//! What the assistant and the hub did is in each database, see [`hub_home::activity`], with the changes that came of it.
//! Changes that belong to nothing else are lines of their own.

use std::collections::{HashMap, HashSet};

use hub_home::{Home, activity::Kept};
use hub_protocol::{
    Audience, Person,
    activity::{Activity, Area, By, Filter, Item, ModelRequest, Sent, State},
    changes::Change,
};
use jiff::{Timestamp, tz::TimeZone};
use uuid::Uuid;

use crate::{
    Asked, ChangesError, History, PAGE, Part, ROWS, Result, THINGS, Viewer,
    areas::{is_in, part_of},
    joined,
};

/// The newest requests are enough to see what a model gets.
const REQUESTS: usize = 50;

impl History {
    /// The newest of what somebody can see, or what was before `before`. In a single app, whatever changed something there
    /// is a line of its own, also if it was a part of something larger.
    pub async fn activity(
        &self,
        viewer: Viewer,
        before: Option<Timestamp>,
        filter: Filter,
        area: Option<Area>,
        zone: &TimeZone,
    ) -> Result<Activity> {
        let homes = self.homes(viewer).await?;
        let part = area.map(part_of);
        let part = part.as_ref();
        let mut before = before;
        let mut items: Vec<Item> = Vec::new();
        // Some changes are nothing that people would recognize, and are left out.
        for _ in 0..5 {
            let (mut kept, mut parts, mut next) = (Vec::new(), Vec::new(), None::<Timestamp>);
            for (audience, home) in &homes {
                // One database may go further back than the other. What is older than that comes the next time.
                let entries = home.activity(before, PAGE, filter, part).await?;
                if entries.len() == PAGE {
                    next = next.max(entries.last().map(|entry| entry.at));
                }
                kept.extend(entries.into_iter().map(|entry| (*audience, entry)));
                let deeds = match filter {
                    Filter::Everything => home.deeds(before, None, part, PAGE, ROWS).await?,
                    Filter::People => home.deeds(before, Some(false), part, PAGE, ROWS).await?,
                    Filter::Assistant => home.deeds(before, Some(true), part, PAGE, ROWS).await?,
                    Filter::Hub | Filter::Outside => Vec::new(),
                };
                if deeds.len() == PAGE {
                    next = next.max(deeds.last().map(|deed| deed.at));
                }
                parts.extend(deeds.into_iter().map(|deed| Part { audience: *audience, deed }));
            }
            let mut elsewhere = match filter {
                Filter::Everything | Filter::People | Filter::Assistant => {
                    self.elsewhere(viewer, Asked::Newest { before, most: PAGE }, &mut next).await?
                }
                Filter::Hub | Filter::Outside => Vec::new(),
            };
            elsewhere.retain(|change| match filter {
                Filter::People => !change.by_assistant,
                Filter::Assistant => change.by_assistant,
                _ => true,
            });
            elsewhere.retain(|change| part.is_none_or(|part| is_in(change, part)));
            elsewhere.retain(|change| next.is_none_or(|next| change.at >= next));
            kept.retain(|(_, entry)| next.is_none_or(|next| entry.at >= next));
            parts.retain(|part| next.is_none_or(|next| part.deed.at >= next));
            // Here it is a part of a line that is shown.
            let is_shown = |id: &Uuid| kept.iter().any(|(_, entry)| entry.entry.deeds.contains(id));
            let of_the_assistant = parts.iter().filter(|part| part.deed.by_assistant).map(|part| part.deed.id);
            let of_the_assistant =
                of_the_assistant.chain(elsewhere.iter().filter(|one| one.by_assistant).map(|one| one.id));
            let belongs = match part {
                None => belongs_to_something(&homes, of_the_assistant.collect()).await?,
                Some(_) => of_the_assistant.filter(is_shown).collect(),
            };
            parts.retain(|part| !belongs.contains(&part.deed.id));
            elsewhere.retain(|change| !belongs.contains(&change.id));
            let mut alone: HashSet<Uuid> = parts.iter().map(|part| part.deed.id).collect();
            alone.extend(elsewhere.iter().map(|change| change.id));

            let wanted: Vec<Uuid> = kept.iter().flat_map(|(_, entry)| &entry.entry.deeds).copied().collect();
            if !wanted.is_empty() {
                for (audience, home) in &homes {
                    let deeds = home.deeds_among(&wanted, ROWS).await?;
                    parts.extend(deeds.into_iter().map(|deed| Part { audience: *audience, deed }));
                }
                elsewhere.extend(self.elsewhere(viewer, Asked::Among(&wanted), &mut None).await?);
            }
            let (own, mut came): (Vec<Change>, Vec<Change>) =
                joined(self.described(viewer, &homes, parts, zone, THINGS).await?, elsewhere, THINGS)
                    .into_iter()
                    .partition(|change| alone.contains(&change.id));
            items.extend(own.into_iter().map(only_changes));
            let people: HashMap<Uuid, Person> = match kept.iter().any(|(_, entry)| entry.entry.person.is_some()) {
                true => self.family.people().await?.into_iter().map(|person| (person.id, person)).collect(),
                false => HashMap::new(),
            };
            items.extend(kept.into_iter().map(|(audience, entry)| item(audience, entry, &people, &mut came)));
            before = next;
            if next.is_none() || items.len() >= PAGE / 2 {
                break;
            }
        }
        items.sort_by_key(|item| std::cmp::Reverse((item.at, item.id)));
        Ok(Activity { items, next: before })
    }

    /// What models got to read for something that the assistant did outside of a chat, and what they answered.
    pub async fn requests(&self, viewer: Viewer, id: Uuid) -> Result<Vec<ModelRequest>> {
        for (_, home) in self.homes(viewer).await? {
            if let Some(requests) = home.requests_of_activity(id, REQUESTS).await? {
                return Ok(requests);
            }
        }
        Err(ChangesError::NotFound)
    }

    /// The same for a single one of them.
    pub async fn request(&self, viewer: Viewer, id: Uuid) -> Result<ModelRequest> {
        for (_, home) in self.homes(viewer).await? {
            if let Some(request) = home.request_of_activity(id).await? {
                return Ok(request);
            }
        }
        Err(ChangesError::NotFound)
    }
}

/// Those that are a part of something else that this person can see.
async fn belongs_to_something(homes: &[(Audience, Home)], ids: Vec<Uuid>) -> Result<HashSet<Uuid>> {
    let mut belongs = HashSet::new();
    if !ids.is_empty() {
        for (_, home) in homes {
            belongs.extend(home.deeds_of_activity(&ids).await?);
        }
    }
    Ok(belongs)
}

/// Nobody has written down more about it than what changed.
fn only_changes(change: Change) -> Item {
    Item {
        id: change.id,
        at: change.at,
        began: Some(change.at),
        by: if change.by_assistant { By::Assistant } else { By::Person },
        person: change.by.clone(),
        title: String::new(),
        times: 1,
        amount: None,
        state: State::Done,
        status: None,
        next_at: None,
        reason: None,
        audience: change.audience,
        sources: Vec::new(),
        changes: vec![change],
        models: Vec::new(),
        sent: None,
        conversation: None,
        requests: 0,
    }
}

fn item(audience: Audience, kept: Kept, people: &HashMap<Uuid, Person>, changes: &mut Vec<Change>) -> Item {
    let Kept { id, began, at, times, entry, requests } = kept;
    let mut sent = entry.sent;
    // What a model reads leaves the home as well, if it runs somewhere else.
    let mut by_provider: HashMap<&str, Vec<&str>> = HashMap::new();
    for made in entry.models.iter().filter(|made| !made.by.at_home) {
        by_provider.entry(&made.by.provider).or_default().push(&made.by.name);
    }
    let mut by_provider: Vec<_> = by_provider.into_iter().collect();
    by_provider.sort();
    sent.extend(by_provider.into_iter().map(|(provider, models)| Sent {
        to: provider.to_owned(),
        what: format!("Everything {} read for this", models.join(" and ")),
    }));
    Item {
        id,
        at,
        began: Some(began),
        by: match entry.person {
            _ if entry.by_assistant => By::Assistant,
            Some(_) => By::Person,
            None => By::Hub,
        },
        person: entry.person.and_then(|person| people.get(&person).cloned()),
        title: entry.title,
        times,
        amount: entry.amount,
        state: entry.state,
        status: entry.status,
        next_at: entry.next_at,
        reason: entry.reason,
        audience,
        sources: entry.sources,
        changes: changes.extract_if(.., |change| entry.deeds.contains(&change.id)).collect(),
        models: entry.models,
        sent: Some(sent),
        conversation: entry.conversation,
        requests,
    }
}
