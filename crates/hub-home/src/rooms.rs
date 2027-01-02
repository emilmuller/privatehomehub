//! Rooms are where programs run that nobody has checked: the SQL of the AI, and its pages.
//!
//! **A room** is a database of its own that holds a copy of what one audience can see, and nothing else, see [`Room`].
//! Row-level security would hide the rows of others as well, but not that they exist: query plans, unique values, the time
//! that something takes, all of that tells. In a room there is nothing to tell. Whatever somebody builds there, such as a
//! function that writes down all it sees, only ever sees that.
//!
//! **What changes in the hub's database** is noted by a trigger on every table: which row, and who sees it. Before somebody
//! uses a room, it gets the rows that have changed since it was last used. So it is never behind, and nobody has to listen.
//!
//! **What changes in a room** is written down row by row and taken back, see [`Home::keeps`]. The hub then makes the same
//! changes in its own database with the login of that audience, or none of them. The room gets them the same way as all others.
//! What a room says is never trusted: it can write down whatever it wants, and PostgreSQL decides what this login may do.
//!
//! **What somebody's assistant makes**, such as a table for the garden, is only words and JSON in the hub's database, see
//! [`made`]. It is real in the room, and in every room that takes its place.

mod made;

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    ops::{Deref, DerefMut},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
    time::{Duration, Instant},
};

use futures::future::BoxFuture;
use hub_live::Live;
use hub_postgres::{Database, deleted, quote_name, quote_text};
use hub_protocol::data::{BroughtData, DataCopy};
use serde_json::value::RawValue;
use sqlx::{AssertSqlSafe, Connection, PgConnection, PgPool, Postgres, Transaction, postgres::PgConnectOptions};
use tokio::sync::{Mutex, OnceCell};
use uuid::Uuid;

pub(crate) use made::{FUNCTIONS, KEEPS, TABLES};

use crate::{
    Doer, Home, HomeError, Place, Preview, Result, Tasks,
    changes::{keep_all, tell_whose},
    columns,
    moving::{self, BUSY, Tie, WHO, is_overtaken},
    origins,
    preview::fits_in,
    shared::{EVERYBODY, unshare},
    someone::{follow_turned, know},
    sql,
    taking::{self, Shape},
    undo::{self, Change, Recorded, Recording},
};

/// The hub's database, and whoever owns its tables.
const HUB: &str = "hub";
const HUB_OWNER: &str = "hub_owner";

/// Whoever owns the tables in all rooms. Only the hub connects with it, to make what they begin with.
const OWNER: &str = "hub_rooms";
const TEMPLATE: &str = "rooms_template";

/// For how long the hub's database notes what has changed. A room that was not used for longer starts again.
const NOTED: Duration = Duration::from_secs(60 * 60);
/// A room is a few megabytes and some connections, and can be made again in a moment.
const UNUSED: Duration = Duration::from_secs(20 * 60);
/// How long somebody can go on in a room that is closed.
const TO_FINISH: Duration = Duration::from_secs(30);
/// How long rooms from before stay there after the start. PostgreSQL writes everything to the disk when it deletes a
/// database, and that is slow while the hub starts.
const SETTLES: Duration = Duration::from_secs(30);
/// With more than that, starting again is faster.
const MOST_CHANGES: i64 = 5000;

async fn run(connection: &mut PgConnection, statement: impl Into<String>) -> Result<()> {
    // Every name goes through quote_name.
    sqlx::raw_sql(AssertSqlSafe(statement.into())).execute(connection).await?;
    Ok(())
}

/// Returns the lasting password of a login, making one up when it is new.
type Password = dyn Fn(&str) -> sqlx::Result<String> + Send + Sync;

/// The hub's database, and a room for whoever needs one. Cheap to clone.
///
/// Whoever holds this can reach what is private to anyone, so only ever pass on the [`Home`] of whoever a piece of work is for.
#[derive(Clone)]
pub struct Rooms(Arc<Building>);

struct Building {
    admin: PgConnectOptions,
    password: Box<Password>,
    /// The hub's database, with the login that owns the tables.
    owner: Home,
    template: Arc<Template>,
    /// Leads nowhere. Every database of a room has its own connections.
    nowhere: PgPool,
    /// One login for each audience, and none for those that were deleted.
    logins: Mutex<HashMap<Uuid, Option<PgPool>>>,
    open: Mutex<HashMap<Uuid, Home>>,
    _tasks: Tasks,
}

type Furnish = dyn Fn(Home) -> BoxFuture<'static, anyhow::Result<()>> + Send + Sync;

/// The database that every room begins as a copy of. Nobody is connected to it, or PostgreSQL would not copy it.
struct Template {
    admin: PgConnectOptions,
    password: String,
    /// Whatever makes the same tables says the same here.
    made_by: String,
    furnish: Box<Furnish>,
    /// Once it is there.
    shape: OnceCell<Arc<HubShape>>,
}

/// The tables in which each row is something with an id of its own. Elsewhere an `id` can be a text, or say which thing
/// somebody has noted something about.
async fn with_ids(hub: &mut PgConnection) -> Result<HashSet<String>> {
    let with_id =
        "select c.relname::text from pg_class c join pg_constraint k on k.conrelid = c.oid and k.contype = 'p'
        join pg_attribute a on a.attrelid = c.oid and a.attname = 'id' and k.conkey = array[a.attnum]
        where c.relnamespace = 'public'::regnamespace and a.atttypid = 'uuid'::regtype";
    let with_id: Vec<String> = sqlx::query_scalar(with_id).fetch_all(hub).await?;
    Ok(with_id.into_iter().collect())
}

/// How the tables of the hub are made in every room.
struct HubShape {
    shape: Shape,
    /// What they are called.
    tables: Vec<String>,
    /// Rooms with a lower number are from before the hub started, and nobody is in there.
    first_room: u32,
}

/// What one audience can see, for programs that nobody has checked.
pub struct Room {
    pub(crate) audience: Uuid,
    login: String,
    admin: PgConnectOptions,
    password: String,
    hub_shape: Arc<HubShape>,
    /// The hub's database, with the login of this audience.
    hub: Home,
    /// The same for whoever owns the tables, for what is about several audiences.
    owner: Home,
    /// Whoever brings the room up to date holds this. None while the room is closed.
    now: Mutex<Option<Now>>,
    /// Once everything that this audience saw is deleted, nobody opens it again.
    is_removed: AtomicBool,
    /// The number of its next database.
    next: AtomicU32,
}

/// The database that is the room now, and what it knows of.
struct Now {
    name: String,
    pool: PgPool,
    /// For programs that nobody has checked.
    for_programs: PgPool,
    /// What was finished in the hub's database when the room was brought up to date.
    snapshot: String,
    at: Instant,
    /// What the assistant has made.
    made: Shape,
    /// The columns that somebody has removed from that, as JSON.
    gone: String,
    /// What refers to tables of the hub from there.
    ties: Vec<Tie>,
}

/// How to connect to a room.
pub(crate) struct Ways {
    pub usual: PgPool,
    /// Whatever a program sets on one of these is gone afterwards.
    pub for_programs: PgPool,
}

/// What it was like before a program changed something.
pub struct Begun {
    recording: Recording,
    room: Option<RoomBefore>,
}

struct RoomBefore {
    /// What the room knew of the hub's database.
    snapshot: String,
    fingerprint: String,
}

