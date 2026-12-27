//! What somebody has to do, wherever the hub found it: in an email, in a chat, in a letter. All of it goes on the lists of
//! the page To-do. So there is one place that has everything, reminds people of it and lets them sort it, and each part of
//! the hub that found something shows how it is now.
//!
//! What a part finds is only for the person who has to do it, so it goes into their private database. The part chooses the
//! id of the task and keeps it. It [`find`](ToDos::find)s the task as often as it likes, because that changes nothing that
//! the person has decided: what they have renamed or moved to another day stays that way, and what they have removed never
//! comes back. With [`look`](ToDos::look) it learns how its tasks are, and [`News`] says when it is time for that.
//!
//! The lists belong to people and their assistant, who can change them in any way. If they are not there any more, or look
//! different, nothing is lost: the part that found something still shows it itself.
//!
//! People can add tasks because of something as well, such as a letter or a photo, and choose the list themselves. They
//! [`add`](ToDos::add) it, and then everything that came of a thing is [there](ToDos::of) as well.
//!
//! Where a task came from is in a table of its own, which stays private when a list is shown to others.

mod news;
mod routes;
mod store;

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use hub_dates::task::words_to_buy;
use hub_home::{Asking, Home, HomeError, PrivateHomes};
use hub_live::Live;
pub use hub_protocol::to_dos::Task;
use hub_protocol::{
    Audience,
    notices::{Thing, ThingKind},
    to_dos::{ListKind, Listed, NewList, NewTask, TaskList},
};
use jiff::civil::Date;
use parking_lot::{Mutex, MutexGuard};
use uuid::Uuid;

pub use news::News;
pub use routes::router;
use store::{Origin, Store};

