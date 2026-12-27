use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    sync::Arc,
};

use hub_live::Live;
use hub_protocol::{Audience, Chosen, Circle, DeletedCircle, KEEP_DELETED_CIRCLES, clean_name};
use jiff::{SignedDuration, Timestamp};
use jiff_sqlx::ToSqlx;
use parking_lot::RwLock;
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

use crate::{HomeError, Result};

/// Some of the people at home, who share things that the others do not know of: a present, the parents' papers, or what
/// two of them plan. Cheap to clone.
///
/// What a circle has says so in `seen_by`, where the id of the circle takes the place of the account's. So
/// everything that can be private can also be in a circle, and whoever is not in it cannot tell that it exists.
///
/// Circles name people and not accounts. Who is in them is kept in memory, because every request asks.
///
/// A circle can also be for several groups and people at once. It follows the groups: whoever comes into one of them is in
/// it from then on, and whoever leaves is not, unless they are in it in another way as well. What it is made of only shows
/// to those who are in the groups themselves, see [`All::as_known_to`].
///
/// When the account of somebody is removed, they wait (`Circle::waiting`). They are in their circles again once that account
/// is restored. With another account, somebody else in a circle has to say first that it is them, see
/// [`Circles::vouch`]. An administrator can make a new account for anybody, and must not get into a circle that way. The same
/// goes for the first account of somebody.
///
/// Somebody can delete one that has a name. Then it is as if it were not there, for everybody, until one of those who were
/// in it brings it back. The hub deletes for good what nobody wanted back for [`KEEP_DELETED_CIRCLES`].
#[derive(Clone)]
pub struct Circles {
    pool: PgPool,
    all: Arc<RwLock<All>>,
    live: Live,
    /// Held while something changes, so that two do not make the same circle.
    turn: Arc<tokio::sync::Mutex<()>>,
}

#[derive(Clone, Default)]
struct All {
    /// These never say which groups they are made of. Nobody gets that by accident.
    there: Vec<Circle>,
    deleted: Vec<DeletedCircle>,
    /// What those are made of that are for groups, by their ids.
    parts: HashMap<Uuid, Parts>,
    /// Who waits in which circle, with the account that brings them back.
    waits: HashMap<Uuid, BTreeMap<Uuid, Uuid>>,
}

/// Several groups and people at once.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Parts {
    groups: BTreeSet<Uuid>,
    /// Those who were chosen besides.
    people: BTreeSet<Uuid>,
}

impl All {
    /// Whoever is in a group, also if somebody has deleted it. What it shares with others stays with all who have it.
    fn people_in(&self, group: Uuid) -> &[Uuid] {
        let deleted = self.deleted.iter().map(|gone| &gone.circle);
        self.there.iter().chain(deleted).find(|circle| circle.id == group).map_or(&[], |circle| &circle.people)
    }

    /// Finds out again who is in those that are for groups.
    fn count(&mut self) {
        let now: HashMap<Uuid, Vec<Uuid>> = (self.parts.iter())
            .map(|(id, parts)| {
                let in_groups = parts.groups.iter().flat_map(|group| self.people_in(*group));
                let all: BTreeSet<Uuid> = parts.people.iter().chain(in_groups).copied().collect();
                (*id, all.into_iter().collect())
            })
            .collect();
        for circle in &mut self.there {
            if let Some(people) = now.get(&circle.id) {
                circle.people.clone_from(people);
            }
        }
        for circle in self.there.iter_mut().chain(self.deleted.iter_mut().map(|gone| &mut gone.circle)) {
            let waits = self.waits.get(&circle.id).into_iter().flat_map(BTreeMap::keys);
            circle.waiting = waits.filter(|person| !circle.people.contains(person)).copied().collect();
        }
    }

