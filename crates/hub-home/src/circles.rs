use std::{
    collections::BTreeSet,
    sync::{Arc, PoisonError, RwLock},
};

use hub_live::Live;
use hub_protocol::{Circle, DeletedCircle, KEEP_DELETED_CIRCLES, clean_name};
use jiff::{SignedDuration, Timestamp};
use jiff_sqlx::ToSqlx;
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

use crate::{HomeError, Result};

/// Some of the people at home, who share things that the others do not know of: a present, the parents' papers, or what
/// two of them plan. Cheap to clone.
///
/// Each circle has a private database of its own, like a person does, and its id takes the place of the account's. So
/// everything that can be private can also be in a circle, and whoever is not in it cannot tell that it exists.
///
/// Circles name people and not accounts. Who is in them is kept in memory, because every request asks.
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

#[derive(Default)]
struct All {
    there: Vec<Circle>,
    deleted: Vec<DeletedCircle>,
}

type Time = jiff_sqlx::Timestamp;
type Row = (Uuid, Option<String>, Time, Option<Uuid>, Option<Uuid>, Option<Time>, Option<Uuid>, Vec<Uuid>);

impl Circles {
    pub async fn open(pool: PgPool, live: Live) -> Result<Self> {
        sqlx::migrate!("./circles").run(&pool).await?;
        let rows: Vec<Row> = sqlx::query_as(
            "select id, name, changed_at, changed_by, chat_by, deleted_at, deleted_by,
                    array(select person_id from circle_people where circle_id = id order by person_id)
             from circles order by created_at, id",
        )
        .fetch_all(&pool)
        .await?;
        let mut all = All::default();
        for (id, name, changed, changed_by, chat_by, deleted, by, people) in rows {
            let circle = Circle { id, name, people, changed: changed.to_jiff(), changed_by, chat_by };
            match deleted.zip(by) {
                Some((deleted, by)) => all.deleted.push(DeletedCircle { circle, deleted: deleted.to_jiff(), by }),
                None => all.there.push(circle),
            }
        }
        for circle in &all.there {
            live.set_circle(circle.id, circle.people.iter().copied());
        }
        Ok(Self { pool, all: Arc::new(RwLock::new(all)), live, turn: Arc::default() })
    }

    /// Those that this person is in, the ones with a name first. Nobody hears of any others.
    pub fn of(&self, person: Uuid) -> Vec<Circle> {
        let mut circles = self.look(|circle| circle.people.contains(&person));
        circles.sort_by_key(|circle| (circle.name.is_none(), circle.name.as_ref().map(|name| name.to_lowercase())));
        circles
    }

    /// `None` as well if this person is not in it.
    pub fn for_person(&self, id: Uuid, person: Uuid) -> Option<Circle> {
        self.look(|circle| circle.id == id && circle.people.contains(&person)).pop()
    }

    /// Whether an id is that of a circle, and not of an account or a chat.
    pub fn is_there(&self, id: Uuid) -> bool {
        self.get(id).is_some()
    }

    /// For parts of the hub that work for all who are in it. Whoever asks for a person uses
    /// [`for_person`](Self::for_person).
    pub fn get(&self, id: Uuid) -> Option<Circle> {
        self.look(|circle| circle.id == id).pop()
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
        let all = self.all.read().unwrap_or_else(PoisonError::into_inner);
        all.there.iter().filter(|circle| is_wanted(circle)).cloned().collect()
    }

    fn look_deleted(&self, is_wanted: impl Fn(&DeletedCircle) -> bool) -> Vec<DeletedCircle> {
        let all = self.all.read().unwrap_or_else(PoisonError::into_inner);
        all.deleted.iter().filter(|gone| is_wanted(gone)).cloned().collect()
    }

    /// The circle without a name that has exactly these people in it. It is made if it is not there yet.
    pub async fn with(&self, by: Uuid, people: impl IntoIterator<Item = Uuid>) -> Result<Circle> {
        let people = chosen(by, people)?;
        let _turn = self.turn.lock().await;
        if let Some(there) = self.look(|circle| circle.name.is_none() && circle.people == people).pop() {
            return Ok(there);
        }
        self.make(by, None, people, None).await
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
        self.make(by, Some(name), people, Some(by).filter(|_| !starts_chat)).await
    }

