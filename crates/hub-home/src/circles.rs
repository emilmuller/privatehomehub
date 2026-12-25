use std::{
    collections::BTreeSet,
    sync::{Arc, PoisonError, RwLock},
};

use hub_live::Live;
use hub_protocol::{Circle, clean_name};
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
#[derive(Clone)]
pub struct Circles {
    pool: PgPool,
    all: Arc<RwLock<Vec<Circle>>>,
    live: Live,
    /// Held while something changes, so that two do not make the same circle.
    turn: Arc<tokio::sync::Mutex<()>>,
}

impl Circles {
    pub async fn open(pool: PgPool, live: Live) -> Result<Self> {
        sqlx::migrate!("./circles").run(&pool).await?;
        let rows: Vec<(Uuid, Option<String>, Vec<Uuid>)> = sqlx::query_as(
            "select id, name, array(select person_id from circle_people where circle_id = id order by person_id)
             from circles order by created_at, id",
        )
        .fetch_all(&pool)
        .await?;
        let all: Vec<Circle> = rows.into_iter().map(|(id, name, people)| Circle { id, name, people }).collect();
        for circle in &all {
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

    fn look(&self, is_wanted: impl Fn(&Circle) -> bool) -> Vec<Circle> {
        let all = self.all.read().unwrap_or_else(PoisonError::into_inner);
        all.iter().filter(|circle| is_wanted(circle)).cloned().collect()
    }

    /// The circle without a name that has exactly these people in it. It is made if it is not there yet.
    pub async fn with(&self, by: Uuid, people: impl IntoIterator<Item = Uuid>) -> Result<Circle> {
        let people = chosen(by, people)?;
        let _turn = self.turn.lock().await;
        if let Some(there) = self.look(|circle| circle.name.is_none() && circle.people == people).pop() {
            return Ok(there);
        }
        self.make(None, people).await
    }

    /// A circle that keeps its things when other people come in.
    pub async fn add(&self, by: Uuid, name: &str, people: impl IntoIterator<Item = Uuid>) -> Result<Circle> {
        let (name, people) = (self.free_name(by, name, None)?, chosen(by, people)?);
        let _turn = self.turn.lock().await;
        self.make(Some(name), people).await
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
        self.for_person(id, by).ok_or(HomeError::NoSuchCircle)?;
        let circle = Circle { id, name: Some(name), people: people.into_iter().collect() };
        let mut tx = self.pool.begin().await?;
        sqlx::query("update circles set name = $2 where id = $1").bind(id).bind(&circle.name).execute(&mut *tx).await?;
        put_people(&mut tx, &circle).await?;
        tx.commit().await?;
        self.now(circle.clone());
        Ok(circle)
    }

    /// Takes somebody out of every circle, because they are gone. Returns the circles that nobody is left in. Whatever is in
    /// those can be deleted, and [`remove`](Self::remove) has to follow then.
    pub async fn forget(&self, person: Uuid) -> Result<Vec<Uuid>> {
        let _turn = self.turn.lock().await;
        sqlx::query("delete from circle_people where person_id = $1").bind(person).execute(&self.pool).await?;
        let mut empty = Vec::new();
        for mut circle in self.of(person) {
            circle.people.retain(|one| *one != person);
            if circle.people.is_empty() {
                empty.push(circle.id);
            }
            self.now(circle);
        }
        Ok(empty)
    }

    /// Deletes the circle, but not what is in it.
    pub async fn remove(&self, id: Uuid) -> Result<()> {
        let _turn = self.turn.lock().await;
        sqlx::query("delete from circles where id = $1").bind(id).execute(&self.pool).await?;
        self.all.write().unwrap_or_else(PoisonError::into_inner).retain(|circle| circle.id != id);
        self.live.set_circle(id, []);
        Ok(())
    }

    async fn make(&self, name: Option<String>, people: Vec<Uuid>) -> Result<Circle> {
        let circle = Circle { id: Uuid::now_v7(), name, people };
        let mut tx = self.pool.begin().await?;
        let new = sqlx::query("insert into circles (id, name) values ($1, $2)").bind(circle.id).bind(&circle.name);
        new.execute(&mut *tx).await?;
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
            match all.iter_mut().find(|one| one.id == circle.id) {
                Some(there) => *there = circle.clone(),
                None => all.push(circle.clone()),
            }
        }
        self.live.set_circle(circle.id, circle.people);
    }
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