    /// Lets everybody in again whom `is_back` names, by the circle, the person and the account that they had.
    fn let_in(&mut self, by: Option<Uuid>, is_back: impl Fn(Uuid, Uuid, Uuid) -> bool) -> Vec<Uuid> {
        let Self { there, deleted, parts, waits } = self;
        let mut changed = Vec::new();
        for (id, waiting) in waits.iter_mut() {
            let back: Vec<Uuid> =
                waiting.extract_if(.., |person, had| is_back(*id, *person, *had)).map(|(it, _)| it).collect();
            if back.is_empty() {
                continue;
            }
            changed.push(*id);
            match parts.get_mut(id) {
                Some(parts) => parts.people.extend(back),
                None => {
                    let deleted = deleted.iter_mut().map(|gone| &mut gone.circle);
                    if let Some(circle) = there.iter_mut().chain(deleted).find(|circle| circle.id == *id) {
                        circle.people.extend(back);
                        circle.people.sort();
                    }
                }
            }
        }
        waits.retain(|_, waiting| !waiting.is_empty());
        self.touch(&changed, by);
        changed
    }

    /// Their chats follow who is in them, by the time of the last change.
    fn touch(&mut self, ids: &[Uuid], by: Option<Uuid>) {
        for circle in self.there.iter_mut().filter(|circle| ids.contains(&circle.id)) {
            (circle.changed, circle.changed_by) = (later_than(circle.changed), by);
        }
    }

    /// The circle with those of its groups that this person is in. Whoever is in another one looks the same to them as
    /// somebody who was chosen. They only hear that somebody else can let more people in.
    fn as_known_to(&self, person: Uuid, circle: &Circle) -> Circle {
        let Some(parts) = self.parts.get(&circle.id) else { return circle.clone() };
        let of_these = || self.there.iter().filter(|one| parts.groups.contains(&one.id));
        let groups: Vec<Uuid> = of_these().filter(|one| one.people.contains(&person)).map(|one| one.id).collect();
        let can_grow = of_these().any(|one| !one.people.contains(&person));
        if groups.is_empty() {
            return Circle { can_grow, ..circle.clone() };
        }
        let unknown = parts.groups.iter().filter(|group| !groups.contains(group));
        let in_unknown = unknown.flat_map(|group| self.people_in(*group));
        let besides: BTreeSet<Uuid> = parts.people.iter().chain(in_unknown).copied().collect();
        Circle { groups, besides: besides.into_iter().collect(), can_grow, ..circle.clone() }
    }
}

type Time = jiff_sqlx::Timestamp;
type Row = (Uuid, Option<String>, Time, Option<Uuid>, Option<Uuid>, Option<Time>, Option<Uuid>, Vec<Uuid>);

/// What stands in for an account that was deleted for good, or that there never was.
const GONE: Uuid = Uuid::nil();

impl Circles {
    pub async fn open(pool: PgPool, live: Live) -> Result<Self> {
        hub_migrations::update(sqlx::migrate!("./circles"), &pool).await?;
        let rows: Vec<Row> = sqlx::query_as(
            "select id, name, changed_at, changed_by, chat_by, deleted_at, deleted_by,
                    array(select person_id from circle_people
                          where circle_id = id and waits_for is null order by person_id)
             from circles order by created_at, id",
        )
        .fetch_all(&pool)
        .await?;
        let of_groups: Vec<(Uuid, Vec<Uuid>)> =
            sqlx::query_as("select circle_id, array_agg(group_id) from circle_groups group by circle_id")
                .fetch_all(&pool)
                .await?;
        let of_groups: HashMap<Uuid, Vec<Uuid>> = of_groups.into_iter().collect();
        let waits: Vec<(Uuid, Uuid, Uuid)> =
            sqlx::query_as("select circle_id, person_id, waits_for from circle_people where waits_for is not null")
                .fetch_all(&pool)
                .await?;
        let mut all = All::default();
        for (circle, person, account) in waits {
            all.waits.entry(circle).or_default().insert(person, account);
        }
        for (id, name, changed, changed_by, chat_by, deleted, by, people) in rows {
            if let Some(groups) = of_groups.get(&id) {
                let parts =
                    Parts { groups: groups.iter().copied().collect(), people: people.iter().copied().collect() };
                all.parts.insert(id, parts);
            }
            let circle = Circle { id, name, changed_by, chat_by, changed: changed.to_jiff(), ..Circle::of(people) };
            match deleted.zip(by) {
                Some((deleted, by)) => all.deleted.push(DeletedCircle { circle, deleted: deleted.to_jiff(), by }),
                None => all.there.push(circle),
            }
        }
        all.count();
        for circle in &all.there {
            live.set_circle(circle.id, circle.people.iter().copied());
        }
        Ok(Self { pool, all: Arc::new(RwLock::new(all)), live, turn: Arc::default() })
    }