impl Begun {
    /// What it has changed until now. None if that is more than somebody can look at.
    pub async fn so_far(&self, tx: &mut PgConnection) -> Result<Option<Recorded>> {
        Ok(self.recording.so_far(tx).await?)
    }
}

impl Rooms {
    /// Opens the hub's database. `furnish` makes the tables of the features, and is done again for what every room begins
    /// with, unless `made_by` is the same as the last time. `live` hears of whatever changes.
    pub async fn open<F: Future<Output = anyhow::Result<()>> + Send + 'static>(
        admin: &PgConnectOptions,
        password: impl Fn(&str) -> sqlx::Result<String> + Send + Sync + 'static,
        live: &Live,
        made_by: &str,
        furnish: impl Fn(Home) -> F + Send + Sync + 'static,
    ) -> Result<Self> {
        let administrator = PgPool::connect_with(admin.clone()).await?;
        let secret = password(HUB_OWNER)?;
        let database = Database { name: HUB, role: HUB_OWNER, password: &secret, max_connections: 20 };
        database.ensure(&administrator).await?;
        let owner = Home::open(database.pool(admin), live).await?;
        furnish(owner.clone()).await.map_err(HomeError::Feature)?;

        administrator.close().await;
        let secret = password(OWNER)?;
        let nowhere = template(&secret).pool(admin);
        nowhere.close().await;
        let template = Arc::new(Template {
            admin: admin.clone(),
            password: secret,
            made_by: made_by.to_owned(),
            furnish: Box::new(move |home| Box::pin(furnish(home))),
            shape: OnceCell::new(),
        });
        // The hub can start without it, and whoever needs a room before it is there waits for it.
        let making = template.clone();
        let making = tokio::spawn(async move {
            let first_room = match making.shape().await {
                Ok(shape) => shape.first_room,
                Err(error) => {
                    tracing::error!("Nobody can have a room for the programs of their assistant yet: {error}");
                    return;
                }
            };
            tokio::time::sleep(SETTLES).await;
            if let Err(error) = making.clear_before(first_room).await {
                tracing::warn!("The rooms from before the start are still there: {error}");
            }
        });
        Ok(Self(Arc::new(Building {
            admin: admin.clone(),
            password: Box::new(password),
            owner,
            template,
            nowhere,
            logins: Mutex::default(),
            open: Mutex::default(),
            _tasks: Tasks(vec![making]),
        })))
    }

    /// The hub's database as this audience sees it. Whoever calls this has made sure that it is for somebody who belongs to
    /// it.
    pub async fn seen_by(&self, audience: Uuid) -> Result<Home> {
        let place = Place::Seen { by: audience, rooms: Some(self.clone()) };
        Ok(Home { pool: self.login(audience).await?, place, ..self.0.owner.clone() })
    }

    async fn login(&self, audience: Uuid) -> Result<PgPool> {
        let Building { admin, owner, logins, password, .. } = &*self.0;
        let mut logins = logins.lock().await;
        match logins.get(&audience) {
            Some(Some(pool)) => return Ok(pool.clone()),
            Some(None) => return Err(deleted().into()),
            None => {}
        }
        let login = login(audience);
        let max_connections = if audience == EVERYBODY { 20 } else { 12 };
        let secret = password(&login)?;
        let database = Database { name: HUB, role: &login, password: &secret, max_connections };
        let administrator = PgPool::connect_with(admin.clone()).await?;
        database.ensure(&administrator).await?;
        let name = quote_name(&login);
        let grant = format!(
            "grant connect, temporary on database {HUB} to {name}; grant {name} to {HUB_OWNER} with inherit false, set true"
        );
        run(&mut *administrator.acquire().await?, grant).await?;
        administrator.close().await;
        sqlx::query(
            "insert into hub.logins (login, writes, reads) values ($1::name, $2, array[$2]) on conflict do nothing",
        )
        .bind(&login)
        .bind(audience)
        .execute(&mut *owner.connection().await?)
        .await?;
        let pool = database.pool(admin);
        logins.insert(audience, Some(pool.clone()));
        Ok(pool)
    }

    /// Whose things this audience can say more about, besides those of the family: the circles that somebody is in.
    pub(crate) async fn set_known(&self, audience: Uuid, circles: &[Uuid]) -> Result<()> {
        let mut known = vec![EVERYBODY];
        known.extend(circles);
        known.sort();
        let set = sqlx::query("update hub.logins set knows = $2 where writes = $1 and knows <> $2")
            .bind(audience)
            .bind(known)
            .execute(&mut *self.0.owner.connection().await?)
            .await?;
        // What is in a room was right for the others.
        if set.rows_affected() > 0 { self.close(audience).await } else { Ok(()) }
    }

    /// Brings over what these people had in a database of their own, before the first public version. This can go once no such
    /// hub is left. Doing it again adds nothing.
    pub async fn bring_former(&self, former: &PgPool, audience: Uuid, circles: &[Uuid]) -> Result<BroughtData> {
        let home = self.seen_by(audience).await?;
        if audience != EVERYBODY {
            self.set_known(audience, circles).await?;
        }
        let copy = taking::take_former(former).await?;
        let brought = taking::bring(&home, &copy).await?;
        origins::bring_former(&home, former).await?;
        // The calendars that everyone begins with were among it.
        home.is_new_to("calendar").await?;
        Ok(brought)
    }

    /// Whether this audience has ever had anything.
    pub async fn is_known(&self, audience: Uuid) -> Result<bool> {
        let known = "select exists (select from hub.logins where writes = $1)";
        Ok(sqlx::query_scalar(known).bind(audience).fetch_one(&mut *self.0.owner.connection().await?).await?)
    }

    /// Deletes everything that this audience sees, and its room. This cannot be undone.
    pub async fn remove(&self, audience: Uuid) -> Result<()> {
        assert_ne!(audience, EVERYBODY, "the family stays");
        let home = self.0.open.lock().await.remove(&audience);
        if let Some(Home { place: Place::Room(room), .. }) = home {
            let now = {
                let mut now = room.now.lock().await;
                room.is_removed.store(true, Ordering::Relaxed);
                now.take()
            };
            if let Some(now) = now {
                remove(room.admin.clone(), now).await?;
            }
        }
        let mut logins = self.0.logins.lock().await;
        if let Some(Some(pool)) = logins.insert(audience, None) {
            pool.close().await;
        }
        let mut connection = self.0.owner.connection().await?;
        let mut tx = connection.begin().await?;
        sqlx::query("select hub.remove($1)").bind(audience).execute(&mut *tx).await?;
        tx.commit().await?;
        let mut admin = PgConnection::connect_with(&self.0.admin).await?;
        // Those before the last one can still be on their way out.
        let rooms: Vec<String> =
            sqlx::query_scalar("select datname::text from pg_database where datname ~ format('^%s_[0-9]+$', $1::text)")
                .bind(room_login(audience))
                .fetch_all(&mut admin)
                .await?;
        for room in rooms {
            drop_database(&mut admin, &room).await?;
        }
        // The names consist of a word and a hexadecimal number.
        for role in [login(audience), room_login(audience)] {
            let is_there: bool = sqlx::query_scalar("select exists (select from pg_roles where rolname = $1)")
                .bind(&role)
                .fetch_one(&mut admin)
                .await?;
            if is_there {
                run(&mut admin, format!("revoke all on database {HUB} from {role}; drop role {role}")).await?;
            }
        }
        Ok(admin.close().await?)
    }

    /// The room of this audience. Its [`Home::connection`] is up to date with the hub's database.
    pub(crate) async fn room(&self, audience: Uuid) -> Result<Home> {
        let Building { admin, owner, template, nowhere, password, open, .. } = &*self.0;
        let hub_shape = template.shape().await?;
        let mut open = open.lock().await;
        if let Some(home) = open.get(&audience) {
            return Ok(home.clone());
        }
        let login = room_login(audience);
        let room = Room {
            audience,
            password: password(&login)?,
            login,
            admin: admin.clone(),
            next: AtomicU32::new(hub_shape.first_room),
            hub_shape,
            hub: Home {
                pool: self.login(audience).await?,
                place: Place::Seen { by: audience, rooms: None },
                ..owner.clone()
            },
            owner: owner.clone(),
            now: Mutex::default(),
            is_removed: AtomicBool::default(),
        };
        let home = Home {
            pool: nowhere.clone(),
            place: Place::Room(Arc::new(room)),
            _tasks: Arc::new(Tasks::none()),
            ..owner.clone()
        };
        open.insert(audience, home.clone());
        Ok(home)
    }

    /// Deletes the database of the room. Nothing is lost, and whoever needs it next gets a new one.
    pub async fn close(&self, audience: Uuid) -> Result<()> {
        let home = self.0.open.lock().await.get(&audience).cloned();
        let Some(Home { place: Place::Room(room), .. }) = home else { return Ok(()) };
        // Whoever asks for this can be in there themselves, so nobody waits for them.
        if let Some(now) = room.now.lock().await.take() {
            tokio::spawn(remove(room.admin.clone(), now));
        }
        Ok(())
    }

    /// Lets go of what rooms no longer need. Those that nobody has used for a while are closed.
    pub async fn tidy(&self) -> Result<()> {
        sqlx::query("delete from hub.touched where at < now() - $1::int * interval '1 second' * 2")
            .bind(NOTED.as_secs() as i32)
            .execute(&mut *self.0.owner.connection().await?)
            .await?;
        let mut unused = Vec::new();
        for (audience, home) in &*self.0.open.lock().await {
            let Place::Room(room) = &home.place else { continue };
            if room.now.try_lock().is_ok_and(|now| now.as_ref().is_some_and(|now| now.at.elapsed() > UNUSED)) {
                unused.push(*audience);
            }
        }
        for audience in unused {
            self.close(audience).await?;
        }
        Ok(())
    }
}

