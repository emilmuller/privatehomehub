//! Who changed what lately and what else happened, in words that people understand, and the way back.
//!
//! The databases write down every row that somebody changes, see [`hub_home::changes`]. This makes something of it that
//! people can read, whatever feature or table it is from: what is in the database `home` for everyone, and what is private
//! or in a group only for those it belongs to. What is kept elsewhere, such as files, joins in with [`Elsewhere`].

mod activity;
mod areas;
mod routes;
mod trash;
mod words;

use std::{
    collections::{BTreeSet, HashMap, HashSet},
    sync::Arc,
};

use futures::future::BoxFuture;
use hub_home::{Draft, Home, HomeError, Preview, PrivateHomes, changes::Deed, undo::NewTable};
use hub_homes::Homes;
use hub_protocol::{
    Audience, Person, Role,
    access::Added,
    changes::{Change, ChangedThing, Changes, How, Reverted, UndoneBy},
};
use hub_vault::SignedInDevice;
use jiff::{Timestamp, civil::Date, tz::TimeZone};
use uuid::Uuid;

pub use routes::router;
pub use trash::{Deleted, Trash, who_deletes, who_deletes_for};
pub use words::DATED;
use words::{Names, Row, VERSIONS};

/// How many people get at once.
const PAGE: usize = 40;
/// Enough to say what it was about.
const ROWS: usize = 200;
/// The others are only counted, until somebody opens the change.
pub const THINGS: usize = 12;
/// Nobody reads more than this, also not of a change that they opened.
pub const MOST_THINGS: usize = 2_000;