    /// Those that this person is in, the ones with a name first. Nobody hears of any others.
    pub fn of(&self, person: Uuid) -> Vec<Circle> {
        let mut circles = self.known_to(person, |_| true);
        circles.sort_by_key(|circle| (circle.name.is_none(), circle.name.as_ref().map(|name| name.to_lowercase())));
        circles
    }

    /// `None` as well if this person is not in it.
    pub fn for_person(&self, id: Uuid, person: Uuid) -> Option<Circle> {
        self.known_to(person, |circle| circle.id == id).pop()
    }

    fn known_to(&self, person: Uuid, is_wanted: impl Fn(&Circle) -> bool) -> Vec<Circle> {
        let all = self.all.read();
        let theirs = all.there.iter().filter(|circle| circle.people.contains(&person) && is_wanted(circle));
        theirs.map(|circle| all.as_known_to(person, circle)).collect()
    }

    /// Whether an id is that of a circle, and not of an account or a chat.
    pub fn is_there(&self, id: Uuid) -> bool {
        self.get(id).is_some()
    }

    /// For parts of the hub that work for all who are in it. Whoever asks for a person uses
    /// [`for_person`](Self::for_person), which also says the groups that it is for.
    pub fn get(&self, id: Uuid) -> Option<Circle> {
        self.look(|circle| circle.id == id).pop()
    }

    /// Whether somebody who sees what is for `now` doesn't see what is for `to`. `me` is the one that is private to.
    pub fn takes_away(&self, me: Uuid, now: Audience, to: Audience) -> bool {
        let all = self.all.read();
        match (now, to) {
            (_, Audience::Home) | (Audience::Private, _) => false,
            (Audience::Home, _) => true,
            (Audience::Circle(now), Audience::Private) => all.people_in(now).iter().any(|person| *person != me),
            (Audience::Circle(now), Audience::Circle(to)) => {
                let still = all.people_in(to);
                all.people_in(now).iter().any(|person| !still.contains(person))
            }
        }
    }

    /// For parts of the hub that work for everybody, such as the search. It must not get to people.
    pub fn all(&self) -> Vec<Circle> {
        self.look(|_| true)
    }

    /// Whether an id is that of a circle, also of one that somebody has deleted and can still bring back.
    pub(crate) fn is_known(&self, id: Uuid) -> bool {
        self.is_there(id) || !self.look_deleted(|gone| gone.circle.id == id).is_empty()
    }

    fn look(&self, is_wanted: impl Fn(&Circle) -> bool) -> Vec<Circle> {
        let all = self.all.read();
        all.there.iter().filter(|circle| is_wanted(circle)).cloned().collect()
    }

    fn look_deleted(&self, is_wanted: impl Fn(&DeletedCircle) -> bool) -> Vec<DeletedCircle> {
        let all = self.all.read();
        all.deleted.iter().filter(|gone| is_wanted(gone)).cloned().collect()
    }

    /// The circle without a name that is for exactly these people and groups, and for whoever asks. For one group and nobody
    /// else, it is the group. `None` if nothing is shared with only them yet.
    pub fn find(&self, by: Uuid, wanted: &Chosen) -> Result<Option<Circle>> {
        Ok(self.with_parts(by, &self.parts(by, wanted)?))
    }

    /// The same, and makes it if it is not there yet.
    pub async fn with(&self, by: Uuid, wanted: &Chosen) -> Result<Circle> {
        let _turn = self.turn.lock().await;
        let parts = self.parts(by, wanted)?;
        match self.with_parts(by, &parts) {
            Some(there) => Ok(there),
            None => self.make(by, None, parts.people.into_iter().collect(), None, parts.groups).await,
        }
    }

