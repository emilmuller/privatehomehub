//! The home database: people and everything around them.
//!
//! It belongs to the AI, which may reshape it. Two things keep that safe: [`restore`] can bring back an earlier
//! version, and the server depends on as little of the shape as possible.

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
pub mod reads;
mod restore;
pub mod sql;
mod tables;
mod taking;
pub mod undo;

pub use activity::{Entry, Journal, there_since};
pub use assistant::{ASSISTANT, NAME as ASSISTANT_NAME};
pub use changes::PartOf;
pub use circles::Circles;
pub use doer::Doer;
pub use moving::{Moving, forget_about, may_move, move_between, own_tables, why_stays};
pub use origins::{Origin, Rests};
pub use place::time_zone_at;
pub use preview::{Applied, Draft, Preview};
pub use private::{Asking, Furnish, PrivateHome, PrivateHomes};
pub use restore::RestorePoints;
pub use tables::{ForPeople, Tables, made_by};
pub use taking::{bring, rename, take};

use std::{
    collections::{HashMap, HashSet},
    ops::{Deref, DerefMut},
    sync::{Arc, atomic::AtomicU64},
    time::Duration,
};

use hub_live::{Live, To};
use hub_protocol::Person;
use jiff::civil::Date;
use jiff_sqlx::Date as SqlDate;
use parking_lot::{Mutex, RwLock};
use sqlx::{Connection, PgConnection, PgPool, Postgres, migrate::Migrator, pool::PoolConnection};
use tokio::sync::OwnedRwLockReadGuard;
use uuid::Uuid;

