//! What people deleted outside of the databases of the home, such as posts and chats: a line in Activity for each of them,
//! where Undo restores it.
//!
//! Each feature keeps it in a database of its own, see [`hub_postgres::trash`]. With a [`Trash`], it only has to say which
//! one that is, and what else there is to do.

use std::collections::BTreeMap;

use futures::future::BoxFuture;
use hub_home::{Circles, Doer, Home};
use hub_postgres::trash::{self, By, Thrown, Which};
use hub_protocol::{
    Audience, Person,
    changes::{Change, ChangedThing, How, UndoneBy},
};
use sqlx::PgPool;
use uuid::Uuid;

use crate::{Asked, ChangesError, Elsewhere, Turned, Viewer};

/// Whoever deletes something of their own right now, for [`trash::throw_away`]. `person` is the one who is signed in. Nobody
/// else hears of it, because people may take back what they said.
pub fn who_deletes(person: Uuid) -> By {
    let doer = Doer::now().unwrap_or_else(|| Doer::new(Some(person), false));
    // Whoever deletes something again for somebody else does not make it their own.
    let person = doer.person.unwrap_or(person);
    By { deed: doer.deed, person, by_assistant: doer.is_assistant, seen_by: None }
}

/// The same for something that belongs to all who see it, such as an album. They would look for it, so Activity tells them
/// who deleted it.
pub fn who_deletes_for(person: Uuid, audience: Audience) -> By {
    let seen_by = match audience {
        Audience::Private => None,
        Audience::Circle(circle) => Some(circle),
        Audience::Home => Some(Uuid::nil()),
    };
    By { seen_by, ..who_deletes(person) }
}

/// Who sees that something was deleted.
fn audience(thing: &Thrown) -> Audience {
    match thing.seen_by {
        None => Audience::Private,
        Some(all) if all.is_nil() => Audience::Home,
        Some(circle) => Audience::Circle(circle),
    }
}

impl Viewer {
    fn may_restore(&self, thing: &Thrown) -> bool {
        self.may_undo(Some(thing.person), thing.by_assistant, audience(thing))
    }
}

/// A feature with things that can be restored after somebody has deleted them.
pub trait Trash: Send + Sync + 'static {
    /// The databases with what this person may have deleted, or others for them to see.
    fn databases(&self, viewer: Viewer) -> BoxFuture<'_, anyhow::Result<Vec<PgPool>>>;

    /// Puts back what this person deleted, or somebody else for them to see. False if that is not possible any more.
    fn restore(&self, viewer: Viewer, thing: Thrown) -> BoxFuture<'_, anyhow::Result<bool>>;

    /// Deletes once more what they have restored.
    fn delete(&self, viewer: Viewer, thing: Thrown) -> BoxFuture<'_, anyhow::Result<bool>>;
}

/// Shows the trash of a feature among the changes.
pub struct Deleted<T> {
    pub trash: T,
    /// Knows what people are called.
    pub family: Home,
    /// Knows who is in which group.
    pub circles: Circles,
}

impl<T: Trash> Deleted<T> {
    async fn thrown(&self, viewer: Viewer, which: Which<'_>) -> anyhow::Result<Vec<Thrown>> {
        let mut groups: Vec<Uuid> = self.circles.of(viewer.person).into_iter().map(|circle| circle.id).collect();
        groups.push(Uuid::nil());
        let mut all = Vec::new();
        for database in self.trash.databases(viewer).await? {
            all.extend(trash::thrown(&database, viewer.person, &groups, which).await?);
        }
        Ok(all)
    }
}

impl<T: Trash> Elsewhere for Deleted<T> {
    fn changes<'a>(&'a self, viewer: Viewer, asked: Asked<'a>) -> BoxFuture<'a, anyhow::Result<Vec<Change>>> {
        Box::pin(async move {
            let which = match asked {
                Asked::Newest { before, most } => Which::Newest { before, most },
                Asked::Among(ids) => Which::Deeds(ids),
                Asked::Whole(ref id) => Which::Deeds(std::slice::from_ref(id)),
            };
            let thrown = self.thrown(viewer, which).await?;
            if thrown.is_empty() {
                return Ok(Vec::new());
            }
            let mut changes = as_changes(viewer, thrown, &self.family.people().await?, asked.things());
            if let Asked::Newest { most, .. } = asked {
                changes.truncate(most);
            }
            Ok(changes)
        })
    }

    fn turn_back(&self, viewer: Viewer, id: Uuid, again: bool) -> BoxFuture<'_, anyhow::Result<Option<Turned>>> {
        Box::pin(async move {
            let mut turned = None;
            let things = self.thrown(viewer, Which::Deeds(&[id])).await?;
            if !things.iter().all(|thing| viewer.may_restore(thing)) {
                return Err(ChangesError::NotAllowed.into());
            }
            for thing in things {
                if thing.restored_at.is_some() != again {
                    continue;
                }
                let name = thing.name.clone();
                let done = match again {
                    false => self.trash.restore(viewer, thing).await,
                    true => {
                        // It stays the same line in Activity.
                        let (deed, person, is_assistant) = (thing.deed, Some(thing.person), thing.by_assistant);
                        let doer = Doer { deed, person, is_assistant, home: None };
                        doer.does(self.trash.delete(viewer, thing)).await
                    }
                };
                let is_done = done.unwrap_or_else(|error| {
                    tracing::warn!("“{name}” could not be restored or deleted again: {error:#}");
                    false
                });
                let turned: &mut Turned = turned.get_or_insert_default();
                match is_done {
                    true => turned.went_back += 1,
                    false => turned.stayed += 1,
                }
            }
            Ok(turned)
        })
    }
}

fn reach(audience: Audience) -> u8 {
    match audience {
        Audience::Private => 0,
        Audience::Circle(_) => 1,
        Audience::Home => 2,
    }
}

/// Everything of one deed is one change. The newest comes first.
fn as_changes(viewer: Viewer, thrown: Vec<Thrown>, people: &[Person], most: usize) -> Vec<Change> {
    let who = |id: Uuid| people.iter().find(|person| person.id == id).cloned();
    let mut deeds: BTreeMap<Uuid, Vec<Thrown>> = BTreeMap::new();
    for one in thrown {
        deeds.entry(one.deed).or_default().push(one);
    }
    let change = |(id, all): (Uuid, Vec<Thrown>)| {
        let first = &all[0];
        let restored = all.iter().all(|one| one.restored_at.is_some());
        let undone = first
            .restored_at
            .filter(|_| restored)
            .map(|at| UndoneBy { by: first.restored_by.and_then(who), at: at.to_jiff() });
        let things = all.iter().take(most).map(|one| ChangedThing::new(How::Deleted, &one.kind, one.id, &*one.name));
        Change {
            id,
            at: first.at.to_jiff(),
            by: who(first.person),
            by_assistant: first.by_assistant,
            home: None,
            // Of several things, more people see some than others.
            audience: all.iter().map(audience).max_by_key(|seen| reach(*seen)).unwrap_or(Audience::Private),
            things: things.collect(),
            more: all.len().saturating_sub(most),
            undone,
            can_undo: all.iter().all(|one| viewer.may_restore(one)),
        }
    };
    let mut changes: Vec<Change> = deeds.into_iter().map(change).collect();
    changes.sort_by_key(|change| std::cmp::Reverse((change.at, change.id)));
    changes
}