impl Home {
    /// What this audience sees, for a command next to a hub that may be running. It only connects to what the hub has set
    /// up. Setting it up once more would get in the way of the hub, and end the rooms that somebody is in.
    pub fn beside(
        admin: &PgConnectOptions,
        password: impl Fn(&str) -> sqlx::Result<String>,
        audience: Uuid,
    ) -> Result<Self> {
        let login = login(audience);
        let secret = password(&login)?;
        let database = Database { name: HUB, role: &login, password: &secret, max_connections: 20 };
        Ok(Self {
            pool: database.pool(admin),
            needed: Arc::default(),
            brought: Arc::default(),
            for_people: Arc::default(),
            unkept: Arc::default(),
            place: Place::Seen { by: audience, rooms: None },
            _tasks: Arc::new(Tasks::none()),
        })
    }

    /// Whether a hub has set up its database there.
    pub async fn is_set_up(administrator: &PgPool) -> Result<bool> {
        let is_there = "select exists (select from pg_database where datname = $1)";
        Ok(sqlx::query_scalar(is_there).bind(HUB).fetch_one(administrator).await?)
    }
}

impl Template {
    /// How its tables are made. The first one who asks makes it, if it is not there yet.
    async fn shape(&self) -> Result<Arc<HubShape>> {
        // It is the hub that does this, and it is real, whatever the one who needs it first is doing.
        let make = || Doer::nobody(Preview::none(self.make()));
        Ok(self.shape.get_or_try_init(make).await?.clone())
    }

    async fn make(&self) -> Result<Arc<HubShape>> {
        let administrator = PgPool::connect_with(self.admin.clone()).await?;
        let first_room = rooms(&mut *administrator.acquire().await?).await?;
        let first_room = first_room.iter().map(|(_, number)| number + 1).max().unwrap_or_default();
        // Making it takes hundreds of statements, and after most starts it would only be the same again.
        let made_by = "select shobj_description(oid, 'pg_database') from pg_database where datname = $1";
        let made_by: Option<Option<String>> =
            sqlx::query_scalar(made_by).bind(TEMPLATE).fetch_optional(&administrator).await?;
        let is_the_same = made_by.flatten().as_ref() == Some(&self.made_by);
        if !is_the_same {
            drop_database(&mut *administrator.acquire().await?, TEMPLATE).await?;
        }
        let database = template(&self.password);
        database.ensure(&administrator).await?;
        let may = format!(
            "alter database {TEMPLATE} set synchronous_commit = off; \
             grant set on parameter session_replication_role to {OWNER}"
        );
        run(&mut *administrator.acquire().await?, may).await?;
        let pool = database.pool(&self.admin);
        if !is_the_same {
            let home = Home::open(pool.clone(), &Live::default()).await?;
            (self.furnish)(home).await.map_err(HomeError::Feature)?;
            empty(&pool).await?;
        }
        let shape = taking::shape(&mut *pool.acquire().await?, &[]).await?;
        pool.close().await;
        if !is_the_same {
            let note = format!("comment on database {TEMPLATE} is {}", quote_text(&self.made_by));
            run(&mut *administrator.acquire().await?, note).await?;
        }
        administrator.close().await;
        let tables = shape.tables.iter().map(|table| table.name.clone()).collect();
        Ok(Arc::new(HubShape { tables, shape, first_room }))
    }

    async fn clear_before(&self, first_room: u32) -> Result<()> {
        let mut admin = PgConnection::connect_with(&self.admin).await?;
        for (name, _) in rooms(&mut admin).await?.into_iter().filter(|(_, number)| *number < first_room) {
            drop_database(&mut admin, &name).await?;
        }
        Ok(admin.close().await?)
    }
}

/// The databases of all rooms, with their numbers.
async fn rooms(admin: &mut PgConnection) -> Result<Vec<(String, u32)>> {
    let names = "select datname::text from pg_database where datname ~ '^room_[0-9a-f]{14}_[0-9]+$'";
    let names: Vec<String> = sqlx::query_scalar(names).fetch_all(admin).await?;
    let number = |name: &str| name.rsplit('_').next().and_then(|number| number.parse().ok());
    Ok(names.into_iter().filter_map(|name| number(&name).map(|number| (name, number))).collect())
}

fn template(password: &str) -> Database<'_> {
    Database { name: TEMPLATE, role: OWNER, password, max_connections: 10 }
}

/// Leaves only the tables there, without any rows, the way every room begins.
async fn empty(pool: &PgPool) -> Result<()> {
    let mut connection = pool.acquire().await?;
    unshare(&mut connection).await?;
    run(&mut connection, FUNCTIONS).await?;
    let tables: Vec<String> = sqlx::query_scalar(
        "select format('%I.%I', schemaname, tablename) from pg_tables where schemaname = 'public' and tablename not like '\\_%'",
    )
    .fetch_all(&mut *connection)
    .await?;
    run(&mut connection, format!("truncate {} cascade; grant all on schema public to {OWNER}", tables.join(", "))).await
}

