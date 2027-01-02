//! The hub's database: people and everything around them, for everybody at home, for one person, and for some of them.
//!
//! - [`shared`] says who sees which row.
//! - [`rooms`] is where the AI and its pages work, and where the AI can make tables of its own.
//! - [`changes`] writes down what changes, and [`restore`] goes back to an earlier moment.

pub mod activity;
mod announce;
mod assistant;
pub mod changes;
mod circles;
pub mod columns;
mod doer;
pub mod learning;
mod moving;
mod origins;
mod place;
mod preview;
mod private;
mod reading;
pub mod reads;
mod restore;
pub mod rooms;
pub mod shared;
mod someone;
pub mod sql;
mod tables;
mod taking;
pub mod undo;
mod versions;

pub use activity::{Entry, Journal, there_since};
pub use assistant::{ASSISTANT, NAME as ASSISTANT_NAME};
pub use changes::{PartOf, keep_all};
pub use circles::Circles;
pub use doer::Doer;
pub use moving::{Moving, forget_about, may_move, move_between, own_tables, why_stays};
pub use origins::{Origin, Rests};
pub use place::time_zone_at;
pub use preview::{Applied, Draft, Preview};
pub use private::{Asking, Furnish, PrivateHome, PrivateHomes};
pub use reading::{Reading, Readings};
pub use restore::{RESTORE_POINTS, RestorePoints};
pub use rooms::Crossing;
pub use someone::{SOMEONE, Someone, know};
pub use tables::{ForPeople, Tables, is_nobodys, made_by};
pub use taking::{bring, rename, take};
pub use versions::{Step, Steps};

use std::{
    collections::{HashMap, HashSet},
    ops::{Deref, DerefMut},
    sync::Arc,
};

use hub_live::Live;
use jiff::civil::Date;
use jiff_sqlx::Date as SqlDate;
use parking_lot::RwLock;
use sqlx::{PgConnection, PgPool, Postgres, migrate::Migrator, pool::PoolConnection};
use uuid::Uuid;

use preview::At;
use rooms::{Rooms, Ways};
use shared::EVERYBODY;

#[derive(Debug, thiserror::Error)]
pub enum HomeError {
    #[error("there is no such restore point")]
    NoSuchRestorePoint,
    #[error("the tables of a feature are missing: {0:#}")]
    Feature(anyhow::Error),
    #[error("nothing can run in here that nobody has checked")]
    NoRoom,
    #[error("there is no such group")]
    NoSuchCircle,
    /// In words for whoever asked for it.
    #[error("{0}")]
    Circle(String),
    /// Something cannot be moved to other people. Says why in words for them.
    #[error("{0}")]
    Stays(String),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
    #[error(transparent)]
    Migration(#[from] hub_migrations::Error),
}

type Result<T> = std::result::Result<T, HomeError>;

/// The hub's database, as somebody sees it. Cheap to clone.
#[derive(Clone)]
pub struct Home {
    pool: PgPool,
    needed: Arc<RwLock<Vec<&'static [Part]>>>,
    /// Tables that are there from the start, although the hub does not rely on them.
    brought: Arc<RwLock<HashMap<&'static str, HashSet<String>>>>,
    place: Place,
    for_people: Arc<RwLock<Vec<&'static [ForPeople]>>>,
    /// Tables whose changes nobody would undo.
    unkept: Arc<RwLock<HashSet<String>>>,
    /// Go on until the last copy of this is gone.
    _tasks: Arc<Tasks>,
}

#[derive(Clone)]
enum Place {
    /// For whoever owns the tables. This is the only one that can make some, and it sees what belongs to everyone.
    Owner,
    /// What one audience sees. Without rooms if this is what a room is filled from.
    Seen { by: Uuid, rooms: Option<Rooms> },
    /// A copy of that, for programs that nobody has checked.
    Room(Arc<rooms::Room>),
}

/// Listens to the tables, and forgets old changes.
struct Tasks(Vec<tokio::task::JoinHandle<()>>);

impl Tasks {
    fn none() -> Self {
        Self(Vec::new())
    }
}

impl Drop for Tasks {
    fn drop(&mut self) {
        self.0.iter().for_each(|task| task.abort());
    }
}

/// A connection to the database.
pub struct HomeConnection {
    /// None once it is closed.
    connection: Option<PoolConnection<Postgres>>,
    /// The preview that can be seen on it, and where. It gets the connection back.
    shows: Option<(Preview, At)>,
}

impl HomeConnection {
    /// Closes the connection when it is dropped, so that no setting made on it reaches whoever connects next.
    pub fn close_on_drop(&mut self) {
        self.shows = None;
        if let Some(connection) = &mut self.connection {
            connection.close_on_drop();
        }
    }