    /// Whoever is in one of the groups comes and goes with it, also whoever asks. Without a group, they are one of the
    /// people.
    fn parts(&self, by: Uuid, Chosen { groups, people }: &Chosen) -> Result<Parts> {
        if groups.is_empty() {
            let people = chosen(by, people.iter().copied())?.into_iter().collect();
            return Ok(Parts { groups: BTreeSet::new(), people });
        }
        // Whoever is not in a group does not hear that there is one.
        let known = groups.iter().map(|id| self.for_person(*id, by).filter(|group| group.name.is_some()));
        let known: Vec<Circle> = known.collect::<Option<_>>().ok_or(HomeError::NoSuchCircle)?;
        let is_besides = |person: &&Uuid| !known.iter().any(|group| group.people.contains(person));
        Ok(Parts { groups: groups.clone(), people: people.iter().filter(is_besides).copied().collect() })
    }

    fn with_parts(&self, by: Uuid, parts: &Parts) -> Option<Circle> {
        let all = self.all.read();
        let groups = &parts.groups;
        // Whoever waits in one would see later what is for the others only.
        let is_it = |circle: &&Circle| match (all.parts.get(&circle.id), groups.len()) {
            _ if all.waits.contains_key(&circle.id) && circle.name.is_none() => false,
            // Who is in it now can be the same without the group.
            (Some(of_groups), _) => of_groups == parts,
            (None, 0) => circle.name.is_none() && circle.people.iter().eq(&parts.people),
            (None, 1) => parts.people.is_empty() && groups.contains(&circle.id),
            (None, _) => false,
        };
        let there = all.there.iter().find(is_it)?;
        Some(all.as_known_to(by, there))
    }

    /// A circle that keeps its things when other people come in. Unless `starts_chat`, the app of whoever makes it hears
    /// that it needs a chat. If they start it themselves, those who are in it with them can all be from other homes.
    pub async fn add(
        &self,
        by: Uuid,
        name: &str,
        people: impl IntoIterator<Item = Uuid>,
        starts_chat: bool,
    ) -> Result<Circle> {
        let name = self.free_name(by, name, None)?;
        let people = match starts_chat {
            true => people.into_iter().chain([by]).collect::<BTreeSet<_>>().into_iter().collect(),
            false => chosen(by, people)?,
        };
        let _turn = self.turn.lock().await;
        self.make(by, Some(name), people, Some(by).filter(|_| !starts_chat), BTreeSet::new()).await
    }

    /// Whoever comes in can see everything that is in it already, and whoever goes out nothing any more. Everybody in the
    /// circle may do this, and nobody else. Those who wait go on waiting, unless they are among the people now.
    pub async fn change(
        &self,
        by: Uuid,
        id: Uuid,
        name: &str,
        people: impl IntoIterator<Item = Uuid>,
    ) -> Result<Circle> {
        let name = self.free_name(by, name, Some(id))?;
        let people: BTreeSet<Uuid> = people.into_iter().collect();
        if people.is_empty() {
            return Err(HomeError::Circle("Select at least one person".into()));
        }
        let _turn = self.turn.lock().await;
        let before = self.for_person(id, by).ok_or(HomeError::NoSuchCircle)?;
        let people = people.into_iter().collect();
        let changed = later_than(before.changed);
        // Whoever gives a name to people that were only chosen for something makes a group of them, which says itself who is
        // in it.
        let circle = Circle {
            name: Some(name),
            people,
            changed,
            changed_by: Some(by),
            groups: Vec::new(),
            besides: Vec::new(),
            can_grow: false,
            ..before
        };
        let mut tx = self.pool.begin().await?;
        let change = sqlx::query("update circles set name = $2, changed_at = $3, changed_by = $4 where id = $1");
        change.bind(id).bind(&circle.name).bind(changed.to_sqlx()).bind(by).execute(&mut *tx).await?;
        sqlx::query("delete from circle_groups where circle_id = $1").bind(id).execute(&mut *tx).await?;
        put_people(&mut tx, &circle).await?;
        tx.commit().await?;
        self.now(|all| {
            all.parts.remove(&id);
            if let Some(waits) = all.waits.get_mut(&id) {
                waits.retain(|person, _| !circle.people.contains(person));
            }
            all.waits.retain(|_, waits| !waits.is_empty());
            all.there.retain(|one| one.id != id);
            all.there.push(circle);
        });
        // Whoever left it still hears how it is now.
        self.for_person(id, by).or_else(|| self.get(id)).ok_or(HomeError::NoSuchCircle)
    }

