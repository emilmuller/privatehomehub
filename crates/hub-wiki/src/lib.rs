//! What the family and each person know, in pages whose every line says where it is known from.
//!
//! The idea is Andrej Karpathy's "LLM wiki": an AI reads what comes in and keeps pages up to date that link to each other,
//! so that nobody has to work the same thing out again every time. The AI is the keeper here. People read the pages,
//! change them whenever they like, and always have the last word.
//!
//! - **Everything rests on something.** A [source](sources) is something that somebody said, a file, a letter, an event, a
//!   page on the web. It is named by its id, so it can be moved or get another name. What a line says has to be in its
//!   sources, and a program [checks](check) that. A page is no source, and neither is what the AI said.
//! - **A page is a list of lines.** The keeper changes single lines and never a whole page, and none that a person wrote.
//!   Every line that ever was is kept, so any version of a page can be shown again.
//! - **Whoever may not see a source does not see the line**, and when a source is gone, so is everything that rests on it,
//!   in earlier versions too.
//! - **Many can write at once.** A change says which lines somebody saw and what they made of them. It is worked into the
//!   page as it is by then. If two change the same line, both stay until somebody takes one away.
//! - **The AI is told what to do in the same place.** Some pages are [instructions](instructions), for everything or only for
//!   something such as mail. A line there rests on what a person said, and on nothing that comes from outside. The skills
//!   of the AI are such pages as well, and can have [files](files).
//! - **Each has their own.** There is a wiki for the family, one for each account, one for each circle of people at home and
//!   one for each chat that the AI is in, each in a database of its own. What is private to a person never gets into the
//!   one of the family.
//!
//! The search finds the pages and what was kept from talks. Who may change what is up to [`Wikis`], and who asks is up to
//! whoever calls it.

mod activity;
mod care;
mod check;
mod data;
mod deleted;
mod edit;
mod files;
mod filing;
mod finds;
mod history;
mod instructions;
mod keeper;
mod mentions;
mod mind;
mod naming;
mod noticing;
mod overtaken;
mod page;
mod person;
mod place;
mod questions;
mod routes;
mod rows;
mod share;
mod sources;
mod text;