fn login(audience: Uuid) -> String {
    format!("sees_{}", short(audience))
}

fn room_login(audience: Uuid) -> String {
    format!("room_{}", short(audience))
}

/// The end of an id is random.
fn short(id: Uuid) -> String {
    let id = id.simple().to_string();
    id[id.len() - 14..].into()
}

/// Whoever is still in there has a moment to finish what they do.
async fn remove(admin: PgConnectOptions, Now { name, pool, for_programs, .. }: Now) -> Result<()> {
    let _ = tokio::time::timeout(TO_FINISH, futures::future::join(pool.close(), for_programs.close())).await;
    let mut admin = PgConnection::connect_with(&admin).await?;
    drop_database(&mut admin, &name).await
}

async fn drop_database(admin: &mut PgConnection, name: &str) -> Result<()> {
    run(admin, format!("drop database if exists {} with (force)", quote_name(name))).await
}

/// The columns of a table of the hub that can be written. A room does not say who sees what is in it.
const COLUMNS: &str = "select string_agg(quote_ident(attname), ', ' order by attnum) from pg_attribute
    where attrelid = to_regclass(format('public.%I', $1::text)) and attnum > 0 and not attisdropped and attgenerated = ''
      and attname <> 'seen_by'";

/// The same columns with what stands in them. Of somebody whom others have added, a room only has the name, and says that
/// they stand in there. Otherwise a birthday of the family would be in the calendars of everybody at home as well.
const VALUES: &str = "select string_agg(case
            when c.relname <> all($2) or a.attname in ('id', 'kind', 'name', 'at_home')
                or c.relname = 'entities' and a.attname <> 'attributes' then quote_ident(a.attname)
            else format('case when seen_by = (select hub.writes()) then %1$I else %2$s end as %1$I', a.attname, case
                when a.attname <> 'stands_in' then coalesce(pg_get_expr(d.adbin, d.adrelid), 'null')
                when c.relname = 'people' then 'not at_home'
                else 'true' end)
        end, ', ' order by a.attnum)
    from pg_class c join pg_attribute a on a.attrelid = c.oid
        left join pg_attrdef d on d.adrelid = c.oid and d.adnum = a.attnum
    where c.oid = to_regclass(format('public.%I', $1::text)) and a.attnum > 0 and not a.attisdropped
      and a.attgenerated = '' and a.attname <> 'seen_by'";

/// The tables where somebody also sees what others have.
pub const WITH_OTHERS: [&str; 3] = ["entities", "people", "organizations"];

/// Every table that some people have, for whoever looks at all of them without knowing any.
pub struct AllTables {
    pub home: Home,
    /// What to read a table from instead, by its name.
    from: HashMap<&'static str, String>,
}

impl AllTables {
    /// What to write after `from`. Of what others have, there is only the name, like in a room.
    pub fn from(&self, table: &str) -> String {
        self.from.get(table).cloned().unwrap_or_else(|| quote_name(table))
    }

    /// Whether a column belongs to the hub itself. A room does not have these.
    pub fn is_for_the_hub(&self, column: &str) -> bool {
        column == "seen_by" && self.home.as_room().is_err()
    }
}

/// The key of a row as JSON, in the text that PostgreSQL wrote.
type Key = BTreeMap<String, Box<RawValue>>;