#[derive(Debug, thiserror::Error)]
pub enum ChangesError {
    #[error("there is no such change")]
    NotFound,
    /// Shown to people as it is.
    #[error("{0}")]
    Refused(&'static str),
    #[error("only administrators can undo what others did")]
    NotAllowed,
    #[error(transparent)]
    Home(#[from] HomeError),
    #[error("the database failed")]
    Database(#[from] sqlx::Error),
    #[error("something outside of the databases of the home failed: {0:#}")]
    Elsewhere(anyhow::Error),
}

impl ChangesError {
    /// What a feature says no to with one of these stays that.
    fn from_elsewhere(error: anyhow::Error) -> Self {
        error.downcast().unwrap_or_else(Self::Elsewhere)
    }
}

pub type Result<T, E = ChangesError> = std::result::Result<T, E>;

/// Who asks.
#[derive(Debug, Clone, Copy)]
pub struct Viewer {
    pub user: Uuid,
    pub person: Uuid,
    pub role: Role,
}

impl From<&SignedInDevice> for Viewer {
    fn from(device: &SignedInDevice) -> Self {
        Self { user: device.user_id, person: device.person_id, role: device.role }
    }
}

impl Viewer {
    /// What people did themselves, or the assistant for them, is theirs to undo. Whoever takes care of the hub can undo
    /// everything that everyone sees, and only a child cannot undo what the assistant did for the whole family. A group
    /// belongs to all who are in it, so the grown-ups among them can undo everything there.
    fn may_undo(&self, person: Option<Uuid>, by_assistant: bool, audience: Audience) -> bool {
        let is_child = self.role == Role::Child;
        person == Some(self.person)
            || match audience {
                Audience::Private => true,
                Audience::Circle(_) => !is_child,
                Audience::Home => self.role.is_in_charge() || by_assistant && person.is_none() && !is_child,
            }
    }
}

/// Which changes somebody wants to see.
#[derive(Debug, Clone, Copy)]
pub enum Asked<'a> {
    /// The newest, or those before a time, and at most so many.
    Newest {
        before: Option<Timestamp>,
        most: usize,
    },
    Among(&'a [Uuid]),
    /// One of them, with everything that it changed.
    Whole(Uuid),
}

impl Asked<'_> {
    /// How many things of each change to name.
    pub fn things(&self) -> usize {
        if matches!(self, Self::Whole(_)) { MOST_THINGS } else { THINGS }
    }
}

/// Knows changes of what is not in the databases of the home. A change has the id of its [`hub_home::Doer::deed`], so that
/// everything that somebody did at once is a single one, wherever it is kept.
pub trait Elsewhere: Send + Sync {
    /// Those that this person can see, with the newest first.
    fn changes<'a>(&'a self, viewer: Viewer, asked: Asked<'a>) -> BoxFuture<'a, anyhow::Result<Vec<Change>>>;

    /// Undoes everything that belongs to a change, or does it again. `None` if there is nothing to undo.
    fn turn_back(&self, viewer: Viewer, id: Uuid, again: bool) -> BoxFuture<'_, anyhow::Result<Option<Turned>>>;
}

/// The changes in the databases of the family, of each person and of each group, and elsewhere. Cheap to clone.
#[derive(Clone)]
pub struct History {
    family: Home,
    private: PrivateHomes,
    elsewhere: Arc<[Arc<dyn Elsewhere>]>,
    others: Homes,
}

/// What happened in one database.
struct Part {
    audience: Audience,
    deed: Deed,
}

impl History {
    /// `others` are the connected homes, which can see some of what people here have.
    pub fn new(family: Home, private: PrivateHomes, elsewhere: Vec<Arc<dyn Elsewhere>>, others: Homes) -> Self {
        Self { family, private, elsewhere: elsewhere.into(), others }
    }

    /// Those from elsewhere. If a page of them is full, `next` says where it ends, as it does for the databases.
    async fn elsewhere(&self, viewer: Viewer, asked: Asked<'_>, next: &mut Option<Timestamp>) -> Result<Vec<Change>> {
        let mut found = Vec::new();
        for elsewhere in self.elsewhere.iter() {
            let changes = elsewhere.changes(viewer, asked).await.map_err(ChangesError::from_elsewhere)?;
            if matches!(asked, Asked::Newest { most, .. } if changes.len() >= most) {
                *next = (*next).max(changes.last().map(|change| change.at));
            }
            found.extend(changes);
        }
        Ok(found)
    }

    /// The databases that somebody can see.
    async fn homes(&self, viewer: Viewer) -> Result<Vec<(Audience, Home)>> {
        let circles = self.private.circles().of(viewer.person).into_iter();
        let private = circles.map(|circle| (Audience::Circle(circle.id), circle.id));
        let mut homes = vec![(Audience::Home, self.family.clone())];
        for (audience, owner) in std::iter::once((Audience::Private, viewer.user)).chain(private) {
            homes.extend(self.private.open_if_there(owner).await?.map(|private| (audience, private.home)));
        }
        Ok(homes)
    }

    /// The newest changes that somebody can see, or those before `before`.
    pub async fn all(&self, viewer: Viewer, before: Option<Timestamp>, zone: &TimeZone) -> Result<Changes> {
        let homes = self.homes(viewer).await?;
        let mut before = before;
        let mut found = Vec::new();
        // Some change nothing that people would recognize, and are left out.
        for _ in 0..5 {
            let mut parts = Vec::new();
            let mut next: Option<Timestamp> = None;
            for (audience, home) in &homes {
                let deeds = home.deeds(before, None, None, PAGE, ROWS).await?;
                // One database may go further back than the other. What is older than that comes the next time.
                if deeds.len() == PAGE {
                    next = next.max(deeds.last().map(|deed| deed.at));
                }
                parts.extend(deeds.into_iter().map(|deed| Part { audience: *audience, deed }));
            }
            let mut elsewhere = self.elsewhere(viewer, Asked::Newest { before, most: PAGE }, &mut next).await?;
            elsewhere.retain(|change| next.is_none_or(|next| change.at >= next));
            parts.retain(|part| next.is_none_or(|next| part.deed.at >= next));
            found.extend(joined(self.described(viewer, &homes, parts, zone, THINGS).await?, elsewhere, THINGS));
            before = next;
            if next.is_none() || found.len() >= PAGE / 2 {
                break;
            }
        }
        Ok(Changes { changes: found, next: before })
    }

    /// Those of these that somebody can see.
    pub async fn among(&self, viewer: Viewer, ids: &[Uuid], zone: &TimeZone) -> Result<Vec<Change>> {
        let homes = self.homes(viewer).await?;
        let mut parts = Vec::new();
        for (audience, home) in &homes {
            let deeds = home.deeds_among(ids, ROWS).await?;
            parts.extend(deeds.into_iter().map(|deed| Part { audience: *audience, deed }));
        }
        let elsewhere = self.elsewhere(viewer, Asked::Among(ids), &mut None).await?;
        Ok(joined(self.described(viewer, &homes, parts, zone, THINGS).await?, elsewhere, THINGS))
    }

    /// One change with everything that it changed.
    pub async fn one(&self, viewer: Viewer, id: Uuid, zone: &TimeZone) -> Result<Change> {
        let homes = self.homes(viewer).await?;
        let mut parts = Vec::new();
        for (audience, home) in &homes {
            parts.extend(home.deed(id).await?.map(|deed| Part { audience: *audience, deed }));
        }
        let elsewhere = self.elsewhere(viewer, Asked::Whole(id), &mut None).await?;
        let described = self.described(viewer, &homes, parts, zone, MOST_THINGS).await?;
        joined(described, elsewhere, MOST_THINGS).pop().ok_or(ChangesError::NotFound)
    }

    async fn described(
        &self,
        viewer: Viewer,
        homes: &[(Audience, Home)],
        parts: Vec<Part>,
        zone: &TimeZone,
        most: usize,
    ) -> Result<Vec<Change>> {
        let people: HashMap<Uuid, Person> =
            self.family.people().await?.into_iter().map(|person| (person.id, person)).collect();
        let rows: Vec<Vec<Row>> = parts.iter().map(|part| part.deed.rows.iter().map(Row::read).collect()).collect();
        let names = names(homes, &rows).await?;
        let mut changes: Vec<Change> = Vec::new();
        for (Part { audience, deed }, rows) in parts.into_iter().zip(&rows) {
            let mut things = words::things(rows, &names, zone);
            if things.is_empty() {
                continue;
            }
            let can_undo = viewer.may_undo(deed.person, deed.by_assistant, audience)
                && deed.how_many <= hub_home::changes::MOST_ROWS;
            // Something that moved from one database to another is a single change. It says who sees it or saw it, if that
            // is more than one person.
            if let Some(known) = changes.iter_mut().find(|change| change.id == deed.id) {
                known.can_undo &= can_undo;
                if known.audience == Audience::Private || audience == Audience::Home {
                    known.audience = audience;
                }
                if most > THINGS {
                    known.things.append(&mut things);
                }
                known.more += things.len();
                continue;
            }
            let more = things.len().saturating_sub(most);
            things.truncate(most);
            let person = |id: Option<Uuid>| id.and_then(|id| people.get(&id).cloned());
            let undone = deed.undone.map(|undone| UndoneBy { by: person(undone.by), at: undone.at });
            changes.push(Change {
                id: deed.id,
                at: deed.at,
                by: person(deed.person),
                by_assistant: deed.by_assistant,
                home: deed.home,
                audience,
                things,
                more,
                undone,
                can_undo,
            });
        }
        changes.sort_by_key(|change| std::cmp::Reverse((change.at, change.id)));
        Ok(changes)
    }

    /// Who has added something, as long as the hub remembers.
    pub async fn added(&self, viewer: Viewer, id: Uuid) -> Result<Option<Added>> {
        for (_, home) in self.homes(viewer).await? {
            if let Some(added) = home.added(id).await? {
                let person = match added.person {
                    Some(id) => self.family.person(id).await?,
                    None => None,
                };
                return Ok(Some(Added { by: person, by_assistant: added.by_assistant, at: added.at }));
            }
        }
        Ok(None)
    }

    pub async fn undo(&self, viewer: Viewer, id: Uuid) -> Result<Reverted> {
        self.turn_back(viewer, id, false).await
    }

    /// Does again what somebody has undone.
    pub async fn redo(&self, viewer: Viewer, id: Uuid) -> Result<Reverted> {
        self.turn_back(viewer, id, true).await
    }

    async fn turn_back(&self, viewer: Viewer, id: Uuid, again: bool) -> Result<Reverted> {
        let mut found = Vec::new();
        for (audience, home) in self.homes(viewer).await? {
            if let Some(deed) = home.deed(id).await? {
                if !viewer.may_undo(deed.person, deed.by_assistant, audience) {
                    return Err(ChangesError::NotAllowed);
                }
                if deed.how_many > hub_home::changes::MOST_ROWS {
                    return Err(ChangesError::Refused(
                        "This change is too large to undo. Use a restore point instead.",
                    ));
                }
                found.push((home, deed));
            }
        }
        let is_there = !found.is_empty() || !self.elsewhere(viewer, Asked::Among(&[id]), &mut None).await?.is_empty();
        if !is_there {
            return Err(ChangesError::NotFound);
        }
        let (mut stayed, mut is_done, mut all) = (0, false, 0);
        for (home, deed) in found {
            let left = if again { home.redo_deed(id).await? } else { home.undo_deed(id).await? };
            is_done |= left.is_some();
            stayed += left.unwrap_or_default();
            all += deed.how_many;
        }
        for elsewhere in self.elsewhere.iter() {
            if let Some(turned) = elsewhere.turn_back(viewer, id, again).await.map_err(ChangesError::from_elsewhere)? {
                is_done = true;
                stayed += turned.stayed;
                all += turned.stayed + turned.went_back;
            }
        }
        match is_done {
            false if again => Err(ChangesError::Refused("Someone has already redone this change.")),
            false => Err(ChangesError::Refused("Someone has already undone this change.")),
            true if stayed >= all => {
                Err(ChangesError::Refused("This can't be undone, because someone has changed it since."))
            }
            true => {
                if !again {
                    self.share_again(viewer, id).await?;
                }
                Ok(Reverted { stayed })
            }
        }
    }

    /// What was deleted and is back now goes to the homes that saw it before.
    async fn share_again(&self, viewer: Viewer, id: Uuid) -> Result<()> {
        let change = self.one(viewer, id, &TimeZone::UTC).await?;
        let deleted = change.things.iter().filter(|thing| thing.how == How::Deleted);
        let deleted: Vec<Uuid> = deleted.filter_map(|thing| thing.id).collect();
        let shared = self.others.share_again(&deleted, change.at).await;
        shared.map_err(|error| ChangesError::Elsewhere(error.into()))
    }
}

/// What became of one thing.
#[derive(Debug, Clone, PartialEq)]
pub struct Done {
    pub thing: ChangedThing,
    /// Who sees it now, or saw it in the end.
    pub audience: Audience,
    /// Who saw it until then, if it moved.
    pub before: Option<Audience>,
}

/// Everything that one deed did in these databases, what matters most first.
pub async fn done(homes: &[(Audience, Home)], deed: Uuid, zone: &TimeZone) -> Result<Vec<Done>> {
    let mut parts = Vec::new();
    for (audience, home) in homes {
        parts.extend(home.deeds_among(&[deed], ROWS).await?.into_iter().map(|deed| (*audience, deed)));
    }
    if parts.is_empty() {
        return Ok(Vec::new());
    }
    let rows: Vec<Vec<Row>> = parts.iter().map(|(_, deed)| deed.rows.iter().map(Row::read).collect()).collect();
    let names = names(homes, &rows).await?;
    let mut all = Vec::new();
    for ((audience, _), rows) in parts.into_iter().zip(&rows) {
        all.extend(words::things(rows, &names, zone).into_iter().map(|thing| (audience, thing)));
    }
    Ok(put_together(all))
}

/// What is gone from one database and new in another has moved, and is one thing.
fn put_together(all: Vec<(Audience, ChangedThing)>) -> Vec<Done> {
    let mut done: Vec<Done> = Vec::new();
    for (audience, thing) in all {
        let same = |one: &&mut Done| one.thing.id.is_some() && one.thing.id == thing.id && one.audience != audience;
        match done.iter_mut().find(same) {
            Some(known) if known.thing.how == How::Deleted && thing.how != How::Deleted => {
                let before = std::mem::replace(&mut known.audience, audience);
                (known.before, known.thing) = (Some(before), ChangedThing { how: How::Changed, ..thing });
            }
            Some(known) if known.thing.how != How::Deleted && thing.how == How::Deleted => {
                known.before = Some(audience);
                known.thing.how = How::Changed;
            }
            _ => done.push(Done { thing, audience, before: None }),
        }
    }
    done.sort_by_key(|one| one.thing.how);
    done
}

/// What was turned back of a change elsewhere.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Turned {
    pub went_back: usize,
    /// How many parts of it stayed, because somebody has changed them since.
    pub stayed: usize,
}

/// Everything of one deed is a single change, wherever it is kept.
fn joined(mut changes: Vec<Change>, elsewhere: Vec<Change>, most: usize) -> Vec<Change> {
    for other in elsewhere {
        let Some(known) = changes.iter_mut().find(|change| change.id == other.id) else {
            changes.push(other);
            continue;
        };
        known.can_undo &= other.can_undo;
        if known.audience == Audience::Private || other.audience == Audience::Home {
            known.audience = other.audience;
        }
        known.more += other.more;
        for thing in other.things {
            // One part of something can be in the home and another one elsewhere.
            match known.things.iter_mut().find(|one| one.id.is_some() && one.id == thing.id) {
                Some(there) => there.fields.extend(thing.fields),
                None => known.things.push(thing),
            }
        }
        known.more += known.things.len().saturating_sub(most);
        known.things.truncate(most);
    }
    changes.sort_by_key(|change| std::cmp::Reverse((change.at, change.id)));
    changes
}

/// What a change is about that nobody has made yet.
#[derive(Debug, Clone, Default)]
pub struct Told {
    /// What matters most comes first.
    pub things: Vec<ChangedThing>,
    /// How many there are besides those.
    pub more: usize,
    /// The days that it has to do with: those on which something is now, and those on which it would be.
    pub days: Vec<Date>,
    /// What is new or was moved, although its day is over already.
    pub over: Vec<Over>,
}

/// Something that would only happen once, and in the past.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Over {
    pub id: Uuid,
    pub name: String,
    pub on: Date,
}

