//! Hearts and comments about anything, for everybody who sees it, here and in other homes.
//!
//! A feature whose things people can talk about is a [`Subject`]. It keeps what is said in its own database, next to the
//! things, and this crate does everything else: who may say and remove what, and carrying it between homes.
//!
//! **What is said stays where the thing is.** People of other homes say it through their own hub, which vouches for who
//! they are. Their hub keeps a copy, and what they say waits there until the home of the thing has heard it.
//!
//! **Nobody sees what was said before they could see the thing.** Each heart and comment notes which other homes saw the
//! thing at that moment, so sharing an old photo with friends does not show them what the family once said about it.
//!
//! The database of a subject has these tables. They tell the apps themselves when they change, with the topic
//! [`TALK`](hub_protocol::TALK), and lose their rows when the thing goes.
//!
//! ```sql
//! create table comments (
//!     id         uuid primary key default uuidv7(),
//!     item       uuid not null references ... on delete cascade,
//!     home       bytea,                      -- the key of the hub of whoever says it, null for this one
//!     home_name  text,
//!     person     uuid not null,              -- as their own home knows them
//!     name       text not null,
//!     text       text not null,
//!     at         timestamptz not null default now(),
//!     homes      uuid[] not null default '{}', -- other homes that could see the thing
//!     arrived_at timestamptz not null default now()
//! );
//! create table hearts (item, home, home_name, person, name, at, homes); -- unique nulls not distinct (item, home, person)
//! ```

mod between;
mod routes;
mod said;
mod show;

use std::{collections::HashMap, sync::Arc};

use hub_homes::{Homes, HomesError, Parcel};
use hub_live::Live;
use hub_protocol::{Comment, HubKey, LONGEST_COMMENT, NewComment, ProblemCode, Who};
use hub_web::ApiError;
use jiff::Timestamp;
use jiff_sqlx::ToSqlx;
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use uuid::Uuid;

pub use between::work;
pub use routes::{between_homes, router};
pub use show::{Faces, talk, talks};

use between::{Act, Word};

#[derive(Debug, thiserror::Error)]
pub enum TalkError {
    #[error("not found")]
    NotFound,
    #[error("{0}")]
    BadRequest(String),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
    #[error(transparent)]
    Homes(#[from] HomesError),
    /// The feature could not say something about its thing.
    #[error("{0}")]
    Subject(String),
}

impl From<TalkError> for ApiError {
    fn from(error: TalkError) -> Self {
        match error {
            TalkError::NotFound => Self::not_found(),
            TalkError::BadRequest(why) => Self::new(ProblemCode::BadRequest, why),
            TalkError::Homes(error) => error.into(),
            other => Self::internal(other),
        }
    }
}

/// What stops this home from learning what is new in another one.
impl From<TalkError> for HomesError {
    fn from(error: TalkError) -> Self {
        match error {
            TalkError::Homes(error) => error,
            other => Self::Thing(other.into()),
        }
    }
}

pub type Result<T, E = TalkError> = std::result::Result<T, E>;

/// Somebody of this home who looks at something or says something about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Me {
    pub user: Uuid,
    pub person: Uuid,
    pub is_owner: bool,
}

/// Something that people can talk about, as one of them sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Thing {
    /// Whoever shared it can also remove what others say.
    Here { is_mine: bool },
    /// It belongs to another home, which calls it `theirs`.
    There { home: Uuid, theirs: Uuid },
}

/// A feature with things that people can talk about.
pub trait Subject: Clone + Send + Sync + 'static {
    fn books(&self) -> &Books;

    /// [`TalkError::NotFound`] if they do not see it.
    fn thing(&self, me: &Me, id: Uuid) -> impl Future<Output = Result<Thing>> + Send;

    /// Which connected homes see each of these things of this home. Those that nobody sees can be left out.
    fn seen_by(&self, things: &[Uuid]) -> impl Future<Output = Result<HashMap<Uuid, Vec<Uuid>>>> + Send;

    /// What this home calls something of another one, if it has it.
    fn here(&self, home: Uuid, theirs: Uuid) -> impl Future<Output = Result<Option<Uuid>>> + Send;

    /// What this person is called.
    fn name(&self, person: Uuid) -> impl Future<Output = Result<String>> + Send;
}

/// Where a subject keeps what is said. Cheap to clone.
#[derive(Clone)]
pub struct Books(Arc<Inner>);

struct Inner {
    pool: PgPool,
    homes: Homes,
    live: Live,
    area: &'static str,
    /// What homes tell each other when something was said.
    topic: String,
}