impl Room {
    /// Brings what has changed since the last time, and returns how to connect.
    ///
    /// It goes on when whoever needs it stops waiting, such as an app that is closed. The next one would only begin again,
    /// and something half done would be in the way.
    pub(crate) fn refresh(self: &Arc<Self>) -> BoxFuture<'static, Result<Ways>> {
        let room = self.clone();
        Box::pin(async move {
            // It is the hub that does this, and it is real, whatever the one who needs it is doing.
            let done = tokio::spawn(async move { Doer::nobody(Preview::none(room.catch_up())).await }).await;
            done.unwrap_or_else(|error| match error.try_into_panic() {
                Ok(panic) => std::panic::resume_unwind(panic),
                // The hub stops.
                Err(_) => Err(HomeError::NoRoom),
            })
        })
    }

    async fn catch_up(&self) -> Result<Ways> {
        const ROUNDS: u32 = 10;
        let mut now = self.now.lock().await;
        if self.is_removed.load(Ordering::Relaxed) {
            return Err(HomeError::NoRoom);
        }
        for _ in 0..ROUNDS {
            let is_something_gone = match &mut *now {
                Some(now) => match self.bring(now).await {
                    Ok(Brought::All { is_something_gone }) => Some(is_something_gone),
                    Ok(Brought::TooMuch) => None,
                    Err(error) => {
                        tracing::warn!("A room starts again, because it could not be brought up to date: {error}");
                        None
                    }
                },
                None => None,
            };
            let is_something_gone = match is_something_gone {
                Some(is_gone) => is_gone,
                None => {
                    if let Some(old) = now.replace(self.fill().await?) {
                        tokio::spawn(remove(self.admin.clone(), old));
                    }
                    true
                }
            };
            let now = now.as_ref().expect("it was just made");
            if !is_something_gone || now.ties.is_empty() || !self.let_go(now).await? {
                break;
            }
        }
        let now = now.as_ref().expect("it was just made");
        Ok(Ways { usual: now.pool.clone(), for_programs: now.for_programs.clone() })
    }

    /// Deletes what the assistant has noted about something that is gone, the way it wanted it. Returns whether there was
    /// anything.
    async fn let_go(&self, now: &Now) -> Result<bool> {
        let mut here = now.pool.acquire().await?;
        let mut here = here.begin().await?;
        // What others have, or had. Whoever has noted something about it keeps that, see `hub.know`.
        let hidden = "select id from hub.known where seen_by = hub.writes() and id not in (select id from entities)";
        let hidden: Vec<Uuid> = sqlx::query_scalar(hidden).fetch_all(&mut *self.hub.connection().await?).await?;
        let begun = Begun { recording: undo::record(&mut here).await?, room: Some(now.before(&mut here).await?) };
        let turned = follow_turned(&mut here).await?;
        if made::let_go(&mut here, &now.ties, &hidden).await? + turned == 0 {
            return Ok(false);
        }
        // If somebody was faster, it is done again with what is there then.
        if let Ok(mut hub) = self.keep(&mut here, begun, false).await? {
            moving::forget_notes(&mut hub).await?;
            let _ = Kept::by(hub).await?;
        }
        here.rollback().await?;
        Ok(true)
    }

    async fn begin(&self, tx: &mut PgConnection) -> Result<Option<RoomBefore>> {
        match &*self.now.lock().await {
            Some(now) => now.before(tx).await.map(Some),
            // Somebody has closed the room, and whoever is still in there finds out at the end.
            None => Ok(None),
        }
    }

    async fn bring(&self, now: &mut Now) -> Result<Brought> {
        if now.at.elapsed() >= NOTED {
            return Ok(Brought::TooMuch);
        }
        let at = Instant::now();
        let mut hub = self.hub.connection().await?;
        // Everything below is as it was at one moment.
        let mut there = hub.begin_with("begin isolation level repeatable read read only").await?;
        let snapshot: String = sqlx::query_scalar("select pg_current_snapshot()::text").fetch_one(&mut *there).await?;
        if now.snapshot == snapshot {
            return Ok(Brought::All { is_something_gone: false });
        }
        let changed: Vec<(String, String)> =
            sqlx::query_as("select tab, key::text from hub.touched_since($1::text::pg_snapshot) limit $2")
                .bind(&now.snapshot)
                .bind(MOST_CHANGES + 1)
                .fetch_all(&mut *there)
                .await?;
        if changed.len() as i64 > MOST_CHANGES || changed.iter().any(|(_, key)| key == "{}") {
            return Ok(Brought::TooMuch);
        }
        let mut is_something_gone = false;
        if !changed.is_empty() {
            let mut here = now.pool.acquire().await?;
            let mut here = here.begin().await?;
            if changed.iter().any(|(table, _)| table == "hub.made") {
                let (made, gone) = made::shape(&mut there).await?;
                if !now.made.without(&made).is_empty() {
                    return Ok(Brought::TooMuch);
                }
                if !made::build(&mut here, &self.hub_shape.shape, &now.made, &made).await?.is_empty() {
                    return Ok(Brought::TooMuch);
                }
                now.ties = made::ties_to_hub(&mut here, &self.hub_shape.shape).await?;
                (now.made, now.gone) = (made, gone);
            }
            let is_new = changed.iter().any(|(table, _)| table == "hub.made");
            is_something_gone = self.bring_rows(&mut here, &mut there, &now.made, changed).await?;
            if is_new {
                made::count_on(&mut here, &self.hub_shape.shape, &now.made).await?;
            }
            here.commit().await?;
        }
        there.commit().await?;
        (now.snapshot, now.at) = (snapshot, at);
        Ok(Brought::All { is_something_gone })
    }

    /// New ids for what somebody else has already in this hub, such as when two people bring the same copy.
    pub(crate) async fn taken(&self, copy: &DataCopy) -> Result<HashMap<Uuid, Uuid>> {
        #[derive(serde::Deserialize)]
        struct Row {
            id: Uuid,
        }
        let mut taken = HashMap::new();
        let with_id = with_ids(&mut *self.owner.connection().await?).await?;
        for table in copy.tables.iter().filter(|table| with_id.contains(&table.name)) {
            let ids = table.rows.iter().filter_map(|row| serde_json::from_str(row.get()).ok()).map(|row: Row| row.id);
            let ids: Vec<Uuid> = ids.collect();
            if ids.is_empty() {
                continue;
            }
            let there = format!("select id from public.{} where id = any($1)", quote_name(&table.name));
            let there = async |home: &Home| -> Result<HashSet<Uuid>> {
                let query = sqlx::query_scalar(AssertSqlSafe(there.clone())).bind(&ids);
                Ok(query.fetch_all(&mut *home.connection().await?).await?.into_iter().collect())
            };
            let seen = there(&self.hub).await?;
            taken.extend((&there(&self.owner).await? - &seen).into_iter().map(|id| (id, Uuid::now_v7())));
        }
        Ok(taken)
    }

    /// Makes a new database for it, with everything in it.
    async fn fill(&self) -> Result<Now> {
        let at = Instant::now();
        let name = format!("{}_{}", self.login, self.next.fetch_add(1, Ordering::Relaxed));
        let mut admin = PgConnection::connect_with(&self.admin).await?;
        drop_database(&mut admin, &name).await?;
        run(&mut admin, format!("create database {} template {TEMPLATE}", quote_name(&name))).await?;
        admin.close().await?;
        let database = Database { name: &name, role: &self.login, password: &self.password, max_connections: 20 };
        let administrator = PgPool::connect_with(self.admin.clone()).await?;
        database.ensure(&administrator).await?;
        // It can do anything in here, like whoever owns the tables, and connect to no other room.
        let (room, login) = (quote_name(&name), quote_name(&self.login));
        sqlx::raw_sql(AssertSqlSafe(format!(
            "alter database {room} set synchronous_commit = off;
             grant {OWNER} to {login}; grant connect, temporary on database {room} to {login}"
        )))
        .execute(&administrator)
        .await?;
        administrator.close().await;
        let (pool, for_programs) = database.pools(&self.admin);

        // sqlx doesn't count what is still to come of a `copy` that ends early, so whoever got the same connection next would
        // hear the answer to somebody else's question. Nobody gets these two.
        let mut hub = self.hub.connection().await?;
        hub.close_on_drop();
        let mut there = hub.begin_with("begin isolation level repeatable read read only").await?;
        let snapshot: String = sqlx::query_scalar("select pg_current_snapshot()::text").fetch_one(&mut *there).await?;
        let mut here = pool.acquire().await?;
        here.close_on_drop();
        let mut here = here.begin().await?;
        let (made, gone) = made::shape(&mut there).await?;
        if !made.is_empty() {
            for statement in made::build(&mut here, &self.hub_shape.shape, &Shape::default(), &made).await? {
                let kind = sql::kind_of(&statement);
                tracing::error!("Something that an assistant has made does not work any more: {kind}");
            }
        }
        let ties = made::ties_to_hub(&mut here, &self.hub_shape.shape).await?;
        run(&mut here, "set local session_replication_role = replica").await?;
        let tables: Vec<&str> = self.hub_shape.shape.tables.iter().map(|table| &*table.name).collect();
        // All at once, because there are many tables, and somebody waits for this after each start.
        let all = format!("select t, ({COLUMNS}), ({VALUES}) from unnest($1::text[]) t").replace("$1::text)", "t)");
        let copied: Vec<(String, Option<String>, Option<String>)> =
            sqlx::query_as(AssertSqlSafe(all)).bind(&tables).bind(WITH_OTHERS).fetch_all(&mut *there).await?;
        for (table, columns, values) in copied {
            let name = format!("public.{}", quote_name(&table));
            let Some((columns, values)) = columns.zip(values) else { continue };
            let mut rows = there.copy_out_raw(&format!("copy (select {values} from {name}) to stdout")).await?;
            let mut copy = here.copy_in_raw(&format!("copy {name} ({columns}) from stdin")).await?;
            while let Some(part) = futures::TryStreamExt::try_next(&mut rows).await? {
                copy.send(part).await?;
            }
            copy.finish().await?;
        }
        made::bring(&mut here, &mut there, &self.hub_shape.shape, &made, None).await?;
        here.commit().await?;
        there.commit().await?;
        Ok(Now { name, pool: pool.clone(), for_programs, snapshot, at, made, gone, ties })
    }

    /// Brings the rows with these keys. Returns whether some of them are gone.
    async fn bring_rows(
        &self,
        here: &mut PgConnection,
        there: &mut PgConnection,
        made: &Shape,
        rows: Vec<(String, String)>,
    ) -> Result<bool> {
        // As text everywhere, because numbers in a JSON value of Rust are less exact than those of PostgreSQL.
        let mut keys: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut own: Vec<(String, String)> = Vec::new();
        for (table, key) in rows {
            if table == "hub.made_rows" {
                let mut key: Key = serde_json::from_str(&key).unwrap_or_default();
                let table = key.remove("tab").and_then(|table| serde_json::from_str(table.get()).ok());
                own.extend(table.zip(key.remove("key")).map(|(table, key)| (table, key.get().to_owned())));
            } else if table == "hub.known" {
                // Now this audience sees what others have.
                for table in WHO {
                    keys.entry(table.into()).or_default().push(key.clone());
                }
            } else if self.hub_shape.shape.table(&table).is_some() {
                keys.entry(table).or_default().push(key);
            }
        }
        run(here, "set local session_replication_role = replica").await?;
        let mut is_something_gone = false;
        let mut new = Vec::new();
        for (table, keys) in keys {
            let name = format!("public.{}", quote_name(&table));
            let one: Key = serde_json::from_str(&keys[0]).unwrap_or_default();
            let same = |columns: &mut dyn Iterator<Item = &String>| {
                let same = columns.map(|column| format!("t.{0} = k.{0}", quote_name(column)));
                same.collect::<Vec<_>>().join(" and ")
            };
            let keys = format!("[{}]", keys.join(","));
            let columns: String = sqlx::query_scalar(COLUMNS).bind(&table).fetch_one(&mut *there).await?;
            let values: String =
                sqlx::query_scalar(VALUES).bind(&table).bind(WITH_OTHERS).fetch_one(&mut *there).await?;
            // What this audience no longer sees does not come back, as if it had been deleted.
            let (found, rows): (i64, String) = sqlx::query_as(AssertSqlSafe(format!(
                "select count(*), coalesce(jsonb_agg(to_jsonb(t)), '[]')::text
                 from (select {values}, seen_by from {name}) t where exists (select from jsonb_populate_recordset(null::{name}, $1::text::jsonb) k where {})",
                same(&mut one.keys())
            )))
            .bind(&keys)
            .fetch_one(&mut *there)
            .await?;
            let gone = sqlx::query(AssertSqlSafe(format!(
                "delete from {name} t using jsonb_populate_recordset(null::{name}, $1::text::jsonb) k where {}",
                same(&mut one.keys().filter(|column| *column != "seen_by"))
            )))
            .bind(&keys)
            .execute(&mut *here)
            .await?;
            is_something_gone |= gone.rows_affected() as i64 > found;
            new.push((columns, name, rows));
        }
        for (columns, name, rows) in new {
            sqlx::query(AssertSqlSafe(format!(
                "insert into {name} ({columns}) overriding system value
                 select {columns} from jsonb_populate_recordset(null::{name}, $1::text::jsonb)"
            )))
            .bind(rows)
            .execute(&mut *here)
            .await?;
        }
        if !own.is_empty() {
            made::bring(here, there, &self.hub_shape.shape, made, Some(&own)).await?;
        }
        Ok(is_something_gone)
    }

    /// Makes what has changed in this transaction of the room in the hub's database, all of it or nothing. The room gets it
    /// the same way as everything else, so nothing of the transaction stays there. Something quiet is not written down.
    async fn keep(&self, here: &mut PgConnection, begun: Begun, is_quiet: bool) -> Result<InHub<'static>> {
        let done = match self.gather(here, begun).await? {
            Ok(done) => done,
            Err(kept) => return Ok(Err(kept)),
        };
        let mut there = self.hub.pool.begin().await?;
        tell_whose(&mut there, Doer::now()).await?;
        if is_quiet {
            run(&mut there, QUIET).await?;
        }
        let keeps_all = "select coalesce(current_setting('hub.keeps_all', true), '') = 'on'";
        if sqlx::query_scalar(keeps_all).fetch_one(&mut *here).await? {
            keep_all(&mut there).await?;
        }
        Ok(match self.apply(&mut there, here, done).await? {
            Kept::Yes => Ok(there),
            kept => Err(kept),
        })
    }

    /// What has changed in this transaction, or why the hub doesn't do that.
    async fn gather(&self, here: &mut PgConnection, begun: Begun) -> Result<std::result::Result<Done, Kept>> {
        let hub = &*self.hub_shape;
        let Begun { recording, room: Some(before) } = begun else { return Ok(Err(Kept::No)) };
        recording.new_tables(here).await?;
        let Some((rows, made)) = made::changes(here, &hub.tables).await? else {
            return Ok(Err(Kept::Refused("That's too much at once. Do it in smaller parts".into())));
        };
        let shape = match made::fingerprint(here).await? == before.fingerprint {
            true => None,
            false => {
                let shape = taking::shape(here, &[]).await?;
                if let Some(why) = shape.refused(&hub.shape) {
                    return Ok(Err(Kept::Refused(why)));
                }
                Some(shape.without(&hub.shape))
            }
        };
        Ok(Ok(Done { rows: Recorded { rows, ..Recorded::default() }, made, shape, since: before.snapshot }))
    }

    /// Does the same in the hub's database, in a transaction that is for this audience.
    async fn apply(&self, there: &mut PgConnection, here: &mut PgConnection, done: Done) -> Result<Kept> {
        let Done { mut rows, made, shape, since } = done;
        // It is a thing of others that this audience only says more about.
        let is_new = |row: &Change| row.was.is_none() && WHO.contains(&&*row.table);
        let new: Vec<Uuid> = rows.rows.iter().filter(|row| is_new(row)).filter_map(Change::id).collect();
        if !new.is_empty() {
            let known: Vec<Uuid> =
                sqlx::query_scalar("select unnest(hub.know($1))").bind(new).fetch_all(&mut *there).await?;
            rows.rows.retain(|row| !(is_new(row) && row.id().is_some_and(|id| known.contains(&id))));
        }
        if !rows.rows.is_empty() && !fits_in(there, &rows).await? {
            return match made::belongs_to_others(there, &rows.rows).await? {
                true => Ok(Kept::Refused("Others see this too, so it can only be changed for all of them".into())),
                false => Ok(Kept::No),
            };
        }
        if made.is_empty() && shape.is_none() {
            return Ok(Kept::Yes);
        }
        know(there, &made.mentions()).await?;
        made::keep(there, here, self.audience, &since, &made, &self.hub_shape.shape, shape.as_ref()).await
    }
}