    /// This person cannot sign in to this account any more, and is in no circle until they can or somebody
    /// [vouches](Self::vouch) for another one. Those that they wait for already stay as they are.
    pub async fn account_removed(&self, person: Uuid, account: Uuid) -> Result<()> {
        self.has_to_wait(person, account, None).await
    }

    /// This person gets an account, the first one or another. An administrator can invite anybody, and people without an
    /// account can be in circles too. So this person waits in all of them, except for those of whoever invited them, who
    /// sees what is in there anyway. Comes before the account is there.
    pub async fn account_added(&self, person: Uuid, invited_by: Option<Uuid>) -> Result<()> {
        self.has_to_wait(person, GONE, invited_by).await
    }

    async fn has_to_wait(&self, person: Uuid, account: Uuid, not_with: Option<Uuid>) -> Result<()> {
        let _turn = self.turn.lock().await;
        let is_with = |circle: &Circle| not_with.is_some_and(|other| circle.people.contains(&other));
        let stays: Vec<Uuid> = {
            let all = self.all.read();
            let every = all.there.iter().chain(all.deleted.iter().map(|gone| &gone.circle));
            every.filter(|circle| is_with(circle)).map(|circle| circle.id).collect()
        };
        let wait = "update circle_people set waits_for = $2
            where person_id = $1 and waits_for is null and circle_id <> all($3) returning circle_id";
        let wait = sqlx::query_scalar(wait).bind(person).bind(account).bind(&stays);
        let out: Vec<Uuid> = wait.fetch_all(&self.pool).await?;
        self.now_changed(&out, |all| {
            for id in &out {
                all.waits.entry(*id).or_default().insert(person, account);
                if let Some(parts) = all.parts.get_mut(id) {
                    parts.people.remove(&person);
                }
            }
            let All { there, deleted, .. } = &mut *all;
            for circle in there.iter_mut().chain(deleted.iter_mut().map(|gone| &mut gone.circle)) {
                if out.contains(&circle.id) {
                    circle.people.retain(|one| *one != person);
                }
            }
            all.touch(&out, None);
        })
        .await
    }

    /// This person has the account back that they had before.
    pub async fn account_restored(&self, person: Uuid, account: Uuid) -> Result<()> {
        let _turn = self.turn.lock().await;
        let back =
            "update circle_people set waits_for = null where person_id = $1 and waits_for = $2 returning circle_id";
        let back: Vec<Uuid> = sqlx::query_scalar(back).bind(person).bind(account).fetch_all(&self.pool).await?;
        let change = |all: &mut All| drop(all.let_in(None, |_, one, had| one == person && had == account));
        self.now_changed(&back, change).await
    }

    /// This account is deleted for good. Whatever only those can see who wait for such accounts goes with it.
    pub async fn account_deleted(&self, account: Uuid) -> Result<()> {
        let _turn = self.turn.lock().await;
        let forget = "update circle_people set waits_for = $2 where waits_for = $1";
        sqlx::query(forget).bind(account).bind(GONE).execute(&self.pool).await?;
        let gone = |all: &All, circle: &Circle| {
            let waits = all.waits.get(&circle.id);
            circle.people.is_empty() && waits.is_some_and(|waits| waits.values().all(|had| *had == GONE))
        };
        let now = later_than(Timestamp::MIN);
        let empty: Vec<Uuid> = {
            let mut all = self.all.write();
            for had in all.waits.values_mut().flat_map(BTreeMap::values_mut).filter(|had| **had == account) {
                *had = GONE;
            }
            all.there.iter().filter(|circle| gone(&all, circle)).map(|circle| circle.id).collect()
        };
        sqlx::query("delete from circle_people where circle_id = any($1)").bind(&empty).execute(&self.pool).await?;
        let delete = sqlx::query("update circles set deleted_at = $1, deleted_by = $2 where id = any($3)");
        delete.bind(now.to_sqlx()).bind(GONE).bind(&empty).execute(&self.pool).await?;
        self.now(|all| {
            all.waits.retain(|id, _| !empty.contains(id));
            let gone = all.there.extract_if(.., |circle| empty.contains(&circle.id));
            all.deleted.extend(gone.map(|circle| DeletedCircle { circle, deleted: now, by: GONE }));
        });
        Ok(())
    }