#[derive(Debug, thiserror::Error)]
pub enum HomeError {
    #[error("there is no such restore point")]
    NoSuchRestorePoint,
    #[error("This restore point is from an older version of the hub and couldn't be updated. Nothing was changed")]
    OldRestorePoint,
    #[error("the tables of a feature are missing: {0:#}")]
    Feature(anyhow::Error),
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

#[derive(Clone)]
pub struct Home {
    pool: PgPool,
    needed: Arc<RwLock<Vec<&'static [Part]>>>,
    /// Tables that every database has, although the hub does not rely on them.
    brought: Arc<RwLock<HashMap<&'static str, HashSet<String>>>>,
    for_people: Arc<RwLock<Vec<&'static [ForPeople]>>>,
    in_use: restore::Gate,
    swaps: Arc<AtomicU64>,
    furnished: Arc<Mutex<tables::Furnished>>,
    /// Go on until the last copy of this is gone.
    _tasks: Arc<Tasks>,
}

/// Listens to the tables, and forgets old changes.
struct Tasks([tokio::task::JoinHandle<()>; 2]);

impl Drop for Tasks {
    fn drop(&mut self) {
        self.0.iter().for_each(|task| task.abort());
    }
}

/// A connection to the home database. No restore point is made while somebody holds one, so keep it only for as long
/// as it takes.
pub struct HomeConnection {
    /// None once it is closed.
    connection: Option<PoolConnection<Postgres>>,
    _in_use: OwnedRwLockReadGuard<()>,
    /// The preview that can be seen on it, with the name of the database. It gets the connection back.
    shows: Option<(Preview, String)>,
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
        if let (Some((preview, database)), Some(connection)) = (self.shows.take(), self.connection.take()) {
            preview.keep(database, connection);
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
const NEEDED: &[Part] =
    &[("entities", "id", "uuid"), ("entities", "kind", "text"), ("entities", "name", "text"), ("people", "id", "uuid")];

const FOR_PEOPLE: &[ForPeople] = &[
    ForPeople {
        table: "people",
        title: "People",
        about: "Everyone at home, with or without an account",
        kind: "person",
    },
    ForPeople {
        table: "places",
        title: "Places",
        about: "Your home and the places you have saved on the map",
        kind: "place",
    },
];

impl Home {
    /// Opens the database, creating or updating its first tables. Knows about its restore points, so that making one
    /// waits for whoever is using the database. `to` hears about it whenever something in the database changes.
    pub async fn open(pool: PgPool, restore_points: &RestorePoints, live: &Live, to: To) -> Result<Self> {
        hub_migrations::update(sqlx::migrate!(), &pool).await?;
        let mut connection = pool.acquire().await?;
        announce::give_voice(&mut connection).await?;
        activity::prepare(&mut connection).await?;
        // Where a place is shown is nothing that anybody wants to undo.
        changes::leave_out(&mut connection, &["place_uses"]).await?;
        drop(connection);
        let in_use = restore_points.in_use.clone();
        let listening = tokio::spawn(announce::listen(pool.clone(), live.clone(), to, in_use.clone()));
        let forgetting = tokio::spawn(changes::forget(pool.clone(), in_use.clone()));
        let needed = Arc::new(RwLock::new(vec![NEEDED, place::NEEDED]));
        let home = Self {
            pool,
            needed,
            brought: Arc::default(),
            for_people: Arc::default(),
            in_use,
            swaps: restore_points.swaps.clone(),
            furnished: Arc::default(),
            _tasks: Arc::new(Tasks([listening, forgetting])),
        };
        home.shows(FOR_PEOPLE);
        home.brings("hub-home", || made_by(sqlx::migrate!().iter().map(|migration| migration.sql.as_str())));
        for part in home.missing_parts().await? {
            tracing::error!("The home database has changed in a way the server cannot work with: {part} is missing");
        }
        Ok(home)
    }

    /// Creates or updates the tables of a feature. `list` is the table in which it keeps track of what it has done:
    /// every feature has its own, because each would otherwise take the others' entries for mistakes.
    pub async fn update(&self, migrations: Migrator, list: &'static str) -> Result<()> {
        let mut connection = self.pool.acquire().await?;
        // Whoever needs it first did not want anything of this.
        changes::tell_who(&mut connection, None).await?;
        hub_migrations::update_with_list(migrations, list, &mut connection).await?;
        announce::give_voice(&mut connection).await
    }

    /// Lets new tables tell the apps when they change. Call it in the same transaction that made them.
    pub async fn announce_new_tables(&self, connection: &mut PgConnection) -> Result<()> {
        announce::give_voice(connection).await
    }

    /// Keeps these columns out of the search, or a whole table if the column is `*`. For what nobody would look for, and
    /// for what changes all the time, because everything that can be found is read again whenever it changes.
    pub async fn leave_out_of_search(&self, parts: &[(&str, &[&str])]) -> Result<()> {
        let mut connection = self.connection().await?;
        for (table, columns) in parts {
            announce::leave_out(&mut connection, table, columns).await?;
        }
        Ok(())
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
    ///
    /// While a restore point is made or brought back, nobody can connect for a moment. This waits until that is over.
    pub async fn connection(&self) -> Result<HomeConnection> {
        let _in_use = self.in_use.clone().read_owned().await;
        let Some(preview) = Preview::shown() else {
            let mut connection = self.connect().await?;
            changes::tell_who(&mut connection, Doer::now()).await?;
            return Ok(HomeConnection { connection: Some(connection), _in_use, shows: None });
        };
        let database = self.database();
        let connection = match preview.kept(&database).await {
            Some(connection) => connection,
            None => {
                let mut connection = self.connect().await?;
                preview.show(&database, &mut connection).await?;
                connection
            }
        };
        Ok(HomeConnection { connection: Some(connection), _in_use, shows: Some((preview, database)) })
    }

    async fn connect(&self) -> Result<PoolConnection<Postgres>> {
        const TRIES: u32 = 100;
        for _ in 1..TRIES {
            match self.pool.acquire().await {
                Err(sqlx::Error::Database(error)) if is_restoring(error.code().as_deref()) => {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
                other => return Ok(other?),
            }
        }
        Ok(self.pool.acquire().await?)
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

    /// Whether every database has this table from the hub. All others were made by the AI, for what somebody wanted.
    pub fn is_from_hub(&self, table: &str) -> bool {
        let needed = self.needed.read();
        let is_needed = needed.iter().copied().flatten().any(|(one, ..)| *one == table);
        let brought = self.brought.read();
        // Each feature keeps a list of what it has done, and calls it something like `_calendar_migrations`.
        is_needed || brought.values().any(|tables| tables.contains(table)) || table.starts_with('_')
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

    /// Adds a person, or makes sure one with this id exists.
    pub async fn ensure_person(&self, id: Uuid, name: &str) -> Result<Person> {
        let mut connection = self.connection().await?;
        let mut tx = connection.begin().await?;
        sqlx::query("insert into entities (id, kind, name) values ($1, 'person', $2) on conflict (id) do nothing")
            .bind(id)
            .bind(name)
            .execute(&mut *tx)
            .await?;
        sqlx::query("insert into people (id) values ($1) on conflict (id) do nothing")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        let name = sqlx::query_scalar("select name from entities where id = $1").bind(id).fetch_one(&mut *tx).await?;
        tx.commit().await?;
        Ok(Person { id, name })
    }

    /// Calls the people it knows by these names. The others stay unknown.
    pub async fn rename_people(&self, people: &[Person]) -> Result<()> {
        let (ids, names): (Vec<Uuid>, Vec<&str>) =
            people.iter().map(|person| (person.id, person.name.as_str())).unzip();
        sqlx::query(
            "update entities set name = new.name, updated_at = now()
             from unnest($1::uuid[], $2::text[]) new (id, name)
             where entities.id = new.id and entities.name <> new.name
               and exists (select from people where people.id = new.id)",
        )
        .bind(ids)
        .bind(names)
        .execute(&mut *self.connection().await?)
        .await?;
        Ok(())
    }

    /// Takes their connections to everything else along, but nothing that they were connected to.
    pub async fn remove_person(&self, id: Uuid) -> Result<()> {
        sqlx::query("delete from entities where id = $1 and exists (select from people where id = $1)")
            .bind(id)
            .execute(&mut *self.connection().await?)
            .await?;
        Ok(())
    }

    pub async fn person(&self, id: Uuid) -> Result<Option<Person>> {
        let row: Option<(Uuid, String)> =
            sqlx::query_as("select e.id, e.name from people p join entities e on e.id = p.id where p.id = $1")
                .bind(id)
                .fetch_optional(&mut *self.connection().await?)
                .await?;
        Ok(row.map(|(id, name)| Person { id, name }))
    }

    /// The days people were born, where somebody has said so.
    pub async fn birthdays(&self) -> Result<HashMap<Uuid, Date>> {
        let days: Vec<(Uuid, SqlDate)> = sqlx::query_as("select id, birthday from people where birthday is not null")
            .fetch_all(&mut *self.connection().await?)
            .await?;
        Ok(days.into_iter().map(|(id, day)| (id, day.to_jiff())).collect())
    }

    pub async fn people(&self) -> Result<Vec<Person>> {
        let rows: Vec<(Uuid, String)> =
            sqlx::query_as("select e.id, e.name from people p join entities e on e.id = p.id order by e.name, e.id")
                .fetch_all(&mut *self.connection().await?)
                .await?;
        Ok(rows.into_iter().map(|(id, name)| Person { id, name }).collect())
    }
}

/// Whether PostgreSQL refused a connection because the database is being copied or swapped.
fn is_restoring(code: Option<&str>) -> bool {
    // Not accepting connections, disconnected by the administrator, and not there between two renames.
    matches!(code, Some("55000" | "57P01" | "3D000"))
}