impl Now {
    /// For whoever changes something now.
    async fn before(&self, here: &mut PgConnection) -> Result<RoomBefore> {
        if self.gone != "[]" {
            sqlx::query("select hub.know_gone($1::text::jsonb)").bind(&self.gone).execute(&mut *here).await?;
        }
        Ok(RoomBefore { snapshot: self.snapshot.clone(), fingerprint: made::fingerprint(here).await? })
    }
}

/// Row by row, it would look as if somebody had deleted all of it.
const QUIET: &str = "set local hub.forgets = 'on'; set local hub.doer = ''";

/// What a program has done in a room.
struct Done {
    rows: Recorded,
    made: made::Changes,
    /// Everything that the assistant has made, if that is different now.
    shape: Option<Shape>,
    /// The hub's database as it was when it began.
    since: String,
}

/// Keeps what was moved from one room to another, all of it or nothing. Whoever cannot see it any more doesn't find it among
/// the last changes either. `tables` are gone from there altogether.
pub(crate) async fn keep_moved(
    (from, here, begun): (&Home, &mut PgConnection, Begun),
    (to, there, begins): (&Home, &mut PgConnection, Begun),
    tables: &[String],
) -> Result<Kept> {
    let (left, arrived) = (from.as_room()?, to.as_room()?);
    let mut gone = match left.gather(here, begun).await? {
        Ok(gone) => gone,
        Err(kept) => return Ok(kept),
    };
    let mut new = match arrived.gather(there, begins).await? {
        Ok(new) => new,
        Err(kept) => return Ok(kept),
    };
    let mut connection = left.owner.connection().await?;
    let mut tx = connection.begin().await?;
    run(&mut tx, QUIET).await?;
    let (rows, made) = (gone.rows.rows.clone(), gone.made.clone());
    let audiences = [left.audience, arrived.audience];
    if !hand_over(&mut tx, audiences, there, &mut gone.rows.rows, &mut new.rows.rows).await? {
        return Ok(Kept::No);
    }
    run(&mut tx, format!("set local role {}", login(left.audience))).await?;
    let kept = left.apply(&mut tx, here, gone).await?;
    if !matches!(kept, Kept::Yes) {
        return Ok(kept);
    }
    let ids = made::forget(&mut tx, &rows, &made, tables).await?;
    crate::moving::forget_about(&mut tx, &ids).await?;
    run(&mut tx, format!("set local role {}", login(arrived.audience))).await?;
    let kept = arrived.apply(&mut tx, there, new).await?;
    if matches!(kept, Kept::Yes) {
        tx.commit().await?;
    }
    Ok(kept)
}