    /// `by` says that the account that this person has now is theirs. They are in all circles again that both have in
    /// common. Nothing else lets them in with another account. Returns whether they waited.
    pub async fn vouch(&self, by: Uuid, person: Uuid) -> Result<bool> {
        let _turn = self.turn.lock().await;
        let common: Vec<Uuid> = {
            let all = self.all.read();
            let common = all.there.iter().filter(|circle| circle.people.contains(&by));
            let waits = |circle: &&Circle| all.waits.get(&circle.id).is_some_and(|waits| waits.contains_key(&person));
            common.filter(waits).map(|circle| circle.id).collect()
        };
        let back = "update circle_people set waits_for = null where person_id = $1 and circle_id = any($2)";
        sqlx::query(back).bind(person).bind(&common).execute(&self.pool).await?;
        let change = |all: &mut All| drop(all.let_in(Some(by), |id, one, _| one == person && common.contains(&id)));
        self.now_changed(&common, change).await?;
        Ok(!common.is_empty())
    }

    /// Changes who is in some circles, and writes down when that was.
    async fn now_changed(&self, ids: &[Uuid], change: impl FnOnce(&mut All)) -> Result<()> {
        if ids.is_empty() {
            return Ok(());
        }
        self.now(change);
        for circle in self.look(|circle| ids.contains(&circle.id)) {
            let changed = sqlx::query("update circles set changed_at = $2, changed_by = $3 where id = $1");
            let changed = changed.bind(circle.id).bind(circle.changed.to_sqlx()).bind(circle.changed_by);
            changed.execute(&self.pool).await?;
        }
        Ok(())
    }

    /// Hides it from everybody, with all that is in it. Whoever is in it may do this, as they may change it.
    pub async fn delete(&self, by: Uuid, id: Uuid) -> Result<DeletedCircle> {
        let _turn = self.turn.lock().await;
        let circle = self.for_person(id, by).ok_or(HomeError::NoSuchCircle)?;
        if circle.name.is_none() {
            return Err(HomeError::Circle("Only groups with a name can be deleted".into()));
        }
        let gone = DeletedCircle { circle, deleted: later_than(Timestamp::MIN), by };
        let delete = sqlx::query("update circles set deleted_at = $2, deleted_by = $3 where id = $1");
        delete.bind(id).bind(gone.deleted.to_sqlx()).bind(by).execute(&self.pool).await?;
        self.now(|all| {
            all.there.retain(|circle| circle.id != id);
            all.deleted.push(gone.clone());
        });
        Ok(gone)
    }

    /// Those that this person was in and can bring back, the one that was deleted last first.
    pub fn deleted_of(&self, person: Uuid) -> Vec<DeletedCircle> {
        let mut gone = self.look_deleted(|gone| gone.circle.people.contains(&person));
        gone.sort_by_key(|gone| std::cmp::Reverse(gone.deleted));
        gone
    }

    /// Brings a deleted one back, with everything that was in it.
    pub async fn restore(&self, by: Uuid, id: Uuid) -> Result<Circle> {
        let _turn = self.turn.lock().await;
        let is_it = |gone: &DeletedCircle| gone.circle.id == id && gone.circle.people.contains(&by);
        let gone = self.look_deleted(is_it).pop().filter(|_| !self.expired(Timestamp::now()).contains(&id));
        let circle = gone.ok_or(HomeError::NoSuchCircle)?.circle;
        self.free_name(by, circle.name.as_deref().unwrap_or_default(), Some(id))?;
        let restore = sqlx::query("update circles set deleted_at = null, deleted_by = null where id = $1");
        restore.bind(id).execute(&self.pool).await?;
        self.now(|all| {
            all.deleted.retain(|gone| gone.circle.id != id);
            all.there.push(circle.clone());
        });
        Ok(circle)
    }