    /// Whoever comes in can see everything that is in it already, and whoever goes out nothing any more. Everybody in the
    /// circle may do this, and nobody else.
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
        let circle = Circle { name: Some(name), people, changed, changed_by: Some(by), ..before };
        let mut tx = self.pool.begin().await?;
        let change = sqlx::query("update circles set name = $2, changed_at = $3, changed_by = $4 where id = $1");
        change.bind(id).bind(&circle.name).bind(changed.to_sqlx()).bind(by).execute(&mut *tx).await?;
        put_people(&mut tx, &circle).await?;
        tx.commit().await?;
        self.now(circle.clone());
        Ok(circle)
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
        {
            let mut all = self.all.write().unwrap_or_else(PoisonError::into_inner);
            all.there.retain(|circle| circle.id != id);
            all.deleted.push(gone.clone());
        }
        self.live.set_circle(id, []);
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
        self.all.write().unwrap_or_else(PoisonError::into_inner).deleted.retain(|gone| gone.circle.id != id);
        self.now(circle.clone());
        Ok(circle)
    }

    /// Those that nobody can bring back any more, because it is too late or nobody is in them. Whatever is in them can be
    /// deleted, and [`remove`](Self::remove) has to follow then.
    pub fn expired(&self, now: Timestamp) -> Vec<Uuid> {
        let is_expired = |gone: &DeletedCircle| {
            gone.circle.people.is_empty() || now.duration_since(gone.deleted) >= KEEP_DELETED_CIRCLES
        };
        self.look_deleted(is_expired).into_iter().map(|gone| gone.circle.id).collect()
    }

    /// Takes somebody out of every circle, because they are gone. Those that nobody is left in are
    /// [`expired`](Self::expired) from then on.
    pub async fn forget(&self, person: Uuid) -> Result<()> {
        let _turn = self.turn.lock().await;
        let now = later_than(Timestamp::MIN);
        let mut tx = self.pool.begin().await?;
        sqlx::query("delete from circle_people where person_id = $1").bind(person).execute(&mut *tx).await?;
        sqlx::query(
            "update circles set deleted_at = $1, deleted_by = $2
             where deleted_at is null and not exists (select from circle_people where circle_id = id)",
        )
        .bind(now.to_sqlx())
        .bind(person)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        let theirs = self.of(person);
        {
            let mut all = self.all.write().unwrap_or_else(PoisonError::into_inner);
            let All { there, deleted } = &mut *all;
            for circle in there.iter_mut().chain(deleted.iter_mut().map(|gone| &mut gone.circle)) {
                circle.people.retain(|one| *one != person);
            }
            let empty = there.extract_if(.., |circle| circle.people.is_empty());
            deleted.extend(empty.map(|circle| DeletedCircle { circle, deleted: now, by: person }));
        }
        for Circle { id, mut people, .. } in theirs {
            people.retain(|one| *one != person);
            self.live.set_circle(id, people);
        }
        Ok(())
    }

    /// Deletes the circle for good, but not what is in it.
    pub async fn remove(&self, id: Uuid) -> Result<()> {
        let _turn = self.turn.lock().await;
        sqlx::query("delete from circles where id = $1").bind(id).execute(&self.pool).await?;
        {
            let mut all = self.all.write().unwrap_or_else(PoisonError::into_inner);
            all.there.retain(|circle| circle.id != id);
            all.deleted.retain(|gone| gone.circle.id != id);
        }
        self.live.set_circle(id, []);
        Ok(())
    }

    async fn make(&self, by: Uuid, name: Option<String>, people: Vec<Uuid>, chat_by: Option<Uuid>) -> Result<Circle> {
        let (id, changed) = (Uuid::now_v7(), later_than(Timestamp::MIN));
        let circle = Circle { id, name, people, changed, changed_by: Some(by), chat_by };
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
        tx.commit().await?;
        self.now(circle.clone());
        Ok(circle)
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

    /// First what everybody may see, and then the news about it.
    fn now(&self, circle: Circle) {
        {
            let mut all = self.all.write().unwrap_or_else(PoisonError::into_inner);
            match all.there.iter_mut().find(|one| one.id == circle.id) {
                Some(there) => *there = circle.clone(),
                None => all.there.push(circle.clone()),
            }
        }
        self.live.set_circle(circle.id, circle.people);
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
    sqlx::query("delete from circle_people where circle_id = $1").bind(circle.id).execute(&mut *tx).await?;
    sqlx::query("insert into circle_people (circle_id, person_id) select $1, unnest($2::uuid[])")
        .bind(circle.id)
        .bind(&circle.people)
        .execute(tx)
        .await?;
    Ok(())
}