/// Says what a preview would change in one database. `homes` are all that the one who looks can see, because things have
/// their names there.
pub async fn told(homes: &[(Audience, Home)], draft: &Draft, preview: &Preview, zone: &TimeZone) -> Result<Told> {
    let rows = [draft.changes().iter().map(Row::read).collect::<Vec<_>>()];
    let (mut known, new) = futures::try_join!(names(homes, &rows), preview.shows(names(homes, &rows)))?;
    known.of.extend(new.of);
    known.first_versions.extend(new.first_versions);
    let mut things = words::things(&rows[0], &known, zone);
    let more = things.len().saturating_sub(THINGS);
    things.truncate(THINGS);

    let mut days: BTreeSet<Date> = rows[0].iter().flat_map(|row| row.days(zone)).collect();
    // Whoever comes along to an event changes a row that does not say when it is.
    let mentioned: Vec<Uuid> = rows[0].iter().flat_map(Row::mentions).collect();
    for (_, home) in homes {
        days.extend(preview.shows(days_of_events(home, &mentioned)).await?);
    }
    let over = words::long_over(&rows[0], &known, zone.to_datetime(Timestamp::now()).date());
    Ok(Told { things, more, days: days.into_iter().collect(), over })
}

/// Says what would be in tables that nobody has made yet, and what each of them is for. `homes` as for [`told`].
pub async fn told_of_new_tables(homes: &[(Audience, Home)], tables: &[NewTable], zone: &TimeZone) -> Result<Told> {
    let rows: Vec<Vec<Row>> = tables.iter().map(|table| table.rows.iter().map(Row::read).collect()).collect();
    let names = names(homes, &rows).await?;
    let mut things: Vec<ChangedThing> =
        tables.iter().zip(&rows).flat_map(|(table, rows)| words::new_table(table, rows, &names, zone)).collect();
    let all = tables.iter().map(|table| 1 + table.how_many).sum::<usize>();
    things.truncate(THINGS);
    Ok(Told { more: all - things.len(), things, ..Told::default() })
}

