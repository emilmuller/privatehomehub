//! What is good to know about each person: a personal number, an allergy, a shoe size.
//!
//! Each fact is in the database of those who may know it, like everything else that is private: that of the family, that of
//! one person, or that of a group. So PostgreSQL keeps them apart, also from the AI of everyone else, and nobody can tell
//! that there is something they may not see. Nothing in here can be shared with another home.
//!
//! Longer stories about somebody are in the wiki. Facts are for what people look up and copy.

mod routes;

use hub_home::{Asking, Home, HomeError, PrivateHomes, Tables};
use hub_protocol::{Audience, about::Fact};
use jiff::Timestamp;
use jiff_sqlx::Timestamp as SqlTimestamp;
use sqlx::Connection;
use uuid::Uuid;

pub use routes::router;

/// What it is called in `entities`.
const KIND: &str = "fact";

static TABLES: Tables = Tables::new(
    || sqlx::migrate!(),
    "_facts_migrations",
    &[("facts", "id", "uuid"), ("facts", "about", "uuid"), ("facts", "value", "text"), ("facts", "category", "text")],
);

#[derive(Debug, thiserror::Error)]
pub enum FactsError {
    #[error("this fact or person does not exist")]
    NotFound,
    /// Shown to people as it is.
    #[error("{0}")]
    Refused(&'static str),
    #[error(transparent)]
    Home(#[from] HomeError),
    #[error("the database failed")]
    Database(#[from] sqlx::Error),
}

pub type Result<T, E = FactsError> = std::result::Result<T, E>;

/// Cheap to clone.
#[derive(Clone)]
pub struct Facts {
    family: Home,
    private: PrivateHomes,
}

/// Puts the table into a database. Whoever opens one does this before the AI can use it.
pub async fn furnish(home: &Home) -> Result<()> {
    Ok(TABLES.furnish(home).await?)
}

type Row = (Uuid, Uuid, String, String, String);

/// Something that was said or written about a person, for [`Facts::learn`].
#[derive(Debug, Clone)]
pub struct Learned {
    pub about: Uuid,
    pub name: String,
    pub value: String,
    pub category: String,
    /// When it was so. Nobody knows that of every document.
    pub at: Option<Timestamp>,
}

/// What came of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Learnt {
    Added(Uuid),
    /// It said something else before.
    Changed {
        id: Uuid,
        before: String,
    },
    /// Those who may know this can see it already.
    Known,
    /// What is there is from later, or nobody knows which of them is.
    Outdated {
        value: String,
        since: Timestamp,
    },
}

impl Facts {
    pub fn new(family: Home, private: PrivateHomes) -> Self {
        Self { family, private }
    }

    /// Every database that somebody may see, the family's first.
    async fn homes(&self, me: Asking) -> Result<Vec<(Audience, Home)>> {
        let mut all = vec![(Audience::Home, self.family.clone())];
        all.extend(self.private.reach(me.user, me.person).await?.into_iter().map(|(of, own)| (of, own.home)));
        for (_, home) in &all {
            furnish(home).await?;
        }
        Ok(all)
    }

    /// What somebody may know about a person, or about everybody, in the order in which it was added.
    pub async fn about(&self, me: Asking, person: Option<Uuid>) -> Result<Vec<Fact>> {
        let mut all = Vec::new();
        for (audience, home) in self.homes(me).await? {
            all.extend(Self::in_home(&home, audience, person).await?);
        }
        // The ids say when each was made.
        all.sort_by_key(|fact| fact.id);
        Ok(all)
    }

    /// One of them, whoever it is about.
    pub async fn one(&self, me: Asking, id: Uuid) -> Result<Fact> {
        for (audience, home) in self.homes(me).await? {
            let about: Option<Uuid> = sqlx::query_scalar("select about from facts where id = $1")
                .bind(id)
                .fetch_optional(&mut *home.connection().await?)
                .await?
                .flatten();
            if let Some(person) = about {
                let of_them = Self::in_home(&home, audience, Some(person)).await?;
                return of_them.into_iter().find(|fact| fact.id == id).ok_or(FactsError::NotFound);
            }
        }
        Err(FactsError::NotFound)
    }

    async fn in_home(home: &Home, audience: Audience, about: Option<Uuid>) -> Result<Vec<Fact>> {
        let rows: Vec<Row> = sqlx::query_as(
            "select f.id, f.about, e.name, f.value, f.category from facts f join entities e on e.id = f.id
             where f.about = coalesce($1, f.about)",
        )
        .bind(about)
        .fetch_all(&mut *home.connection().await?)
        .await?;
        let fact = |(id, about, name, value, category)| Fact { id, audience, about, name, value, category };
        Ok(rows.into_iter().map(fact).collect())
    }

    /// Adds a fact, or changes the one with this id. It moves to other people this way, too.
    pub async fn save(&self, me: Asking, fact: Fact) -> Result<Fact> {
        let fact = clean(fact)?;
        let person = self.family.person(fact.about).await?.ok_or(FactsError::NotFound)?;
        let homes = self.homes(me).await?;
        let (_, home) = homes.iter().find(|(audience, _)| *audience == fact.audience).ok_or(FactsError::NotFound)?;
        if fact.audience != Audience::Home {
            // It has to know who this is about.
            home.ensure_person(person.id, &person.name).await?;
        }
        write(home, &fact).await?;
        // In this order, so that it is there twice instead of nowhere if something goes wrong in between.
        for (_, other) in homes.iter().filter(|(audience, _)| *audience != fact.audience) {
            remove(other, fact.id).await?;
        }
        Ok(fact)
    }

    pub async fn remove(&self, me: Asking, id: Uuid) -> Result<()> {
        for (_, home) in self.homes(me).await? {
            if remove(&home, id).await? {
                return Ok(());
            }
        }
        Err(FactsError::NotFound)
    }
}

/// Adds what the AI has learned from people and documents to one of the databases. What was true later stays, whoever
/// wrote it.
pub async fn learn(family: &Home, home: &Home, learned: Learned) -> Result<Learnt> {
    let new = clean(Fact {
        id: Uuid::now_v7(),
        audience: Audience::Home,
        about: learned.about,
        name: learned.name,
        value: learned.value,
        category: learned.category,
    })?;
    let person = family.person(new.about).await?.ok_or(FactsError::NotFound)?;
    furnish(family).await?;
    furnish(home).await?;
    if called(family, &new).await?.is_some_and(|(there, _)| there.value == new.value) {
        return Ok(Learnt::Known);
    }
    let Some((there, since)) = called(home, &new).await? else {
        home.ensure_person(person.id, &person.name).await?;
        write(home, &new).await?;
        return Ok(Learnt::Added(new.id));
    };
    if there.value == new.value {
        return Ok(Learnt::Known);
    }
    if learned.at.is_none_or(|at| at <= since) {
        return Ok(Learnt::Outdated { value: there.value, since });
    }
    let category = if there.category.is_empty() { new.category } else { there.category };
    write(home, &Fact { id: there.id, name: there.name, category, ..new }).await?;
    Ok(Learnt::Changed { id: there.id, before: there.value })
}

/// The latest one with this name about the same person, and since when it is like that.
async fn called(home: &Home, fact: &Fact) -> Result<Option<(Fact, Timestamp)>> {
    let row: Option<(Uuid, String, String, String, SqlTimestamp)> = sqlx::query_as(
        "select f.id, e.name, f.value, f.category, e.updated_at from facts f join entities e on e.id = f.id
         where f.about = $1 and lower(e.name) = lower($2) order by e.updated_at desc limit 1",
    )
    .bind(fact.about)
    .bind(&fact.name)
    .fetch_optional(&mut *home.connection().await?)
    .await?;
    Ok(row.map(|(id, name, value, category, since)| {
        (Fact { id, audience: fact.audience, about: fact.about, name, value, category }, since.to_jiff())
    }))
}

async fn write(home: &Home, fact: &Fact) -> Result<()> {
    let mut connection = home.connection().await?;
    let mut tx = connection.begin().await?;
    let is_one = sqlx::query(
        "insert into entities (id, kind, name) values ($1, $2, $3)
         on conflict (id) do update set name = excluded.name, updated_at = now() where entities.kind = $2",
    )
    .bind(fact.id)
    .bind(KIND)
    .bind(&fact.name)
    .execute(&mut *tx)
    .await?;
    if is_one.rows_affected() == 0 {
        return Err(FactsError::NotFound);
    }
    sqlx::query(
        "insert into facts (id, about, value, category) values ($1, $2, $3, $4)
         on conflict (id) do update set about = excluded.about, value = excluded.value, category = excluded.category",
    )
    .bind(fact.id)
    .bind(fact.about)
    .bind(&fact.value)
    .bind(&fact.category)
    .execute(&mut *tx)
    .await?;
    Ok(tx.commit().await?)
}

/// Whether there was one.
async fn remove(home: &Home, id: Uuid) -> Result<bool> {
    let gone = sqlx::query("delete from entities where id = $1 and kind = $2")
        .bind(id)
        .bind(KIND)
        .execute(&mut *home.connection().await?)
        .await?;
    Ok(gone.rows_affected() > 0)
}

fn clean(fact: Fact) -> Result<Fact> {
    let one_line = |text: &str, longest: usize| -> String {
        text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(longest).collect()
    };
    let fact = Fact {
        name: one_line(&fact.name, Fact::LONGEST_NAME),
        value: fact.value.trim().into(),
        category: one_line(&fact.category, Fact::LONGEST_CATEGORY),
        ..fact
    };
    match (fact.name.is_empty(), fact.value.chars().count()) {
        (true, _) => Err(FactsError::Refused("Enter a name for it, such as Shoe size")),
        (_, 0) => Err(FactsError::Refused("Enter what you want to save")),
        (_, Fact::LONGEST_VALUE..) => Err(FactsError::Refused("This is too long. Save it as a file or a note")),
        _ => Ok(fact),
    }
}