#[derive(Debug, thiserror::Error)]
pub enum ToDoError {
    #[error("There is no such list or task")]
    NotFound,
    #[error("{0}")]
    Invalid(&'static str),
    #[error(transparent)]
    Home(#[from] HomeError),
    #[error("the database failed")]
    Database(#[from] sqlx::Error),
}

impl ToDoError {
    /// Whether there is no table with tasks, or one that looks different, because the assistant has made it its own.
    fn is_missing(&self) -> bool {
        const NO_TABLE: &str = "42P01";
        const NO_COLUMN: &str = "42703";
        let (Self::Database(error) | Self::Home(HomeError::Database(error))) = self else { return false };
        let code = error.as_database_error().and_then(|error| error.code());
        code.is_some_and(|code| [NO_TABLE, NO_COLUMN].contains(&&*code))
    }
}

pub type Result<T, E = ToDoError> = std::result::Result<T, E>;

/// Something to do that a part of the hub has found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// Always the same for the same task.
    pub id: Uuid,
    pub source: Thing,
    /// What the person knows the source by, such as who sent the email.
    pub title: String,
    pub name: String,
    pub due: Option<Date>,
}

impl Found {
    fn origin(&self) -> Origin<'_> {
        Origin { thing: &self.source, title: &self.title, found: Some(&self.name), due: self.due }
    }

    fn task(&self) -> NewTask {
        NewTask { name: self.name.clone(), due: self.due, ..NewTask::default() }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    There(Task),
    /// Somebody took it off the list.
    Removed,
    /// Somebody said that it was nothing to do.
    Wrong,
}

impl State {
    pub fn task(&self) -> Option<&Task> {
        match self {
            Self::There(task) => Some(task),
            Self::Removed | Self::Wrong => None,
        }
    }
}

/// Everything that the hub found for people to do. Cheap to clone.
#[derive(Clone)]
pub struct ToDos {
    family: Home,
    private_homes: PrivateHomes,
    live: Live,
    /// Whose tasks these are and what they came from, for [`News`].
    known: Arc<Mutex<HashMap<Uuid, (Uuid, ThingKind)>>>,
}

/// Puts the tables of this feature into a database. Whoever opens one does this before the AI can use it.
pub async fn furnish(home: Home) -> Result<()> {
    Store::open(home.clone()).await?;
    home.leave_out_of_search(&[("to_do_sources", &["*"])]).await?;
    // Whether the task is there says more than what was written down about it, so there is nothing to undo here.
    Ok(home.leave_out_of_changes(&["to_do_sources"]).await?)
}

impl ToDos {
    pub fn new(family: Home, private_homes: PrivateHomes, live: Live) -> Self {
        Self { family, private_homes, live, known: Arc::default() }
    }

    fn known(&self) -> MutexGuard<'_, HashMap<Uuid, (Uuid, ThingKind)>> {
        self.known.lock()
    }

    async fn own(&self, asking: Asking) -> Result<Store> {
        Store::open(self.private_homes.open(asking.user).await?.home).await
    }

    /// The lists that this person shares with others. One of their own may be among them by now.
    async fn shared(&self, asking: Asking) -> Result<Vec<(Audience, Store)>> {
        let mut all = vec![];
        for (audience, home) in self.private_homes.everywhere(&self.family, asking.user, asking.person).await? {
            if audience != Audience::Private {
                all.push((audience, Store::open(home).await?));
            }
        }
        Ok(all)
    }

    /// Where these tasks are, with how they are.
    async fn places(&self, asking: Asking, own: &Store, ids: &[Uuid]) -> Result<HashMap<Uuid, (Place, Task)>> {
        let mut found: HashMap<Uuid, (Place, Task)> = HashMap::new();
        let take = |found: &mut HashMap<_, _>, tasks: Vec<(Uuid, Task)>, audience, store: &Store| {
            found.extend(tasks.into_iter().map(|(id, task)| (id, (Place { audience, store: store.clone() }, task))));
        };
        take(&mut found, own.tasks(ids).await?, Audience::Private, own);
        let mut left: Vec<Uuid> = ids.iter().filter(|id| !found.contains_key(*id)).copied().collect();
        if left.is_empty() {
            return Ok(found);
        }
        for (audience, store) in self.shared(asking).await? {
            match store.tasks(&left).await {
                Ok(tasks) => take(&mut found, tasks, audience, &store),
                // These people have no lists.
                Err(error) if error.is_missing() => {}
                Err(error) => return Err(error),
            }
            left.retain(|id| !found.contains_key(id));
        }
        Ok(found)
    }

    /// Puts something on the list of this person, or says that it is different now. Returns how the task is after that,
    /// which is up to the person, and `None` if there are no lists to put it on.
    pub async fn find(&self, asking: Asking, found: &Found) -> Result<Option<State>> {
        unless_missing(self.put(asking, found).await)
    }

    async fn put(&self, asking: Asking, found: &Found) -> Result<State> {
        self.known().insert(found.id, (asking.user, found.source.kind));
        let own = self.own(asking).await?;
        let Some(before) = own.source(found.id).await? else {
            own.add(found.id, &found.task(), Some(&found.origin())).await?;
            return Ok(State::There(Task { name: found.name.clone(), due: found.due, is_done: false }));
        };
        let Some((place, task)) = self.places(asking, &own, &[found.id]).await?.remove(&found.id) else {
            return Ok(before.gone());
        };
        if task.is_done {
            return Ok(State::There(task));
        }
        // What the person has changed counts more than what the hub makes of it.
        let is_as_found = before.name.as_ref() == Some(&task.name);
        let is_on_its_day = before.due == task.due;
        let new = Task {
            name: if is_as_found { found.name.clone() } else { task.name.clone() },
            due: if is_on_its_day { found.due } else { task.due },
            is_done: false,
        };
        if new != task {
            place.store.change(found.id, &new).await?;
        }
        own.found_again(found.id, &found.origin()).await?;
        Ok(State::There(new))
    }

    /// How everything is that this person has to do because of things of this kind. `None` if there are no lists.
    pub async fn look(&self, asking: Asking, kind: ThingKind) -> Result<Option<HashMap<Uuid, State>>> {
        unless_missing(self.look_at(asking, kind).await)
    }

    async fn look_at(&self, asking: Asking, kind: ThingKind) -> Result<HashMap<Uuid, State>> {
        let own = self.own(asking).await?;
        let sources = own.sources(kind).await?;
        let ids: Vec<Uuid> = sources.iter().map(|source| source.id).collect();
        self.known().extend(ids.iter().map(|id| (*id, (asking.user, kind))));
        let mut places = self.places(asking, &own, &ids).await?;
        let states = sources.into_iter().map(|source| {
            let state = places.remove(&source.id).map_or_else(|| source.gone(), |(_, task)| State::There(task));
            (source.id, state)
        });
        Ok(states.collect())
    }

    /// Marks a task as done, or not any more. Returns whether it is on any list that this person sees.
    pub async fn tick(&self, asking: Asking, id: Uuid, is_done: bool) -> Result<bool> {
        let done = async {
            let own = self.own(asking).await?;
            let Some((place, task)) = self.places(asking, &own, &[id]).await?.remove(&id) else { return Ok(false) };
            if task.is_done != is_done {
                // On a private list there is nobody else who could have done it.
                let by = (place.audience != Audience::Private).then_some(asking.person);
                place.store.tick(id, is_done, by).await?;
            }
            Ok(true)
        };
        unless_missing(done.await).map(Option::unwrap_or_default)
    }

    /// Takes a task off the list, because there is nothing to do. With `is_wrong` there never was, and the hub learns from
    /// that.
    pub async fn remove(&self, asking: Asking, id: Uuid, is_wrong: bool) -> Result<()> {
        let done = async {
            let own = self.own(asking).await?;
            if let Some((place, _)) = self.places(asking, &own, &[id]).await?.remove(&id) {
                place.store.remove(&[id]).await?;
            }
            own.judge(id, is_wrong).await
        };
        unless_missing(done.await).map(Option::unwrap_or_default)
    }

    /// Puts a task back that [`remove`](Self::remove) has taken off the list.
    pub async fn bring_back(&self, asking: Asking, found: &Found) -> Result<Option<State>> {
        let done = async {
            let own = self.own(asking).await?;
            if self.places(asking, &own, &[found.id]).await?.is_empty() {
                own.forget(&[found.id]).await?;
            }
            self.put(asking, found).await
        };
        unless_missing(done.await)
    }

    /// A person says that what the hub found is nothing to do, or that it is after all.
    pub async fn judge(&self, asking: Asking, id: Uuid, is_wrong: bool) -> Result<()> {
        let found = self.own(asking).await?.found(id).await?.ok_or(ToDoError::NotFound)?;
        if is_wrong {
            return self.remove(asking, id, true).await;
        }
        self.bring_back(asking, &found).await.map(drop)
    }

    /// The person has thrown away the reason for these tasks, such as an email that is in the trash. What is done already
    /// stays, and so does what they have made more of than the hub had found, such as something that repeats.
    pub async fn withdraw(&self, asking: Asking, ids: &[Uuid]) -> Result<()> {
        let done = async { self.own(asking).await?.withdraw(ids, false).await };
        unless_missing(done.await).map(Option::unwrap_or_default)
    }

    /// Nobody can open the source of these tasks any more, and it was not the person who threw it away. What they have
    /// changed is theirs and stays.
    pub async fn lose(&self, asking: Asking, ids: &[Uuid]) -> Result<()> {
        let done = async {
            let own = self.own(asking).await?;
            own.withdraw(ids, true).await?;
            own.forget(ids).await
        };
        self.known().retain(|id, _| !ids.contains(id));
        unless_missing(done.await).map(Option::unwrap_or_default)
    }

    /// What this person said was nothing to do, the newest first, for whoever looks for more.
    pub async fn mistakes(&self, asking: Asking) -> Result<Vec<String>> {
        let done = async { self.own(asking).await?.mistakes().await };
        unless_missing(done.await).map(Option::unwrap_or_default)
    }

    /// The lists for whatever comes up, their own ones first. A packing list is about one trip, so it is not among them.
    pub async fn lists(&self, asking: Asking) -> Result<Vec<TaskList>> {
        let mut lists = self.every_list(asking).await?;
        lists.retain(|list| !list.is_for_packing);
        Ok(lists)
    }

    /// Every list that this person can add to, their own ones first.
    pub async fn every_list(&self, asking: Asking) -> Result<Vec<TaskList>> {
        let mut all = vec![];
        for (audience, store) in self.all(asking).await? {
            let lists = unless_missing(store.lists().await)?.unwrap_or_default().into_iter();
            let list = |store::List { id, name, kind, is_for_packing, page, names, open }| {
                let (words, tasks) = match kind {
                    ListKind::Shopping => (words_to_buy().into_iter().chain(names).collect(), vec![]),
                    ListKind::Tasks => (vec![], names),
                };
                TaskList { id, name, kind, audience, page, words, tasks, open, is_for_packing }
            };
            all.extend(lists.map(list));
        }
        all.sort_by_key(|list| match list.audience {
            Audience::Private => 0,
            Audience::Home => 1,
            Audience::Circle(_) => 2,
        });
        Ok(all)
    }

    async fn all(&self, asking: Asking) -> Result<Vec<(Audience, Store)>> {
        let mut all = vec![(Audience::Private, self.own(asking).await?)];
        all.extend(self.shared(asking).await?);
        Ok(all)
    }

    /// Adds what a person has decided to do. What it is about stays with them, unless everyone who sees the list can open
    /// it too.
    pub async fn add(&self, asking: Asking, new: &NewTask) -> Result<Uuid> {
        if new.name.trim().is_empty() {
            return Err(ToDoError::Invalid("The task needs a name"));
        }
        let all = self.all(asking).await?;
        let mut place = None;
        for (audience, store) in &all {
            let is_here = match new.list {
                None => *audience == Audience::Private,
                Some(list) => unless_missing(store.has_list(list).await)?.unwrap_or_default(),
            };
            if is_here {
                place = Some((*audience, store));
                break;
            }
        }
        let (audience, store) = place.ok_or(ToDoError::NotFound)?;
        let id = Uuid::now_v7();
        let origin = new.source.as_ref();
        let origin = origin
            .map(|source| (source, Origin { thing: &source.thing, title: &source.title, found: None, due: None }));
        let (with_it, own) = match &origin {
            Some((source, origin)) if source.audience == audience => (Some(origin), None),
            Some((_, origin)) if audience == Audience::Private => (Some(origin), None),
            origin => (None, origin.as_ref().map(|(_, origin)| origin)),
        };
        if let Some(origin) = own {
            self.own(asking).await?.note(id, origin).await?;
        }
        store.add(id, &for_list_of(audience, new), with_it).await
    }

    /// Makes a list with everything that is on it from the beginning.
    pub async fn make(&self, asking: Asking, new: &NewList) -> Result<Uuid> {
        if new.name.trim().is_empty() {
            return Err(ToDoError::Invalid("The list needs a name"));
        }
        let all = self.all(asking).await?;
        let (_, store) = all.iter().find(|(audience, _)| *audience == new.audience).ok_or(ToDoError::NotFound)?;
        let mut days = (new.starts, new.ends.or(new.starts));
        if let Some(event) = new.event {
            let mut trip = None;
            for (audience, store) in &all {
                // A list in private can be for a trip of everyone at home.
                let is_near =
                    *audience == new.audience || (*audience, new.audience) == (Audience::Home, Audience::Private);
                if is_near && trip.is_none() {
                    trip = unless_missing(store.trip(event).await)?.flatten();
                }
            }
            let (starts, ends) = trip.ok_or(ToDoError::Invalid("There is no such trip in the calendar"))?;
            days = (Some(starts), Some(ends));
        }
        let tasks = new.tasks.iter().map(|task| for_list_of(new.audience, task));
        let tasks: Vec<_> = tasks.filter(|task| !task.name.is_empty()).collect();
        let list = NewList { tasks, starts: days.0.min(days.1), ends: days.1.max(days.0), ..new.clone() };
        unless_missing(store.make(&list).await)?.ok_or(ToDoError::Invalid("These people have no page To-do"))
    }

    /// What is on any list because of this, for whoever may see that list.
    pub async fn of(&self, asking: Asking, thing: &Thing) -> Result<Vec<Listed>> {
        let all = self.all(asking).await?;
        let mut from = vec![];
        for (_, store) in &all {
            from.extend(store.from(thing).await?);
        }
        that_came(&all, from).await
    }

    /// What is on any list because of anything of this kind, for a page that shows many of them.
    pub async fn of_any(&self, asking: Asking, kind: ThingKind) -> Result<Vec<Listed>> {
        let all = self.all(asking).await?;
        let mut from = vec![];
        for (_, store) in &all {
            from.extend(store.from_any(kind, None).await?);
        }
        that_came(&all, from).await
    }

    /// How these are. Those that are gone are left out.
    pub async fn tasks(&self, asking: Asking, ids: &[Uuid]) -> Result<Vec<Listed>> {
        if ids.is_empty() {
            return Ok(vec![]);
        }
        rows(&self.all(asking).await?, Some(ids)).await
    }

    /// Everything that this person can see on any list. What was done long ago is left out.
    pub async fn everything(&self, asking: Asking) -> Result<Vec<Listed>> {
        rows(&self.all(asking).await?, None).await
    }

    /// Takes back what a person has [added](Self::add), as if it had never been there. Returns whether it still was.
    pub async fn take_back(&self, asking: Asking, id: Uuid) -> Result<bool> {
        let mut was_there = false;
        for (_, store) in self.all(asking).await? {
            was_there |= unless_missing(store.remove(&[id]).await)?.unwrap_or_default();
            store.forget(&[id]).await?;
        }
        Ok(was_there)
    }

    /// Nobody can open this any more, such as a letter that somebody has removed. The tasks stay.
    pub async fn lose_source(&self, asking: Asking, thing: &Thing) -> Result<()> {
        for (_, store) in self.all(asking).await? {
            store.lose(thing).await?;
        }
        Ok(())
    }

    /// Hears of it when tasks change that came from things of this kind.
    pub fn news(&self, kind: ThingKind) -> News {
        News::new(self.live.listen_to_rows(), self.clone(), kind)
    }

    /// Whose tasks of this kind are among these, or anybody's that the hub knows of.
    fn whose(&self, kind: ThingKind, ids: Option<&[Uuid]>) -> HashSet<Uuid> {
        let known = self.known();
        let user = |(user, of): &(Uuid, ThingKind)| (*of == kind).then_some(*user);
        match ids {
            Some(ids) => ids.iter().filter_map(|id| known.get(id)).filter_map(user).collect(),
            None => known.values().filter_map(user).collect(),
        }
    }
}

/// These tasks, with what each came from and whether the hub found it by itself.
async fn that_came(all: &[(Audience, Store)], from: Vec<(Uuid, Thing, bool)>) -> Result<Vec<Listed>> {
    let mut from: HashMap<_, _> = from.into_iter().map(|(id, thing, is_found)| (id, (thing, is_found))).collect();
    let ids: Vec<Uuid> = from.keys().copied().collect();
    let mut listed = rows(all, Some(&ids)).await?;
    for one in &mut listed {
        if let Some((thing, is_found)) = from.remove(&one.id) {
            (one.about, one.is_found) = (Some(thing), is_found);
        }
    }
    Ok(listed)
}

async fn rows(all: &[(Audience, Store)], ids: Option<&[Uuid]>) -> Result<Vec<Listed>> {
    let mut listed = vec![];
    for (audience, store) in all {
        let rows = unless_missing(store.rows(ids).await)?.unwrap_or_default().into_iter();
        let row = |store::Row { id, task, list, who }| Listed {
            id,
            task,
            who,
            list,
            audience: *audience,
            about: None,
            is_found: false,
        };
        listed.extend(rows.map(row));
    }
    listed.sort_by_key(|one| one.task.is_done);
    Ok(listed)
}

struct Place {
    audience: Audience,
    store: Store,
}

/// `None` if the lists are not there, which is no mistake.
/// A private list is for one person anyway, and a group does not know everyone at home.
fn for_list_of(audience: Audience, new: &NewTask) -> NewTask {
    let is_home = audience == Audience::Home;
    let people = if is_home { new.people.clone() } else { vec![] };
    NewTask { name: new.name.trim().into(), who: new.who.filter(|_| is_home), people, ..new.clone() }
}

fn unless_missing<T>(done: Result<T>) -> Result<Option<T>> {
    match done {
        Err(error) if error.is_missing() => Ok(None),
        done => done.map(Some),
    }
}