use std::{
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use hub_home::Circles;
use hub_index::{Audience, Index, Reader};
use hub_internet::Internet;
use hub_live::{Live, To};
use hub_postgres::{AccountDatabase, AccountDatabases, PerAccount};
use hub_protocol::{self as protocol, changes::CHANGES};
use parking_lot::RwLock;
use sqlx::PgPool;
use tokio::{sync::broadcast, time::Instant};
use uuid::Uuid;

pub use activity::Edited;
pub use care::Alike;
pub use check::{has_id, numbers_not_in, says};
pub use data::{Data, OnPage, Viewing, Visit, Wrong};
pub use files::{Brought, Known, PageFile};
pub use filing::{Changes, Folders, Unfiled, repeats};
pub use finds::{MEMOS, PAGES, add_to};
pub use instructions::{Ended, FOLDER as INSTRUCTIONS, Order, Orders, Told, Topics};
pub use keeper::{Cite, Due, Evidence, Other, Place, Step, Voucher, Write, Written};
pub use mind::{InMind, Open};
pub use overtaken::{Changed, Overtaken};
pub use page::Sight;
pub use person::Person;
pub use questions::Ask;
pub use routes::{person, router};
pub use rows::Grounds;
pub use share::SharedPages;
pub use sources::{For, Kept, KeptFrom, NewMemo, Origin};
pub use text::links;

/// What apps listen to for changes of any wiki that they may see.
pub const WIKI: &str = "wiki";

#[derive(Debug, thiserror::Error)]
pub enum WikiError {
    #[error("there is no such page, line or source")]
    NotFound,
    /// In words for whoever asked, a person or the AI.
    #[error("{0}")]
    Refused(String),
    #[error("the wiki's database cannot be used: {0}")]
    Database(#[from] sqlx::Error),
    #[error("the wiki's database cannot be set up: {0}")]
    Migration(#[from] hub_migrations::Error),
    #[error("the database of the home cannot be used: {0}")]
    Home(#[from] hub_home::HomeError),
    #[error("a source cannot be read: {0:#}")]
    Source(anyhow::Error),
}

pub type Result<T, E = WikiError> = std::result::Result<T, E>;

fn refused(words: impl Into<String>) -> WikiError {
    WikiError::Refused(words.into())
}

async fn set_up(pool: &PgPool) -> Result<()> {
    hub_migrations::update(sqlx::migrate!(), pool).await?;
    sqlx::raw_sql(hub_postgres::trash::TABLES).execute(pool).await?;
    Ok(())
}

/// All wikis of the hub. Cheap to clone.
///
/// Whoever holds this can reach the wiki of everybody, so only ever pass on the [`Wiki`] of those a piece of work is for.
#[derive(Clone)]
pub struct Wikis(Arc<Inner>);

struct Inner {
    home: PgPool,
    own: PerAccount<Own>,
    circles: Circles,
    index: Index,
    /// For what pages on the web say.
    internet: Internet,
    live: Live,
    /// The chats and conversations from which something else is kept now than before.
    kept: broadcast::Sender<Uuid>,
    /// The wikis in which something on the pages is different.
    changed_pages: broadcast::Sender<Audience>,
    /// What people can give instructions for.
    topics: RwLock<Vec<Arc<dyn Topics>>>,
    /// What runs the queries on pages, once it is there.
    data: OnceLock<Arc<dyn Data>>,
}

/// One of them, for somebody who may read and change it.
#[derive(Clone)]
pub struct Wiki {
    all: Wikis,
    pool: PgPool,
    audience: Audience,
    /// Whoever it belongs to. What they may not see is not there for the pages either.
    reader: Reader,
    sees_home: bool,
    /// Who it belongs to, if somebody with an account looks at their own.
    person: Option<Uuid>,
    /// Several people read it, and each of them knows all of it. Only in the one of a person there is something that the AI
    /// must not talk about in front of others.
    is_shared: bool,
}

/// The database of an account, a circle or a chat.
#[derive(Clone)]
struct Own {
    whose: Uuid,
    pool: PgPool,
    /// Whoever it belongs to may know what the family knows. That is not so for a chat while a guest is in it.
    sees_home: Arc<AtomicBool>,
    /// The person with this account. Nobody for a circle or a chat, and until they have opened it.
    person: Arc<RwLock<Option<Uuid>>>,
}

impl Own {
    async fn open(whose: Uuid, database: &AccountDatabase<'_>) -> Result<Self> {
        let pool = database.pool();
        set_up(&pool).await?;
        let query = "select sees_home, person from this_wiki";
        let (sees_home, person): (bool, Option<Uuid>) = sqlx::query_as(query).fetch_one(&pool).await?;
        Ok(Self { whose, pool, sees_home: Arc::new(sees_home.into()), person: Arc::new(person.into()) })
    }

    fn person(&self) -> Option<Uuid> {
        *self.person.read()
    }

    async fn belongs_to(&self, person: Uuid) -> Result<()> {
        if self.person() != Some(person) {
            sqlx::query("update this_wiki set person = $1").bind(person).execute(&self.pool).await?;
            *self.person.write() = Some(person);
        }
        Ok(())
    }
}

impl Wikis {
    /// `home` is the database for the wiki of the family.
    pub async fn open(
        home: PgPool,
        databases: &AccountDatabases,
        circles: Circles,
        index: Index,
        internet: Internet,
        live: Live,
    ) -> Result<Self> {
        set_up(&home).await?;
        let (own, kept, changed_pages) = (databases.each("wiki"), broadcast::channel(256).0, broadcast::channel(256).0);
        let topics = RwLock::default();
        let data = OnceLock::new();
        Ok(Self(Arc::new(Inner { home, own, circles, index, internet, live, kept, changed_pages, topics, data })))
    }

    /// The chats and conversations from which something is kept, or not any more. See [`Wikis::kept_from`].
    pub fn hear_what_is_kept(&self) -> broadcast::Receiver<Uuid> {
        self.0.kept.subscribe()
    }

    /// The one of the family. Only for who lives here, and for work that rests on nothing but what everybody may see.
    pub fn home(&self) -> Wiki {
        Wiki {
            all: self.clone(),
            pool: self.0.home.clone(),
            audience: Audience::Home,
            reader: Reader::home(),
            sees_home: true,
            person: None,
            is_shared: true,
        }
    }

    /// The one of a person, by their account.
    pub async fn mine(&self, user: Uuid) -> Result<Wiki> {
        Ok(self.wiki_of(self.own(user).await?))
    }

    /// The one of a circle, for work that all who are in it can see.
    pub async fn circle(&self, id: Uuid) -> Result<Wiki> {
        if !self.0.circles.is_there(id) {
            return Err(WikiError::NotFound);
        }
        Ok(self.wiki_of(self.own(id).await?))
    }

    /// Whether this account, circle or chat has one yet.
    pub async fn is_there(&self, whose: Uuid) -> Result<bool> {
        Ok(self.0.own.is_there(whose).await?)
    }

    /// The one of a chat with the AI in it. While a guest is there, it does not see the home, and whatever rests on
    /// something of the family is not on its pages.
    pub async fn chat(&self, memory: Uuid, sees_home: bool) -> Result<Wiki> {
        let own = self.own(memory).await?;
        if own.sees_home.swap(sees_home, Ordering::SeqCst) != sees_home {
            sqlx::query("update this_wiki set sees_home = $1").bind(sees_home).execute(&own.pool).await?;
            self.0.index.look_again(PAGES, Audience::Own(memory));
        }
        Ok(Wiki { is_shared: true, ..self.wiki_of(own) })
    }

    /// The one that this person means by it.
    pub async fn of(&self, of: protocol::Audience, user: Uuid, person: Uuid) -> Result<Wiki> {
        match self.whose(of, user, person)? {
            Audience::Home => Ok(self.home()),
            Audience::Own(whose) => {
                let own = self.own(whose).await?;
                if whose == user {
                    own.belongs_to(person).await?;
                }
                Ok(Wiki { person: Some(person), ..self.wiki_of(own) })
            }
        }
    }

    pub(crate) fn whose(&self, of: protocol::Audience, user: Uuid, person: Uuid) -> Result<Audience> {
        match of {
            protocol::Audience::Home => Ok(Audience::Home),
            protocol::Audience::Private => Ok(Audience::Own(user)),
            // Whoever is not in it does not hear that it exists.
            protocol::Audience::Circle(id) => {
                self.0.circles.for_person(id, person).map(|circle| Audience::Own(circle.id)).ok_or(WikiError::NotFound)
            }
        }
    }

    /// All that somebody may read, the one of the family first. The one of a circle is only there once something is in it.
    pub async fn all_of(&self, user: Uuid, person: Uuid) -> Result<Vec<Wiki>> {
        let mut all = vec![self.home(), self.of(protocol::Audience::Private, user, person).await?];
        all.extend(self.of_circles(person).await?);
        Ok(all)
    }

    /// The same, without their own if nothing is in it yet.
    pub async fn all_there(&self, user: Uuid, person: Uuid) -> Result<Vec<Wiki>> {
        let own = self.if_there(Audience::Own(user)).await?;
        let mut all = vec![self.home()];
        all.extend(own.map(|own| Wiki { person: Some(person), ..own }));
        all.extend(self.of_circles(person).await?);
        Ok(all)
    }

    /// Those of the circles that this person belongs to.
    async fn of_circles(&self, person: Uuid) -> Result<Vec<Wiki>> {
        let mut all = Vec::new();
        for circle in self.0.circles.of(person) {
            all.extend(self.if_there(Audience::Own(circle.id)).await?);
        }
        Ok(all)
    }

    /// Deletes the wiki of an account, a circle or a chat with everything in it.
    pub async fn remove(&self, whose: Uuid) -> Result<()> {
        let talks = sqlx::query_scalar("delete from kept where whose = $1 returning talk");
        let talks: Vec<Option<Uuid>> = talks.bind(whose).fetch_all(&self.0.home).await?;
        self.0.own.remove(whose).await?;
        self.tell_talks(talks);
        Ok(())
    }

    /// Only one that is there. Nobody gets one because somebody looks.
    pub(crate) async fn if_there(&self, audience: Audience) -> Result<Option<Wiki>> {
        match audience {
            Audience::Home => Ok(Some(self.home())),
            Audience::Own(whose) => {
                let own = self.0.own.open_if_there(whose, async |database| Own::open(whose, database).await).await?;
                Ok(own.map(|own| self.wiki_of(own)))
            }
        }
    }

    async fn own(&self, whose: Uuid) -> Result<Own> {
        self.0.own.open(whose, async |database| Own::open(whose, database).await).await
    }

    fn wiki_of(&self, own: Own) -> Wiki {
        let (whose, sees_home) = (own.whose, own.sees_home.load(Ordering::SeqCst));
        let reader = match own.person() {
            Some(person) => Reader::who_lives_here(whose, person),
            None => Reader::chat(whose, sees_home),
        };
        let (audience, is_shared) = (Audience::Own(whose), self.0.circles.is_there(whose));
        Wiki { all: self.clone(), pool: own.pool, audience, reader, sees_home, person: None, is_shared }
    }

    /// Lets go of what nobody has any more, once a day. It begins soon after the start, because a hub on a computer that is
    /// off at night never runs for a whole day.
    pub async fn work(self) {
        const DAY: Duration = Duration::from_hours(24);
        const AFTER_THE_START: Duration = Duration::from_mins(10);
        let mut next = tokio::time::interval_at(Instant::now() + AFTER_THE_START, DAY);
        loop {
            next.tick().await;
            let own = self.0.own.opened().into_iter().map(|own| self.wiki_of(own));
            for wiki in std::iter::once(self.home()).chain(own) {
                if let Err(error) = wiki.forget_what_is_gone().await {
                    tracing::error!("A wiki could not be tidied: {error}");
                }
            }
        }
    }

    /// Ends all connections, when the hub stops.
    pub async fn close(&self) {
        let opened = self.0.own.opened();
        futures::future::join_all(opened.iter().map(|own| own.pool.close())).await;
        self.0.home.close().await;
    }

    /// Tells the search and the apps.
    fn changed(&self, audience: Audience, part: &'static str, ids: impl IntoIterator<Item = Uuid>) {
        self.0.index.changed(part, audience, ids);
        if part == PAGES {
            // Fails if nobody listens.
            let _ = self.0.changed_pages.send(audience);
        }
        self.tell(audience);
    }

    fn tell(&self, audience: Audience) {
        let to = match audience {
            Audience::Home => To::Everyone,
            Audience::Own(whose) => To::User(whose),
        };
        self.0.live.tell(to, WIKI);
        self.0.live.tell(to, CHANGES);
    }
}

impl Wiki {
    /// How whoever reads it calls it.
    pub fn of(&self) -> protocol::Audience {
        match self.audience {
            Audience::Home => protocol::Audience::Home,
            Audience::Own(id) if self.all.0.circles.is_there(id) => protocol::Audience::Circle(id),
            Audience::Own(_) => protocol::Audience::Private,
        }
    }

    fn index(&self) -> &Index {
        &self.all.0.index
    }
}