    /// Closes the connection and waits until the database has let go of it.
    pub async fn close(mut self) -> Result<()> {
        match self.connection.take() {
            Some(connection) => Ok(connection.close().await?),
            None => Ok(()),
        }
    }
}

impl Drop for HomeConnection {
    fn drop(&mut self) {
        if let (Some((preview, at)), Some(connection)) = (self.shows.take(), self.connection.take()) {
            preview.keep(at, connection);
        }
    }
}

const OPEN: &str = "only `close` takes the connection, and it takes all of it";

impl Deref for HomeConnection {
    type Target = PgConnection;

    fn deref(&self) -> &PgConnection {
        self.connection.as_ref().expect(OPEN)
    }
}

impl DerefMut for HomeConnection {
    fn deref_mut(&mut self) -> &mut PgConnection {
        self.connection.as_mut().expect(OPEN)
    }
}

/// A table, one of its columns, and the type of that column.
pub type Part = (&'static str, &'static str, &'static str);

/// What the server itself reads and writes. The AI can change anything else.
const NEEDED: &[Part] = &[
    ("entities", "id", "uuid"),
    ("entities", "kind", "text"),
    ("entities", "name", "text"),
    ("people", "id", "uuid"),
    ("people", "at_home", "boolean"),
    ("people", "stands_in", "boolean"),
    ("organizations", "id", "uuid"),
    ("organizations", "stands_in", "boolean"),
];

const FOR_PEOPLE: &[ForPeople] = &[
    ForPeople { table: "people", title: "People", about: "Everyone you know, at home and elsewhere", kind: "person" },
    ForPeople {
        table: "organizations",
        title: "Organizations",
        about: "Whoever you can reach that isn’t a person, such as a dentist, a school or a plumber",
        kind: "organization",
    },
    ForPeople {
        table: "places",
        title: "Places",
        about: "Your home and the places you have saved on the map",
        kind: "place",
    },
];

/// What only a program understands. Whether somebody stands in for a person says something about the row, and not about the
/// person.
const NOT_FOUND: &[(&str, &[&str])] = &[
    ("people", &["stands_in"]),
    ("organizations", &["stands_in"]),
    ("places", &["latitude", "longitude", "country", "is_home", "icon"]),
];

impl Home {
    /// Opens the database for whoever owns its tables, creating or updating the first ones. `live` hears about it whenever
    /// something in it changes.
    pub async fn open(pool: PgPool, live: &Live) -> Result<Self> {
        let mut connection = pool.acquire().await?;
        shared::prepare(&mut connection).await?;
        for statements in [rooms::TABLES, rooms::FUNCTIONS, restore::TABLES] {
            sqlx::raw_sql(statements).execute(&mut *connection).await?;
        }
        activity::prepare(&mut connection).await?;
        drop(connection);
        hub_migrations::update(sqlx::migrate!(), &pool).await?;
        let mut connection = pool.acquire().await?;
        announce::give_voice(&mut connection).await?;
        for statements in [rooms::KEEPS, restore::FUNCTIONS] {
            sqlx::raw_sql(statements).execute(&mut *connection).await?;
        }
        for (table, columns) in NOT_FOUND {
            announce::leave_out(&mut connection, table, columns).await?;
        }
        drop(connection);
        let listening = tokio::spawn(announce::listen(pool.clone(), live.clone()));
        let forgetting = tokio::spawn(changes::forget(pool.clone()));
        let needed = Arc::new(RwLock::new(vec![NEEDED, place::NEEDED]));
        let tasks = Arc::new(Tasks(vec![listening, forgetting]));
        let home = Self {
            pool,
            needed,
            brought: Arc::default(),
            for_people: Arc::default(),
            unkept: Arc::default(),
            place: Place::Owner,
            _tasks: tasks,
        };
        home.shows(FOR_PEOPLE);
        // Where a place is shown is nothing that anybody wants to undo.
        home.leave_out_of_changes(&["place_uses"]).await?;
        home.brings("hub-home", || made_by(sqlx::migrate!().iter().map(|migration| migration.sql.as_str())));
        for part in home.missing_parts().await? {
            tracing::error!("The hub's database is not as the server needs it: {part} is missing");
        }
        Ok(home)
    }

    /// Who sees this.
    pub fn audience(&self) -> Uuid {
        match &self.place {
            Place::Owner => EVERYBODY,
            Place::Seen { by, .. } => *by,
            Place::Room(room) => room.audience,
        }
    }

    fn is_owner(&self) -> bool {
        matches!(self.place, Place::Owner)
    }

    /// Where programs run that nobody has checked, such as those of the AI: a copy of what this audience sees, and nothing
    /// else. What they change has to be [kept](Self::keeps).
    pub async fn room(&self) -> Result<Self> {
        match &self.place {
            Place::Room(_) => Ok(self.clone()),
            Place::Seen { by, rooms: Some(rooms) } => rooms.room(*by).await,
            _ => Err(HomeError::NoRoom),
        }
    }

    /// Creates or updates the tables of a feature. `list` is the table in which it keeps track of what it has done:
    /// every feature has its own, because each would otherwise take the others' entries for mistakes.
    ///
    /// Only whoever owns the tables does something here. The others find them there.
    pub async fn update(&self, migrations: Migrator, list: &'static str) -> Result<()> {
        if !self.is_owner() {
            return Ok(());
        }
        let mut connection = self.pool.acquire().await?;
        // Whoever needs it first did not want anything of this.
        changes::tell_who(&mut connection, None).await?;
        hub_migrations::update_with_list(migrations, list, &mut connection).await?;
        announce::give_voice(&mut connection).await
    }

    /// Lets new tables say who sees what, and tell the apps when they change. Call it on the connection that made them.
    pub async fn announce_new_tables(&self, connection: &mut PgConnection) -> Result<()> {
        match &self.place {
            Place::Owner => announce::give_voice(connection).await,
            Place::Seen { .. } => Ok(()),
            Place::Room(_) => Ok(sqlx::raw_sql(undo::TRIGGERS).execute(connection).await.map(drop)?),
        }
    }

    /// Whether these people meet a feature for the first time, so that it can give them something to begin with. It says so
    /// only once.
    pub async fn is_new_to(&self, feature: &str) -> Result<bool> {
        let begins = "insert into hub.begun (feature) values ($1) on conflict do nothing";
        let begun = sqlx::query(begins).bind(feature).execute(&mut *self.connection().await?).await?;
        Ok(begun.rows_affected() > 0)
    }

    /// Keeps these columns out of the search, or a whole table if the column is `*`. For what nobody would look for, for
    /// what only a program understands, and for what changes all the time, because everything that can be found is read
    /// again whenever it changes. Names all of a table at once.
    pub async fn leave_out_of_search(&self, parts: &[(&str, &[&str])]) -> Result<()> {
        if !self.is_owner() {
            return Ok(());
        }
        let mut connection = self.connection().await?;
        for (table, columns) in parts {
            announce::leave_out(&mut connection, table, columns).await?;
        }
        Ok(())
    }

    /// Says that these columns are measured, so they can be another number every few seconds. What only shows such a number
    /// among other things is then worked out again once a minute and not each time, see [`Live::tell_measured`]. Names all
    /// of a table at once.
    pub async fn measures(&self, table: &str, columns: &[&str]) -> Result<()> {
        if !self.is_owner() {
            return Ok(());
        }
        announce::measure(&mut *self.connection().await?, table, columns).await
    }

    /// Sends this id to whoever listens to [`Live::listen_to_rows`], behind everything that was written until now. Once it
    /// arrives, they have heard of all that.
    pub async fn send_mark(&self, mark: Uuid) -> Result<()> {
        let mut connection = self.connection().await?;
        Ok(announce::send_mark(&mut connection, mark).await?)
    }

    /// A connection to the database.
    ///
    /// Whatever it changes is written down in the name of the current [`Doer`]. While a [`Preview`] is shown, it cannot
    /// change anything, and it sees the changes of the preview.
    pub async fn connection(&self) -> Result<HomeConnection> {
        self.connection_by(|ways| ways.usual).await
    }

    /// The same for a program that nobody has checked. No setting that it makes reaches whoever connects next.
    pub(crate) async fn connection_for_program(&self) -> Result<HomeConnection> {
        let mut connection = self.connection_by(|ways| ways.for_programs).await?;
        if self.as_room().is_err() || Preview::now().is_some() {
            connection.close_on_drop();
        }
        Ok(connection)
    }

    async fn connection_by(&self, way: fn(Ways) -> PgPool) -> Result<HomeConnection> {
        loop {
            let pool = match &self.place {
                Place::Room(room) => way(room.refresh().await?),
                _ => self.pool.clone(),
            };
            match self.connect(&pool).await {
                // Somebody has closed the room in the meantime. The next one is as good.
                Err(HomeError::Database(sqlx::Error::PoolClosed)) if self.as_room().is_ok() => {}
                other => return other,
            }
        }
    }

    async fn connect(&self, pool: &PgPool) -> Result<HomeConnection> {
        let Some(preview) = Preview::shown() else {
            let mut connection = pool.acquire().await?;
            changes::tell_who(&mut connection, Doer::now()).await?;
            return Ok(HomeConnection { connection: Some(connection), shows: None });
        };
        let database = pool.connect_options().get_database().unwrap_or_default().to_owned();
        let at = At { audience: self.audience(), database };
        let connection = match preview.kept(&at).await {
            Some(connection) => connection,
            None => {
                let mut connection = pool.acquire().await?;
                preview.show(&at, &mut connection).await?;
                connection
            }
        };
        Ok(HomeConnection { connection: Some(connection), shows: Some((preview, at)) })
    }

    /// Says that a feature relies on these columns, so that [`missing_parts`](Self::missing_parts) watches them too.
    pub fn needs(&self, parts: &'static [Part]) {
        let mut needed = self.needed.write();
        if !needed.contains(&parts) {
            needed.push(parts);
        }
    }

    /// Says that every database has these tables from `feature`, although the AI can do with them what it wants. See
    /// [`made_by`].
    pub fn brings(&self, feature: &'static str, tables: impl FnOnce() -> HashSet<String>) {
        if !self.brought.read().contains_key(feature) {
            self.brought.write().insert(feature, tables());
        }
    }

    /// Says that people have a use for these tables, which the hub brings.
    pub fn shows(&self, tables: &'static [ForPeople]) {
        let mut all = self.for_people.write();
        if !tables.is_empty() && !all.contains(&tables) {
            all.push(tables);
        }
    }

    /// What people read about a table of the hub, if it is one for them.
    pub fn for_people(&self, table: &str) -> Option<&'static ForPeople> {
        self.for_people.read().iter().copied().flatten().find(|one| one.table == table)
    }

    /// Whether everybody has this table from the hub. All others were made by the AI, for what somebody wanted.
    pub fn is_from_hub(&self, table: &str) -> bool {
        // What people have added stays theirs, also if a migration has moved it.
        if self.says_more_about(table).is_some() {
            return false;
        }
        let needed = self.needed.read();
        let is_needed = needed.iter().copied().flatten().any(|(one, ..)| *one == table);
        let brought = self.brought.read();
        is_needed || brought.values().any(|tables| tables.contains(table)) || is_nobodys(table)
    }

    /// The table of the hub that this one says more about, see [`columns::details_of`].
    pub fn says_more_about<'a>(&self, table: &'a str) -> Option<&'a str> {
        table.strip_suffix(columns::DETAILS).filter(|table| self.is_from_hub(table))
    }

    /// The parts the server needs that are gone, such as `people.id`. Check this after changing the structure and
    /// bring back a restore point if it is not empty.
    pub async fn missing_parts(&self) -> Result<Vec<String>> {
        self.missing_parts_seen_by(&mut *self.connection().await?).await
    }

    /// Like [`missing_parts`](Self::missing_parts), but inside a transaction it also sees changes that are not
    /// committed yet, so that a bad one can still be taken back.
    pub async fn missing_parts_seen_by(&self, connection: &mut PgConnection) -> Result<Vec<String>> {
        let found: Vec<(String, String, String)> = sqlx::query_as(
            "select table_name::text, column_name::text, data_type::text from information_schema.columns
             where table_schema = 'public'",
        )
        .fetch_all(connection)
        .await?;
        let needed = self.needed.read();
        Ok(needed
            .iter()
            .copied()
            .flatten()
            .filter(|(table, column, kind)| !found.iter().any(|(t, c, k)| t == table && c == column && k == kind))
            .map(|(table, column, _)| format!("{table}.{column}"))
            .collect())
    }

    /// The days people were born, where somebody has said so.
    pub async fn birthdays(&self) -> Result<HashMap<Uuid, Date>> {
        let days: Vec<(Uuid, SqlDate)> = sqlx::query_as("select id, birthday from people where birthday is not null")
            .fetch_all(&mut *self.connection().await?)
            .await?;
        Ok(days.into_iter().map(|(id, day)| (id, day.to_jiff())).collect())
    }
}