/// What leaves one room and arrives in another is still the same thing, and only others see it now. If it was deleted and
/// added again, whatever somebody else has noted about it would be gone. What is different about it stays in `new`. `there`
/// is the room where it has arrived. Returns whether all of it was still in the hub.
async fn hand_over(
    tx: &mut PgConnection,
    [from, to]: [Uuid; 2],
    there: &mut PgConnection,
    gone: &mut Vec<Change>,
    new: &mut Vec<Change>,
) -> Result<bool> {
    let with_id = with_ids(tx).await?;
    let named = |row: &Change| with_id.contains(&row.table).then(|| Some((row.table.clone(), row.id()?))).flatten();
    let mut left: BTreeMap<String, Vec<Uuid>> = BTreeMap::new();
    for (table, id) in gone.iter().filter(|row| row.became.is_none()).filter_map(named) {
        left.entry(table).or_default().push(id);
    }
    let mut arrived: BTreeMap<(String, Uuid), Change> = BTreeMap::new();
    for (table, ids) in left {
        let name = quote_name(&table);
        let rows = format!("select id, to_jsonb(t)::text from public.{name} t where id = any($1)");
        let rows: Vec<(Uuid, String)> = sqlx::query_as(AssertSqlSafe(rows)).bind(&ids).fetch_all(&mut *there).await?;
        let ids: Vec<Uuid> = rows.iter().map(|(id, _)| *id).collect();
        for (id, became) in rows {
            let change = Change { table: table.clone(), was: None, became: Some(became) };
            arrived.insert((table.clone(), id), change);
        }
        let sees = format!("update public.{name} set seen_by = $1 where seen_by = $2 and id = any($3)");
        let query = sqlx::query(AssertSqlSafe(sees)).bind(to).bind(from).bind(&ids);
        if query.execute(&mut *tx).await.map_err(moving::in_words)?.rows_affected() != ids.len() as u64 {
            return Ok(false);
        }
    }
    let mut same = HashSet::new();
    gone.retain(|row| {
        let Some(name) = named(row) else { return true };
        let Some(change) = arrived.get_mut(&name) else { return true };
        if same.insert(name) {
            // The way it was at first.
            change.was.clone_from(&row.was);
        }
        false
    });
    let mut changed = Vec::new();
    for row in new.drain(..).rev() {
        match named(&row).filter(|name| same.contains(name)) {
            Some(name) => changed.extend(arrived.remove(&name)),
            None => changed.push(row),
        }
    }
    changed.reverse();
    changed.extend(arrived.into_values());
    changed.retain(|row| row.was != row.became);
    *new = changed;
    Ok(true)
}

/// Lets others see these rows instead: a table, one of its columns and what stands there. Everything that is about them
/// stays with whoever has it, and so does whether they still see what that is about.
pub(crate) async fn move_alone(from: &Home, to: &Home, rows: &[(&str, &str, Uuid)]) -> Result<()> {
    let (left, arrived) = (from.audience(), to.audience());
    let mut tx = from.owner()?.pool.begin().await?;
    run(&mut tx, QUIET).await?;
    let mut moved: BTreeMap<&str, Vec<Uuid>> = BTreeMap::new();
    for (table, column, value) in rows {
        let sees = format!(
            "update public.{} set seen_by = $1 where seen_by = $2 and {} = $3 returning id",
            quote_name(table),
            quote_name(column)
        );
        let query = sqlx::query_scalar::<_, Uuid>(AssertSqlSafe(sees)).bind(arrived).bind(left).bind(value);
        moved.entry(table).or_default().extend(query.fetch_all(&mut *tx).await.map_err(moving::in_words)?);
    }
    run(&mut tx, format!("set local role {}", login(left))).await?;
    let ids: Vec<Uuid> = moved.values().flatten().copied().collect();
    know(&mut tx, &ids).await?;
    moving::forget_moved(&mut tx, &moved).await?;
    tx.commit().await?;
    Ok(())
}

/// Keeps what was written into a field in one room, and what was taken from one in another room for that: its table, its
/// column and the thing. Those who don't see it any more find nothing about it. For the others, it is a change like any other,
/// and the transaction that this returns is theirs.
pub async fn keep_moved_field(
    (from, here, begun): (&Home, &mut PgConnection, Begun),
    (to, there, begins): (&Home, &mut PgConnection, Begun),
    (table, column, id): (&str, &str, Uuid),
) -> Result<InHub<'static>> {
    let (left, arrived) = (from.as_room()?, to.as_room()?);
    let gone = match left.gather(here, begun).await? {
        Ok(gone) => gone,
        Err(kept) => return Ok(Err(kept)),
    };
    let new = match arrived.gather(there, begins).await? {
        Ok(new) => new,
        Err(kept) => return Ok(Err(kept)),
    };
    let mut tx = left.owner.pool.begin().await?;
    run(&mut tx, format!("{QUIET}; set local role {}", login(left.audience))).await?;
    let kept = left.apply(&mut tx, here, gone).await?;
    if !matches!(kept, Kept::Yes) {
        return Ok(Err(kept));
    }
    columns::forget(&mut tx, table, column, id).await?;
    run(&mut tx, format!("set local hub.forgets = 'off'; set local role {}", login(arrived.audience))).await?;
    tell_whose(&mut tx, Doer::now()).await?;
    Ok(match arrived.apply(&mut tx, there, new).await? {
        Kept::Yes => Ok(tx),
        kept => Err(kept),
    })
}

/// Does this again when somebody else has changed the same at that moment.
pub async fn until_kept<T, E: From<HomeError>, F: Future<Output = std::result::Result<(Kept, T), E>>>(
    mut work: impl FnMut() -> F,
) -> std::result::Result<T, E> {
    const TRIES: u32 = 6;
    for tried in 1..=TRIES {
        match work().await? {
            (Kept::Yes, done) => return Ok(done),
            (Kept::Refused(why), _) => return Err(HomeError::Stays(why).into()),
            (Kept::No, _) => tokio::time::sleep(Duration::from_millis(20) * tried * tried).await,
        }
    }
    Err(HomeError::Stays(BUSY.into()).into())
}