impl Books {
    /// `area` is the one in which the subject shares things with other homes. The tables of the subject have to exist.
    pub async fn open(pool: PgPool, homes: Homes, live: Live, area: &'static str) -> sqlx::Result<Self> {
        sqlx::raw_sql(include_str!("elsewhere.sql")).execute(&pool).await?;
        Ok(Self(Arc::new(Inner { pool, homes, live, area, topic: format!("talk-{area}") })))
    }
}

/// Who says something, as homes tell each other. Every hub vouches for its own people.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Speaker {
    pub home: HubKey,
    /// Only for people of a third home.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home_name: Option<String>,
    pub person: Uuid,
    pub name: String,
}

fn checked(text: &str) -> Result<&str> {
    let text = text.trim();
    if (1..=LONGEST_COMMENT).contains(&text.chars().count()) {
        return Ok(text);
    }
    Err(TalkError::BadRequest(format!("A comment can have up to {LONGEST_COMMENT} characters")))
}

/// Other homes that see something now.
async fn homes_of<S: Subject>(subject: &S, thing: Uuid) -> Result<Vec<Uuid>> {
    Ok(subject.seen_by(&[thing]).await?.remove(&thing).unwrap_or_default())
}

/// Says something about a thing.
pub async fn say<S: Subject>(subject: &S, me: &Me, thing: Uuid, new: NewComment) -> Result<Comment> {
    let books = &subject.books().0;
    let text = checked(&new.text)?.to_owned();
    let place = subject.thing(me, thing).await?;
    let name = subject.name(me.person).await?;
    let (id, at) = (new.id.unwrap_or_else(Uuid::now_v7), Timestamp::now());
    let comment = Comment {
        id,
        author: Who { id: me.person, name: name.clone(), home: None },
        text: text.clone(),
        at,
        removable: true,
        waits: matches!(place, Thing::There { .. }),
    };
    match place {
        Thing::Here { .. } => {
            let homes = homes_of(subject, thing).await?;
            sqlx::query(
                "insert into comments (id, item, person, name, text, at, homes) values ($1, $2, $3, $4, $5, $6, $7)
                 on conflict (id) do nothing",
            )
            .bind(id)
            .bind(thing)
            .bind(me.person)
            .bind(name)
            .bind(text)
            .bind(at.to_sqlx())
            .bind(&homes)
            .execute(&books.pool)
            .await?;
            subject.books().tell_homes(&homes);
            books.homes.sent(me.user, homes, &Parcel::Comment);
        }
        Thing::There { home, theirs } => {
            let word = Word { person: me.person, name, act: Act::Say { id, text, at } };
            between::send(subject, home, theirs, word).await?;
            books.homes.sent(me.user, [home], &Parcel::Comment);
        }
    }
    Ok(comment)
}

/// Takes back what somebody said, or removes what others said about something that they shared.
pub async fn unsay<S: Subject>(subject: &S, me: &Me, thing: Uuid, comment: Uuid) -> Result<()> {
    let books = &subject.books().0;
    match subject.thing(me, thing).await? {
        Thing::Here { is_mine } => {
            let homes: Option<Vec<Uuid>> = sqlx::query_scalar(
                "delete from comments where id = $1 and item = $2 and ((home is null and person = $3) or $4)
                 returning homes",
            )
            .bind(comment)
            .bind(thing)
            .bind(me.person)
            .bind(is_mine)
            .fetch_optional(&books.pool)
            .await?;
            subject.books().tell_homes(&homes.ok_or(TalkError::NotFound)?);
        }
        Thing::There { home, theirs } => {
            let word =
                Word { person: me.person, name: subject.name(me.person).await?, act: Act::Unsay { id: comment } };
            between::send(subject, home, theirs, word).await?;
        }
    }
    Ok(())
}

pub async fn set_heart<S: Subject>(subject: &S, me: &Me, thing: Uuid, on: bool) -> Result<()> {
    let books = &subject.books().0;
    let place = subject.thing(me, thing).await?;
    let name = subject.name(me.person).await?;
    match place {
        Thing::Here { .. } => {
            let homes = homes_of(subject, thing).await?;
            let query = if on {
                sqlx::query(
                    "insert into hearts (item, person, name, homes) values ($1, $2, $3, $4) on conflict do nothing",
                )
                .bind(thing)
                .bind(me.person)
                .bind(name)
                .bind(&homes)
            } else {
                sqlx::query("delete from hearts where item = $1 and home is null and person = $2")
                    .bind(thing)
                    .bind(me.person)
            };
            query.execute(&books.pool).await?;
            subject.books().tell_homes(&homes);
            if on {
                books.homes.sent(me.user, homes, &Parcel::Comment);
            }
        }
        Thing::There { home, theirs } => {
            between::send(subject, home, theirs, Word { person: me.person, name, act: Act::Heart { on } }).await?;
            if on {
                books.homes.sent(me.user, [home], &Parcel::Comment);
            }
        }
    }
    Ok(())
}