async fn days_of_events(home: &Home, ids: &[Uuid]) -> Result<Vec<Date>> {
    let days = "select to_jsonb(array[starts, ends]::date[]) from events where id = any($1)";
    let mut connection = home.connection().await?;
    let days: Vec<sqlx::types::Json<Vec<Date>>> =
        sqlx::query_scalar(days).bind(ids).fetch_all(&mut *connection).await?;
    Ok(days.into_iter().flat_map(|days| days.0).collect())
}

/// What everything is called that these rows mention. What is gone has the name it had in the end.
async fn names(homes: &[(Audience, Home)], rows: &[Vec<Row>]) -> Result<Names> {
    let mut missing: HashSet<Uuid> = rows.iter().flatten().flat_map(Row::mentions).collect();
    let mut names = Names::default();
    for (_, home) in homes {
        let ids: Vec<Uuid> = missing.iter().copied().collect();
        let mut connection = home.connection().await?;
        let there: Vec<(Uuid, String, String)> =
            sqlx::query_as("select id, kind, name from entities where id = any($1)")
                .bind(&ids)
                .fetch_all(&mut *connection)
                .await?;
        drop(connection);
        for (id, kind, name) in there {
            missing.remove(&id);
            names.of.insert(id, (kind, name));
        }
    }
    for (table, of) in VERSIONS.into_iter().filter(|(table, _)| rows.iter().flatten().any(|row| row.table == *table)) {
        // Both are written in this program.
        let first = format!("select distinct on ({of}) id from {table} order by {of}, id");
        for (_, home) in homes {
            let first = sqlx::query_scalar::<_, Uuid>(sqlx::AssertSqlSafe(&*first));
            names.first_versions.extend(first.fetch_all(&mut *home.connection().await?).await?);
        }
    }
    for (_, home) in homes {
        let ids: Vec<Uuid> = missing.iter().copied().collect();
        for (id, kind, name) in home.names_of_deleted(&ids).await? {
            missing.remove(&id);
            names.of.insert(id, (kind, name));
        }
    }
    Ok(names)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_moved_is_one_thing() {
        let [list, trip] = [Uuid::now_v7(), Uuid::now_v7()];
        let thing =
            |id, how| ChangedThing { id: Some(id), kind: "list".into(), name: "Packing".into(), how, fields: vec![] };
        let (home, own) = (Audience::Home, Audience::Private);
        let done = put_together(vec![
            (home, thing(list, How::Added)),
            (home, thing(trip, How::Deleted)),
            (own, thing(list, How::Deleted)),
            (own, thing(trip, How::Added)),
        ]);
        let moved = |id, audience, before| Done { thing: thing(id, How::Changed), audience, before: Some(before) };
        assert_eq!(done, [moved(list, home, own), moved(trip, own, home)]);
    }
}