/// PostgreSQL can stop it only because of what somebody else does at the same time.
pub(crate) fn unless_overtaken(kept: Result<Kept>) -> Result<Kept> {
    match kept {
        Err(HomeError::Database(error)) if is_overtaken(&error) => {
            tracing::debug!("Somebody was faster: {error}");
            Ok(Kept::No)
        }
        kept => kept,
    }
}

impl Kept {
    /// At the end of what somebody has done in the hub's database.
    pub async fn by(hub: Transaction<'_, Postgres>) -> Result<Self> {
        unless_overtaken(hub.commit().await.map(|()| Self::Yes).map_err(HomeError::Database))
    }
}

/// Moves something to other people in the hub's own tables, for whoever knows best how that is done. It begins as those who
/// have it now, and what happens then leaves no trace: whoever moves it calls [`forget_about`](crate::forget_about) for what
/// was there before. After [`arrive`](Self::arrive), it is the others who do something. All of it happens or nothing.
pub struct Crossing {
    tx: Transaction<'static, Postgres>,
    to: Uuid,
}

impl Crossing {
    pub async fn begin(from: &Home, to: &Home) -> Result<Self> {
        let mut tx = from.owner()?.pool.begin().await?;
        run(&mut tx, format!("{QUIET}; set local role {}", login(from.audience()))).await?;
        Ok(Self { tx, to: to.audience() })
    }

    pub async fn arrive(&mut self) -> Result<()> {
        run(&mut self.tx, format!("set local hub.forgets = 'off'; set local role {}", login(self.to))).await?;
        Ok(tell_whose(&mut self.tx, Doer::now()).await?)
    }

    pub async fn end(self) -> Result<()> {
        Ok(self.tx.commit().await?)
    }
}

impl Deref for Crossing {
    type Target = PgConnection;

    fn deref(&self) -> &PgConnection {
        &self.tx
    }
}

impl DerefMut for Crossing {
    fn deref_mut(&mut self) -> &mut PgConnection {
        &mut self.tx
    }
}

/// The hub's database after it has made the same changes, in a transaction that still has to end, see [`Kept::by`]. Whoever
/// has that can do more in it: all of it happens or nothing. Otherwise it says why nothing has happened.
pub type InHub<'c> = std::result::Result<Transaction<'c, Postgres>, Kept>;

enum Brought {
    All {
        /// Somebody has deleted something, or it is no longer for this audience.
        is_something_gone: bool,
    },
    /// Starting again is faster, or the only way.
    TooMuch,
}

/// How changes in a [`Home`] end, wherever it is.
#[must_use]
#[derive(Debug)]
pub enum Kept {
    Yes,
    /// Somebody has changed the same in the meantime, or this audience may not change it. Nothing has happened.
    No,
    /// It can't be done here. Says why, in words for whoever wanted it. Nothing has happened.
    Refused(String),
}

impl Home {
    /// Call it at the beginning of a transaction that a program changes something in.
    pub async fn begins(&self, tx: &mut PgConnection) -> Result<Begun> {
        let room = match &self.place {
            Place::Room(room) => room.begin(tx).await?,
            _ => None,
        };
        Ok(Begun { recording: undo::record(tx).await?, room })
    }

    /// Keeps what it has changed. In a room that means that nothing of it stays there, and the hub does the same in its own
    /// database.
    pub async fn keeps(&self, tx: Transaction<'_, Postgres>, begun: Begun) -> Result<Kept> {
        match self.into_hub(tx, begun).await? {
            Ok(hub) => Kept::by(hub).await,
            Err(kept) => Ok(kept),
        }
    }

    /// The same for whoever does something else in the hub's database together with it.
    pub async fn into_hub<'c>(&self, tx: Transaction<'c, Postgres>, begun: Begun) -> Result<InHub<'c>> {
        self.end(tx, begun, false).await
    }

    /// The same without a trace among the last changes.
    pub(crate) async fn quietly_into_hub<'c>(&self, tx: Transaction<'c, Postgres>, begun: Begun) -> Result<InHub<'c>> {
        self.end(tx, begun, true).await
    }

    async fn end<'c>(&self, mut tx: Transaction<'c, Postgres>, begun: Begun, is_quiet: bool) -> Result<InHub<'c>> {
        let Place::Room(room) = &self.place else { return Ok(Ok(tx)) };
        let hub = match room.keep(&mut tx, begun, is_quiet).await {
            Err(HomeError::Database(error)) if is_overtaken(&error) => Err(Kept::No),
            hub => hub?,
        };
        tx.rollback().await?;
        Ok(hub)
    }

    /// The hub's database for whoever owns the tables, to do something for several audiences.
    fn owner(&self) -> Result<&Self> {
        match &self.place {
            Place::Owner => Ok(self),
            Place::Seen { rooms: Some(rooms), .. } => Ok(&rooms.0.owner),
            Place::Seen { rooms: None, .. } => Err(HomeError::NoRoom),
            Place::Room(room) => Ok(&room.owner),
        }
    }

    pub(crate) fn as_room(&self) -> Result<&Room> {
        match &self.place {
            Place::Room(room) => Ok(room),
            _ => Err(HomeError::NoRoom),
        }
    }

    /// The hub's database as the same audience sees it.
    pub(crate) fn in_hub(&self) -> Self {
        match &self.place {
            Place::Room(room) => room.hub.clone(),
            _ => self.clone(),
        }
    }

    /// Where these rows are all there: the hub's database, unless some are in tables that the assistant has made.
    pub(crate) async fn with_all(&self, rows: &[Change]) -> Result<Self> {
        let tables: HashSet<&str> = rows.iter().map(|row| row.table.as_str()).collect();
        self.with(&tables.into_iter().collect::<Vec<_>>()).await
    }

    /// Where all of these tables and views are: the hub's database, unless the assistant has made some of them.
    pub async fn with(&self, tables: &[&str]) -> Result<Self> {
        let hub = self.in_hub();
        let are_there = "select coalesce(bool_and(to_regclass(format('public.%I', t)) is not null), true) from unnest($1::text[]) t";
        let are_there: bool =
            sqlx::query_scalar(are_there).bind(tables).fetch_one(&mut *hub.connection().await?).await?;
        if are_there || hub.is_owner() { Ok(hub) } else { self.room().await }
    }

    /// All tables of these people, to read. They are in the hub's database, unless the assistant has made some. A room of
    /// everybody who has something would take a lot of time and memory.
    pub async fn all_tables(&self) -> Result<AllTables> {
        let hub = self.in_hub();
        let mut connection = hub.connection().await?;
        let has_made = "select exists (select from hub.made
            where seen_by = hub.writes() and jsonb_array_length(shape -> 'tables') > 0)";
        if sqlx::query_scalar(has_made).fetch_one(&mut *connection).await? {
            drop(connection);
            return Ok(AllTables { home: self.room().await?, from: HashMap::new() });
        }
        let mut from = HashMap::new();
        for table in WITH_OTHERS {
            let values: String =
                sqlx::query_scalar(VALUES).bind(table).bind(WITH_OTHERS).fetch_one(&mut *connection).await?;
            from.insert(table, format!("(select {values} from {table})"));
        }
        drop(connection);
        Ok(AllTables { home: hub, from })
    }
}