    /// Those that nobody can bring back any more, because it is too late or nobody is in them. Whatever is in them can be
    /// deleted, and [`remove`](Self::remove) has to follow then.
    pub fn expired(&self, now: Timestamp) -> Vec<Uuid> {
        let is_expired = |gone: &DeletedCircle| {
            let is_empty = gone.circle.people.is_empty() && gone.circle.waiting.is_empty();
            is_empty || now.duration_since(gone.deleted) >= KEEP_DELETED_CIRCLES
        };
        self.look_deleted(is_expired).into_iter().map(|gone| gone.circle.id).collect()
    }

    /// Takes somebody out of every circle, because they are gone. Those that nobody is left in are
    /// [`expired`](Self::expired) from then on.
    pub async fn forget(&self, person: Uuid) -> Result<()> {
        let _turn = self.turn.lock().await;
        let now = later_than(Timestamp::MIN);
        let take_out = |all: &mut All| {
            let All { there, deleted, parts, waits } = &mut *all;
            for circle in there.iter_mut().chain(deleted.iter_mut().map(|gone| &mut gone.circle)) {
                circle.people.retain(|one| *one != person);
            }
            for parts in parts.values_mut() {
                parts.people.remove(&person);
            }
            for waits in waits.values_mut() {
                waits.remove(&person);
            }
            waits.retain(|_, waits| !waits.is_empty());
            all.count();
            let is_empty = |circle: &mut Circle| circle.people.is_empty() && circle.waiting.is_empty();
            let empty = all.there.extract_if(.., is_empty);
            all.deleted.extend(empty.map(|circle| DeletedCircle { circle, deleted: now, by: person }));
        };
        let mut then = self.all.read().clone();
        take_out(&mut then);
        let empty = then.deleted.iter().filter(|gone| gone.deleted == now).map(|gone| gone.circle.id);
        let empty: Vec<Uuid> = empty.collect();
        let mut tx = self.pool.begin().await?;
        sqlx::query("delete from circle_people where person_id = $1").bind(person).execute(&mut *tx).await?;
        let delete = sqlx::query("update circles set deleted_at = $1, deleted_by = $2 where id = any($3)");
        delete.bind(now.to_sqlx()).bind(person).bind(&empty).execute(&mut *tx).await?;
        tx.commit().await?;
        self.now(take_out);
        Ok(())
    }

    /// Deletes the circle for good, but not what is in it. What a group had together with others stays theirs: whoever was
    /// in the group takes its place there.
    pub async fn remove(&self, id: Uuid) -> Result<()> {
        let _turn = self.turn.lock().await;
        let with_others: Vec<Uuid> = {
            let all = self.all.read();
            all.parts.iter().filter(|(_, parts)| parts.groups.contains(&id)).map(|(id, _)| *id).collect()
        };
        let mut tx = self.pool.begin().await?;
        sqlx::query(
            "insert into circle_people (circle_id, person_id, waits_for)
             select circle, person_id, waits_for from unnest($1::uuid[]) as circle, circle_people where circle_id = $2
             on conflict do nothing",
        )
        .bind(&with_others)
        .bind(id)
        .execute(&mut *tx)
        .await?;
        sqlx::query("delete from circle_groups where group_id = $1").bind(id).execute(&mut *tx).await?;
        sqlx::query("delete from circles where id = $1").bind(id).execute(&mut *tx).await?;
        tx.commit().await?;
        self.now(|all| {
            let people = all.people_in(id).to_vec();
            let waits = all.waits.remove(&id).unwrap_or_default();
            for of_others in &with_others {
                if let Some(parts) = all.parts.get_mut(of_others) {
                    parts.groups.remove(&id);
                    parts.people.extend(&people);
                }
                for (person, had) in &waits {
                    all.waits.entry(*of_others).or_default().entry(*person).or_insert(*had);
                }
            }
            all.parts.retain(|one, parts| *one != id && !parts.groups.is_empty());
            all.there.retain(|circle| circle.id != id);
            all.deleted.retain(|gone| gone.circle.id != id);
        });
        Ok(())
    }

