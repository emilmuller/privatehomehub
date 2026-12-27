//! What was attached and removed, as a part of Activity, where whoever sees both can undo it.

use std::collections::{HashMap, HashSet};

use futures::future::BoxFuture;
use hub_changes::{Asked, Elsewhere, Turned, Viewer};
use hub_index::{Key, Reader};
use hub_protocol::{
    Audience, Person,
    attachments::Attachable,
    changes::{Change, ChangedThing, How, Said, UndoneBy},
    search::Found,
};
use uuid::Uuid;

use crate::{
    Attachments, Result,
    store::{self, Changed, Which},
};

/// Deeds to read at once. Many can be about something that whoever looks cannot see.
const AT_ONCE: usize = 100;

fn reader(viewer: Viewer) -> Reader {
    Reader::now(viewer.user, viewer.person)
}

/// Whether the attachment is there now, if nobody has touched it since.
fn is_there(part: &Changed) -> bool {
    part.was_added != part.undone_at.is_some()
}

/// What a page is called, or else its address.
fn name(part: &Changed, seen: &HashMap<Key, Found>) -> Option<String> {
    match part.row.what() {
        Attachable::Thing(_) => Some(seen.get(&part.row.thing()?)?.title.clone()),
        Attachable::Web { address, title } => Some(if title.is_empty() { address } else { title }),
    }
}

impl Attachments {
    /// Parts of deeds that this viewer can see, and all that is known of what they are about.
    async fn visible(&self, viewer: Viewer, parts: Vec<Changed>) -> Result<(Vec<Changed>, HashMap<Key, Found>)> {
        let keys = parts.iter().flat_map(|part| part.row.thing().into_iter().chain([part.row.to()]));
        let seen = self.seen(&reader(viewer), keys).await?;
        let sees = |part: &Changed| {
            seen.contains_key(&part.row.to()) && part.row.thing().is_none_or(|key| seen.contains_key(&key))
        };
        Ok((parts.into_iter().filter(sees).collect(), seen))
    }

    async fn found(&self, viewer: Viewer, asked: Asked<'_>) -> Result<Vec<Change>> {
        let (mut before, most, among) = match asked {
            Asked::Newest { before, most } => (before, most, None),
            Asked::Among(ids) => (None, usize::MAX, Some(ids)),
            Asked::Whole(ref id) => (None, usize::MAX, Some(std::slice::from_ref(id))),
        };
        let mut changes = Vec::new();
        let mut people: Option<Vec<Person>> = None;
        loop {
            let which = among.map_or(Which::Before(before, AT_ONCE), Which::Deeds);
            let parts = self.store.changes(which).await?;
            let deeds: HashSet<Uuid> = parts.iter().map(|part| part.deed).collect();
            let is_last = among.is_some() || deeds.len() < AT_ONCE;
            // The time of a deed is that of the last thing in it.
            let last = parts.iter().rev().take_while(|part| Some(part.deed) == parts.last().map(|last| last.deed));
            before = last.map(|part| part.at.to_jiff()).max();
            let (parts, seen) = self.visible(viewer, parts).await?;
            if !parts.is_empty() && people.is_none() {
                people = Some(self.home.people().await?);
            }
            let people = people.as_deref().unwrap_or_default();
            changes.extend(
                parts
                    .chunk_by(|one, other| one.deed == other.deed)
                    .filter_map(|deed| change(deed, &seen, people, asked.things())),
            );
            if is_last || changes.len() >= most {
                break;
            }
        }
        changes.truncate(most);
        Ok(changes)
    }

    async fn turned(&self, viewer: Viewer, deed: Uuid, again: bool) -> Result<Option<Turned>> {
        let parts = self.store.changes(Which::Deeds(&[deed])).await?;
        let (mut parts, seen) = self.visible(viewer, parts).await?;
        parts.retain(|part| part.undone_at.is_some() == again);
        if parts.is_empty() {
            return Ok(None);
        }
        let mut turned = Turned::default();
        let mut tx = self.store.begin().await?;
        for part in &parts {
            let row = part.row.clone();
            let done =
                if is_there(part) { store::take(&mut tx, &row).await? } else { store::put(&mut tx, row).await? };
            // Somebody else has done the same since.
            *(if done.is_some() { &mut turned.went_back } else { &mut turned.stayed }) += 1;
            store::turned(&mut tx, deed, &part.row, viewer.person, !again).await?;
        }
        tx.commit().await?;
        for part in &parts {
            let place = seen.get(&part.row.to()).map_or(Audience::Private, |found| found.audience);
            self.tell(Some(viewer.user), place, [&part.row], &seen);
            self.touch(&part.row.to());
        }
        Ok(Some(turned))
    }
}

/// Everything that belongs to one deed.
fn change(parts: &[Changed], seen: &HashMap<Key, Found>, people: &[Person], most: usize) -> Option<Change> {
    let last = parts.iter().max_by_key(|part| part.at.to_jiff())?;
    let mut things: Vec<ChangedThing> = Vec::new();
    let mut audience = None;
    for part in parts {
        let to = seen.get(&part.row.to())?;
        let seen_by =
            part.row.thing().and_then(|key| seen.get(&key)).map_or(to.audience, |what| to.audience.and(what.audience));
        // As in the rest of Activity, it says that others see it if they see any of it.
        audience = Some(match audience {
            None | Some(Audience::Private) => seen_by,
            Some(known) if seen_by == Audience::Private => known,
            Some(_) if seen_by == Audience::Home => seen_by,
            Some(known) => known,
        });
        let name = Some(Said::Text(name(part, seen)?));
        let (was, became) = if part.was_added { (None, name) } else { (name, None) };
        let at = things.iter().position(|thing| thing.id == Some(to.id)).unwrap_or_else(|| {
            things.push(ChangedThing::new(How::Changed, &to.kind, to.id, &*to.title));
            things.len() - 1
        });
        let known = things.remove(at);
        things.insert(at, known.with("Attachment", was, became));
    }
    let who = |id: Option<Uuid>| people.iter().find(|person| Some(person.id) == id).cloned();
    let undone = parts.iter().map(|part| part.undone_at).min().flatten();
    let more = things.len().saturating_sub(most);
    things.truncate(most);
    Some(Change {
        id: last.deed,
        at: last.at.to_jiff(),
        by: who(last.done_by),
        by_assistant: last.done_by_assistant,
        home: None,
        audience: audience?,
        things,
        more,
        undone: undone.map(|at| UndoneBy { by: who(last.undone_by), at: at.to_jiff() }),
        can_undo: true,
    })
}

impl Elsewhere for Attachments {
    fn changes<'a>(&'a self, viewer: Viewer, asked: Asked<'a>) -> BoxFuture<'a, anyhow::Result<Vec<Change>>> {
        Box::pin(async move { Ok(self.found(viewer, asked).await?) })
    }

    fn turn_back(&self, viewer: Viewer, id: Uuid, again: bool) -> BoxFuture<'_, anyhow::Result<Option<Turned>>> {
        Box::pin(async move { Ok(self.turned(viewer, id, again).await?) })
    }
}