    async fn make(
        &self,
        by: Uuid,
        name: Option<String>,
        people: Vec<Uuid>,
        chat_by: Option<Uuid>,
        groups: BTreeSet<Uuid>,
    ) -> Result<Circle> {
        let (id, changed) = (Uuid::now_v7(), later_than(Timestamp::MIN));
        let circle = Circle { id, name, changed, changed_by: Some(by), chat_by, ..Circle::of(people) };
        let mut tx = self.pool.begin().await?;
        sqlx::query("insert into circles (id, name, changed_at, changed_by, chat_by) values ($1, $2, $3, $4, $5)")
            .bind(id)
            .bind(&circle.name)
            .bind(changed.to_sqlx())
            .bind(by)
            .bind(chat_by)
            .execute(&mut *tx)
            .await?;
        put_people(&mut tx, &circle).await?;
        sqlx::query("insert into circle_groups (circle_id, group_id) select $1, unnest($2::uuid[])")
            .bind(id)
            .bind(groups.iter().copied().collect::<Vec<_>>())
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        self.now(|all| {
            if !groups.is_empty() {
                all.parts.insert(id, Parts { groups, people: circle.people.iter().copied().collect() });
            }
            all.there.push(circle);
        });
        self.for_person(id, by).ok_or(HomeError::NoSuchCircle)
    }

    /// Two circles of the same person must not have the same name, or nobody knows which one is meant.
    fn free_name(&self, by: Uuid, name: &str, except: Option<Uuid>) -> Result<String> {
        let name = clean_name(name).map_err(|error| HomeError::Circle(format!("The name {error}")))?;
        let is_same = |circle: &Circle| {
            Some(circle.id) != except && circle.name.as_ref().is_some_and(|n| n.to_lowercase() == name.to_lowercase())
        };
        // Only what they can see themselves. Otherwise this would tell them about the others.
        if self.of(by).iter().any(is_same) {
            return Err(HomeError::Circle("You already have a group with this name".into()));
        }
        Ok(name)
    }

    /// First what everybody may see, and then the news for those whom it is about.
    fn now(&self, change: impl FnOnce(&mut All)) {
        let (before, now) = {
            let mut all = self.all.write();
            let before = all.there.clone();
            change(&mut all);
            all.count();
            (before, all.there.clone())
        };
        for circle in &now {
            if !before.contains(circle) {
                self.live.set_circle(circle.id, circle.people.iter().copied());
            }
        }
        for gone in before.iter().filter(|circle| now.iter().all(|one| one.id != circle.id)) {
            self.live.set_circle(gone.id, []);
        }
    }
}

/// Now, as exactly as the database can say it, and later than another time whatever the clock says.
fn later_than(before: Timestamp) -> Timestamp {
    let now = Timestamp::from_microsecond(Timestamp::now().as_microsecond()).unwrap_or(before);
    now.max(before.saturating_add(SignedDuration::from_micros(1)).unwrap_or(before))
}

/// Whoever makes a circle is in it. Otherwise they would lose what they put in.
fn chosen(by: Uuid, people: impl IntoIterator<Item = Uuid>) -> Result<Vec<Uuid>> {
    let people: BTreeSet<Uuid> = people.into_iter().chain([by]).collect();
    if people.len() < 2 {
        return Err(HomeError::Circle("Select at least one other person".into()));
    }
    Ok(people.into_iter().collect())
}

async fn put_people(tx: &mut PgConnection, circle: &Circle) -> Result<()> {
    // Those who wait stay there.
    sqlx::query("delete from circle_people where circle_id = $1 and (waits_for is null or person_id = any($2))")
        .bind(circle.id)
        .bind(&circle.people)
        .execute(&mut *tx)
        .await?;
    sqlx::query("insert into circle_people (circle_id, person_id) select $1, unnest($2::uuid[])")
        .bind(circle.id)
        .bind(&circle.people)
        .execute(tx)
        .await?;
    Ok(())
}
