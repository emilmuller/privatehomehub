//! What a plugin brings into the home: rows of tables, which it can fill but not look around in.
//!
//! The program says how things are, and here is worked out what is new and has to be written. Everything after that
//! happens by itself, as for any other table in the home: apps hear of it, the AI can ask for it, screens show it, and
//! schedules watch it.
//!
//! There is one table that all plugins share, the one with the devices of the house. The others are their own.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    sync::Arc,
    time::Duration,
};

use hub_home::{
    ForPeople, Home, HomeError, Tables as HubTables,
    rooms::{Kept, until_kept},
};
use hub_postgres::{quote_name, quote_text};
use hub_protocol::house::{COMMANDS, DeviceDetails, DeviceKind};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use sqlx::{AssertSqlSafe, Connection, PgConnection, types::Json};
use tokio::{sync::Mutex, time::Instant};
use uuid::Uuid;

use crate::{layout, lent::Changes};

/// What programs call the table with the devices.
pub const DEVICES: &str = "devices";

/// A sensor can say something new every second. Nobody needs it that often, and every change is written to the disk and
/// told to every app.
const BREATH: Duration = Duration::from_secs(10);
const MOST_ROWS: usize = 20_000;

type Row = Map<String, Value>;
type Rows = BTreeMap<String, Row>;

/// What the program has to correct.
#[derive(Debug, thiserror::Error)]
pub enum TableError {
    #[error("{0}")]
    Wrong(String),
    #[error(transparent)]
    Home(#[from] HomeError),
}

impl From<sqlx::Error> for TableError {
    fn from(error: sqlx::Error) -> Self {
        Self::Home(error.into())
    }
}

fn wrong<T>(words: impl Into<String>) -> Result<T, TableError> {
    Err(TableError::Wrong(words.into()))
}

/// A table of the plugin's own.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TableAbout {
    /// What is in it, for the AI.
    pub about: String,
    pub columns: BTreeMap<String, Kind>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Text,
    Number,
    Integer,
    Boolean,
    Date,
    Timestamp,
    Json,
}

impl Kind {
    fn sql(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Number => "double precision",
            Self::Integer => "bigint",
            Self::Boolean => "boolean",
            Self::Date => "date",
            Self::Timestamp => "timestamptz",
            Self::Json => "jsonb",
        }
    }

    fn fits(self, value: &Value) -> bool {
        match self {
            Self::Text | Self::Date | Self::Timestamp => value.is_string(),
            Self::Number => value.is_number(),
            Self::Integer => value.is_i64() || value.is_u64(),
            Self::Boolean => value.is_boolean(),
            Self::Json => true,
        }
    }
}

/// The columns of a device that a program fills.
pub(crate) const OF_A_DEVICE: &[(&str, Kind)] = &[
    ("name", Kind::Text),
    ("kind", Kind::Text),
    ("what", Kind::Text),
    ("room", Kind::Text),
    ("floor", Kind::Json),
    // Only the hub's own automations know it.
    ("room_id", Kind::Text),
    ("state", Kind::Text),
    ("is_on", Kind::Boolean),
    ("level", Kind::Number),
    ("value", Kind::Number),
    ("unit", Kind::Text),
    ("target", Kind::Number),
    ("mode", Kind::Text),
    ("details", Kind::Json),
    ("can", Kind::Json),
    ("careful", Kind::Json),
    ("reachable", Kind::Boolean),
    ("minor", Kind::Boolean),
];

/// Whether this may be the name of a table or a column.
pub fn is_name(name: &str) -> bool {
    let mut letters = name.chars();
    letters.next().is_some_and(|first| first.is_ascii_lowercase())
        && letters.all(|letter| letter.is_ascii_lowercase() || letter.is_ascii_digit() || letter == '_')
        && name.len() <= 50
}

/// Says why these tables cannot be.
pub fn check(tables: &BTreeMap<String, TableAbout>) -> Result<(), String> {
    for (name, table) in tables {
        if !is_name(name) || name == DEVICES || name.starts_with("house_") {
            return Err(format!("A table cannot be called {name}. Use small letters and _, and not devices"));
        }
        if table.columns.is_empty() {
            return Err(format!("The table {name} needs columns"));
        }
        for column in table.columns.keys() {
            if !is_name(column) || ["id", "plugin", "key"].contains(&column.as_str()) {
                return Err(format!("A column of {name} cannot be called {column}. The hub adds id, plugin and key"));
            }
        }
    }
    Ok(())
}

pub struct Tables {
    home: Home,
    plugin: Uuid,
    own: BTreeMap<String, TableAbout>,
    changes: Arc<Changes>,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    /// How things are.
    truth: BTreeMap<String, Rows>,
    /// What is in the database.
    written: BTreeMap<String, Rows>,
    /// Keys of rows that may have to be written.
    open: BTreeMap<String, BTreeSet<String>>,
    /// When something was last written about a device.
    last: HashMap<String, Instant>,
}

impl Tables {
    pub fn new(home: Home, plugin: Uuid, own: BTreeMap<String, TableAbout>, changes: Arc<Changes>) -> Self {
        Self { home, plugin, own, changes, state: Mutex::default() }
    }

    fn columns(&self, table: &str) -> Result<Vec<(&str, Kind)>, TableError> {
        if table == DEVICES {
            return Ok(OF_A_DEVICE.to_vec());
        }
        match self.own.get(table) {
            Some(own) => Ok(own.columns.iter().map(|(name, kind)| (name.as_str(), *kind)).collect()),
            None => wrong(format!("The plugin has no table called {table}. Name it in plugin.tables")),
        }
    }

    fn names(&self) -> impl Iterator<Item = &str> {
        std::iter::once(DEVICES).chain(self.own.keys().map(String::as_str))
    }

    /// Makes the tables if they are not there, and finds out what is in them.
    pub async fn open(&self) -> Result<(), TableError> {
        let mut state = self.state.lock().await;
        self.furnish().await?;
        *state = State::default();
        for table in self.names() {
            let rows = self.read(table).await?;
            state.truth.insert(table.into(), rows.clone());
            state.written.insert(table.into(), rows);
        }
        Ok(())
    }

    /// After somebody went back to a restore point, what is in the database is not what was written there.
    pub async fn write_again(&self) -> Result<(), TableError> {
        let mut state = self.state.lock().await;
        if state.truth.is_empty() {
            return Ok(());
        }
        self.furnish().await?;
        self.changes.is_unclear();
        for table in self.names() {
            let written = self.read(table).await?;
            let keys = state.truth.get(table).into_iter().chain([&written]).flat_map(BTreeMap::keys).cloned().collect();
            state.written.insert(table.into(), written);
            state.open.insert(table.into(), keys);
        }
        self.flush(&mut state, true).await
    }

    /// Changes only the columns that are given, and adds the rows that are new.
    pub async fn save(&self, table: &str, rows: Vec<Row>) -> Result<(), TableError> {
        self.take(table, rows, false).await
    }

    /// The same, and whatever is not among them is gone. What is not said about a row is not known any more.
    pub async fn replace(&self, table: &str, rows: Vec<Row>) -> Result<(), TableError> {
        self.take(table, rows, true).await
    }

    async fn take(&self, table: &str, rows: Vec<Row>, all: bool) -> Result<(), TableError> {
        let columns = self.columns(table)?;
        let mut state = self.state.lock().await;
        let truth = state.truth.entry(table.into()).or_default();
        let mut next = if all { Rows::new() } else { truth.clone() };
        let mut keys = BTreeSet::new();
        for mut row in rows {
            let key = match row.remove("key") {
                Some(Value::String(key)) if !key.is_empty() => key,
                Some(Value::Number(key)) => key.to_string(),
                _ => return wrong(format!("Every row of {table} needs a key, a text that stays the same")),
            };
            let known = next.entry(key.clone()).or_default();
            if table == DEVICES && !row.contains_key("reachable") {
                // Whoever says something can be reached.
                known.remove("reachable");
            }
            for (name, value) in row {
                let Some((_, kind)) = columns.iter().find(|(known, _)| *known == name) else {
                    let there = columns.iter().map(|(name, _)| *name).collect::<Vec<_>>().join(", ");
                    return wrong(format!("{table} has no column {name}. It has {there}"));
                };
                if value.is_null() {
                    known.remove(&name);
                } else if kind.fits(&value) {
                    known.insert(name, value);
                } else {
                    return wrong(format!("{name} in {table} is of the kind {}, and not {value}", kind.sql()));
                }
            }
            if table == DEVICES {
                check_device(&key, known)?;
            }
            keys.insert(key);
        }
        if next.len() > MOST_ROWS {
            return wrong(format!("{table} has more than {MOST_ROWS} rows. Keep only what people need"));
        }
        if all {
            keys.extend(truth.keys().cloned());
        }
        *truth = next;
        state.open.entry(table.into()).or_default().extend(keys);
        self.flush(&mut state, false).await
    }

    pub async fn remove(&self, table: &str, keys: Vec<Value>) -> Result<(), TableError> {
        self.columns(table)?;
        let mut state = self.state.lock().await;
        let truth = state.truth.entry(table.into()).or_default();
        let keys: Vec<_> =
            keys.into_iter().map(|key| key.as_str().map_or_else(|| key.to_string(), str::to_owned)).collect();
        keys.iter().for_each(|key| drop(truth.remove(key)));
        state.open.entry(table.into()).or_default().extend(keys);
        self.flush(&mut state, false).await
    }

    /// The plugin's own rows as it last said they are.
    pub async fn rows(&self, table: &str) -> Result<Vec<Value>, TableError> {
        self.columns(table)?;
        let state = self.state.lock().await;
        let rows = state.truth.get(table).into_iter().flatten();
        Ok(rows
            .map(|(key, row)| {
                let mut row = row.clone();
                row.insert("key".into(), key.as_str().into());
                row.into()
            })
            .collect())
    }

    /// How many rows there are in each table.
    pub async fn sizes(&self) -> BTreeMap<String, u64> {
        let state = self.state.lock().await;
        state.truth.iter().map(|(table, rows)| (table.clone(), rows.len() as u64)).collect()
    }

    /// Writes what had to wait.
    pub async fn catch_up(&self) -> Result<(), TableError> {
        self.flush(&mut *self.state.lock().await, false).await
    }

    /// Nobody knows how the devices are, because the plugin does not get through to them.
    pub async fn lose_touch(&self) -> Result<(), TableError> {
        let mut state = self.state.lock().await;
        let devices = state.truth.entry(DEVICES.into()).or_default();
        let keys: BTreeSet<_> = devices.keys().cloned().collect();
        devices.values_mut().for_each(|device| drop(device.insert("reachable".into(), false.into())));
        state.open.insert(DEVICES.into(), keys);
        self.flush(&mut state, true).await
    }

    /// Takes everything out again.
    pub async fn clear(&self) -> Result<(), TableError> {
        let mut state = self.state.lock().await;
        *state = State::default();
        sqlx::query("delete from entities where id in (select id from house_devices where plugin = $1)")
            .bind(self.plugin)
            .execute(&mut *self.home.connection().await?)
            .await?;
        self.changes.is_unclear();
        let own: Vec<&str> = self.own.keys().map(String::as_str).collect();
        for name in &own {
            // The AI may have thrown the table out.
            if let Err(error) = self.change_own(Step::Clear { name }).await {
                tracing::debug!("There is nothing to clear: {error}");
            }
        }
        Ok(self.home.follows_no_longer(&own).await?)
    }

    async fn furnish(&self) -> Result<(), TableError> {
        for (name, about) in &self.own {
            self.change_own(Step::Make { name, about }).await?;
        }
        let own: Vec<&str> = self.own.keys().map(String::as_str).collect();
        self.home.follows_elsewhere(&own, &[]).await?;
        // Long enough for somebody who has moved a lamp to another room of Home Assistant, or lent it to a friend.
        sqlx::query(
            "delete from entities where id in (
                 select id from house_devices where plugin = $1 and missing_since < now() - interval '14 days')
                 and id not in (select id from house_appliances)",
        )
        .bind(self.plugin)
        .execute(&mut *self.home.connection().await?)
        .await?;
        Ok(())
    }

    async fn change_own(&self, step: Step<'_>) -> Result<(), TableError> {
        until_kept(|| async {
            let room = self.home.room().await?;
            let mut connection = room.connection().await?;
            let mut tx = connection.begin().await?;
            let begun = room.begins(&mut tx).await?;
            let has_changed = match step {
                Step::Make { name, about } => make_own(&mut tx, name, about).await?,
                Step::Write { name, rows, gone } => self.write_own(&mut tx, name, rows, gone).await.map(|()| true)?,
                Step::Clear { name } => {
                    let clear = format!("delete from {} where plugin = $1", quote_name(name));
                    sqlx::query(AssertSqlSafe(clear)).bind(self.plugin).execute(&mut *tx).await?;
                    true
                }
            };
            Ok((if has_changed { room.keeps(tx, begun).await? } else { Kept::Yes }, ()))
        })
        .await
    }

    async fn read(&self, table: &str) -> Result<Rows, TableError> {
        let statement = if table == DEVICES {
            "select r.key, to_jsonb(r) - 'key' from (
                 select key, their_name as name, kind, what, their_room as room, their_floor as floor, state, is_on, level, value, unit,
                        target, mode, details, can, careful, reachable, minor
                 from house_devices where plugin = $1 and missing_since is null) r"
                .to_owned()
        } else {
            let columns: Vec<_> = self.columns(table)?.iter().map(|(name, _)| quote_name(name)).collect();
            let (columns, table) = (columns.join(", "), quote_name(table));
            format!("select r.key, to_jsonb(r) - 'key' from (select key, {columns} from {table} where plugin = $1) r")
        };
        let home = if table == DEVICES { self.home.clone() } else { self.home.room().await? };
        let rows: Vec<(String, Json<Row>)> = sqlx::query_as(AssertSqlSafe(statement))
            .bind(self.plugin)
            .fetch_all(&mut *home.connection().await?)
            .await?;
        Ok(rows
            .into_iter()
            .map(|(key, Json(mut row))| {
                row.retain(|_, value| !value.is_null());
                if table == DEVICES {
                    leave_out_defaults(&mut row);
                }
                (key, row)
            })
            .collect())
    }

    /// Writes what is new. Unless it is for `all`, what a sensor measures can wait for a moment.
    async fn flush(&self, state: &mut State, all: bool) -> Result<(), TableError> {
        let open = std::mem::take(&mut state.open);
        for (table, keys) in open {
            let (mut new, mut gone, mut later) = (Vec::new(), Vec::new(), BTreeSet::new());
            {
                let truth = state.truth.entry(table.clone()).or_default();
                let written = state.written.entry(table.clone()).or_default();
                for key in keys {
                    match (truth.get(&key), written.get(&key)) {
                        (Some(row), Some(before)) if same_row(row, before) => {}
                        (Some(row), before) => {
                            let is_fresh = || state.last.get(&key).is_some_and(|last| last.elapsed() < BREATH);
                            let can_wait = before.is_some_and(|before| table == DEVICES && only_measured(row, before));
                            if !all && can_wait && is_fresh() {
                                later.insert(key);
                            } else {
                                new.push((key, row.clone()));
                            }
                        }
                        (None, Some(_)) => gone.push(key),
                        (None, None) => {}
                    }
                }
            }
            if !later.is_empty() {
                state.open.insert(table.clone(), later);
            }
            if new.is_empty() && gone.is_empty() {
                continue;
            }
            if let Err(error) = self.write(&table, &new, &gone).await {
                tracing::debug!("A plugin writes to {table} again, because it did not work: {error}");
                self.furnish().await?;
                if let Err(error) = self.write(&table, &new, &gone).await {
                    let keys = new.into_iter().map(|(key, _)| key).chain(gone);
                    state.open.entry(table).or_default().extend(keys);
                    return Err(error);
                }
            }
            if table == DEVICES {
                self.changes.add(self.plugin, new.iter().map(|(key, _)| key).chain(&gone));
            }
            let written = state.written.entry(table.clone()).or_default();
            gone.iter().for_each(|key| drop(written.remove(key)));
            for (key, row) in new {
                if table == DEVICES {
                    state.last.insert(key.clone(), Instant::now());
                }
                written.insert(key, row);
            }
        }
        Ok(())
    }

    async fn write(&self, table: &str, new: &[(String, Row)], gone: &[String]) -> Result<(), TableError> {
        let rows: Vec<Value> = new
            .iter()
            .map(|(key, row)| {
                let mut row = row.clone();
                row.insert("key".into(), key.as_str().into());
                row.into()
            })
            .collect();
        if table != DEVICES {
            return self.change_own(Step::Write { name: table, rows: &rows, gone }).await;
        }
        let mut connection = self.home.connection().await?;
        let mut tx = connection.begin().await?;
        self.write_devices(&mut tx, rows, gone).await?;
        Ok(tx.commit().await?)
    }

    async fn write_own(
        &self,
        tx: &mut PgConnection,
        table: &str,
        rows: &[Value],
        gone: &[String],
    ) -> Result<(), TableError> {
        let columns = self.columns(table)?;
        let table = quote_name(table);
        if !gone.is_empty() {
            let delete = format!("delete from {table} where plugin = $1 and key = any($2)");
            sqlx::query(AssertSqlSafe(delete)).bind(self.plugin).bind(gone).execute(&mut *tx).await?;
        }
        if rows.is_empty() {
            return Ok(());
        }
        let list = |form: &dyn Fn(&str, Kind) -> String| {
            columns.iter().map(|(name, kind)| form(&quote_name(name), *kind)).collect::<Vec<_>>().join(", ")
        };
        let insert = format!(
            "insert into {table} (plugin, key, {}) select $1, r.* from jsonb_to_recordset($2) r (key text, {})
             on conflict (plugin, key) do update set {}",
            list(&|name, _| name.into()),
            list(&|name, kind| format!("{name} {}", kind.sql())),
            list(&|name, _| format!("{name} = excluded.{name}")),
        );
        let insert = sqlx::query(AssertSqlSafe(insert)).bind(self.plugin).bind(Json(rows));
        insert.execute(tx).await.map_err(|error| match &error {
            // Such as a date that is none.
            sqlx::Error::Database(database) if database.code().is_some_and(|code| code.starts_with("22")) => {
                TableError::Wrong(database.message().into())
            }
            _ => error.into(),
        })?;
        Ok(())
    }

    async fn write_devices(&self, tx: &mut PgConnection, rows: Vec<Value>, gone: &[String]) -> Result<(), TableError> {
        if !gone.is_empty() {
            // It may only be away for a while, and people have connected things with it.
            sqlx::query(
                "update house_devices set missing_since = now(), reachable = false, silent_since = coalesce(silent_since, now())
                 where plugin = $1 and key = any($2)",
            )
            .bind(self.plugin)
            .bind(gone)
            .execute(&mut *tx)
            .await?;
        }
        if rows.is_empty() {
            return Ok(());
        }
        let keys: Vec<&str> = rows.iter().filter_map(|row| row["key"].as_str()).collect();
        let known: Vec<String> =
            sqlx::query_scalar("select key from house_devices where plugin = $1 and key = any($2)")
                .bind(self.plugin)
                .bind(&keys)
                .fetch_all(&mut *tx)
                .await?;
        // An appliance is there because people have said so, see `appliances`. This one is gone in the meantime.
        let is_gone = |row: &Value| !row["details"]["made_of"].is_null();
        let is_new = |row: &&Value| row["key"].as_str().is_some_and(|key| !known.iter().any(|k| k == key));
        let new: Vec<&Value> = rows.iter().filter(is_new).filter(|row| !is_gone(row)).collect();
        if !new.is_empty() {
            let ids: Vec<Uuid> = new.iter().map(|_| Uuid::now_v7()).collect();
            let names: Vec<&str> = new.iter().map(|row| row["name"].as_str().unwrap_or_default()).collect();
            let keys: Vec<&str> = new.iter().map(|row| row["key"].as_str().unwrap_or_default()).collect();
            sqlx::query(
                "insert into entities (id, kind, name) select id, 'device', name from unnest($1::uuid[], $2::text[]) \
                 n (id, name)",
            )
            .bind(&ids)
            .bind(&names)
            .execute(&mut *tx)
            .await?;
            sqlx::query(
                "insert into house_devices (id, plugin, key, their_name)
                 select id, $1, key, name from unnest($2::uuid[], $3::text[], $4::text[]) n (id, key, name)",
            )
            .bind(self.plugin)
            .bind(&ids)
            .bind(&keys)
            .bind(&names)
            .execute(&mut *tx)
            .await?;
        }
        layout::follow(tx, self.plugin, &rows).await?;
        // What somebody here has called it counts more than what it is called there.
        sqlx::query(
            "update entities e set name = r.name, updated_at = now()
             from jsonb_to_recordset($2) r (key text, name text) join house_devices d on d.plugin = $1 and d.key = r.key
             where e.id = d.id and r.name is distinct from d.their_name and e.name is not distinct from d.their_name
                 and d.id not in (select id from house_appliances)",
        )
        .bind(self.plugin)
        .bind(Json(&rows))
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "update house_devices d set
                 their_name = r.name,
                 their_room = r.room,
                 their_floor = r.floor,
                 changed_at = case when (d.state, d.is_on, d.mode) is distinct from (r.state, r.is_on, r.mode)
                                   then now() else d.changed_at end,
                 kind = r.kind, what = r.what, state = r.state, is_on = r.is_on, level = r.level, value = r.value,
                 unit = r.unit, target = r.target, mode = r.mode, details = coalesce(r.details, '{}'),
                 can = coalesce(r.can, '{}'), careful = coalesce(r.careful, '{}'),
                 reachable = coalesce(r.reachable, true),
                 silent_since = case when not r.reachable then coalesce(d.silent_since, now()) end, minor = coalesce(r.minor, false), missing_since = null
             from jsonb_to_recordset($2) r (
                 key text, name text, kind text, what text, room text, floor jsonb, state text, is_on boolean,
                 level double precision, value double precision, unit text, target double precision, mode text,
                 details jsonb, can text[], careful text[], reachable boolean, minor boolean)
             where d.plugin = $1 and d.key = r.key",
        )
        .bind(self.plugin)
        .bind(Json(&rows))
        .execute(&mut *tx)
        .await?;
        Ok(())
    }
}

/// The table with the devices of all plugins.
static HOUSE: HubTables = HubTables::new(
    || sqlx::migrate!("./house"),
    "_house_migrations",
    &[
        ("house_devices", "plugin", "uuid"),
        ("house_devices", "key", "text"),
        ("house_floors", "id", "uuid"),
        ("house_floors", "rank", "double precision"),
        ("house_rooms", "floor", "uuid"),
        ("house_rooms", "rank", "double precision"),
        ("house_places", "device", "uuid"),
        ("house_places", "room", "uuid"),
        ("house_places", "chosen", "boolean"),
        ("house_appliances", "kind", "text"),
        ("house_appliances", "what", "text"),
        ("house_parts", "part", "uuid"),
        ("house_parts", "appliance", "uuid"),
        ("house_parts", "rank", "double precision"),
        ("house_devices", "part_of", "uuid"),
        ("house_old_appliances", "key", "text"),
        ("house_old_appliances", "parts", "ARRAY"),
        ("house_old_appliances", "appliance", "uuid"),
    ],
)
.for_people(&[
    ForPeople {
        table: "house_devices",
        title: "Devices",
        about: "Lamps, sensors and everything else in your smart home, as it is right now",
        kind: "device",
    },
    ForPeople { table: "house_rooms", title: "Rooms", about: "The rooms of your home", kind: "room" },
    ForPeople { table: "house_floors", title: "Floors", about: "The floors that the rooms are on", kind: "floor" },
    ForPeople {
        table: "house_appliances",
        title: "Lamps and appliances",
        about: "What isn’t smart itself, but controlled by a smart plug or smart bulbs",
        kind: "appliance",
    },
]);

/// What nobody looks for, and what changes with every click on a lamp.
const NOT_FOUND: &[&str] = &[
    "key",
    "state",
    "is_on",
    "level",
    "value",
    "unit",
    "target",
    "mode",
    "details",
    "can",
    "careful",
    "reachable",
    "minor",
    "hidden",
    "changed_at",
    "their_name",
    "their_room",
    "their_floor",
    "missing_since",
    "silent_since",
    "from_smart_home",
    "part_of",
];

/// Puts the table with the devices into the hub's database.
pub async fn furnish(home: &Home) -> Result<(), HomeError> {
    HOUSE.furnish(home).await?;
    home.leave_out_of_search(&[
        ("house_devices", NOT_FOUND),
        ("house_floors", &["rank"]),
        ("house_rooms", &["rank"]),
        ("house_places", &["*"]),
        ("house_parts", &["*"]),
        ("house_old_appliances", &["*"]),
    ])
    .await?;
    // What a device does and whether it is on is news for everybody, and not each tenth of a degree.
    home.measures("house_devices", &["value", "details"]).await?;
    home.follows_elsewhere(&["house_devices"], &["device"]).await
}

/// Something that happens to the plugin's own tables. They are like those that the assistant makes.
#[derive(Clone, Copy)]
enum Step<'a> {
    Make { name: &'a str, about: &'a TableAbout },
    Write { name: &'a str, rows: &'a [Value], gone: &'a [String] },
    Clear { name: &'a str },
}

/// False if it is there already.
async fn make_own(tx: &mut PgConnection, name: &str, table: &TableAbout) -> Result<bool, TableError> {
    let there: Vec<String> = sqlx::query_scalar(
        "select column_name::text from information_schema.columns where table_schema = 'public' and table_name = $1",
    )
    .bind(name)
    .fetch_all(&mut *tx)
    .await?;
    let has = |column: &str| there.iter().any(|there| there == column);
    if !there.is_empty() && !(has("plugin") && has("key")) {
        return wrong(format!("There is another table called {name} already. Choose another name"));
    }
    if !there.is_empty() && table.columns.keys().all(|column| has(column)) {
        return Ok(false);
    }
    let quoted = quote_name(name);
    let mut statements = format!(
        "create table if not exists {quoted} (
             id uuid primary key default uuidv7(), plugin uuid not null, key text not null, unique (plugin, key));
         comment on table {quoted} is {};",
        quote_text(&format!(
            "{} Filled by a plugin and read-only: changes made here are overwritten.",
            table.about.trim()
        )),
    );
    for (column, kind) in &table.columns {
        statements += &format!("alter table {quoted} add column if not exists {} {};", quote_name(column), kind.sql());
    }
    sqlx::raw_sql(AssertSqlSafe(statements)).execute(tx).await?;
    Ok(true)
}

fn same(one: &Value, other: &Value) -> bool {
    match (one, other) {
        // PostgreSQL writes 21.0 where the program said 21.
        (Value::Number(one), Value::Number(other)) => one.as_f64() == other.as_f64(),
        (Value::Array(one), Value::Array(other)) => {
            one.len() == other.len() && one.iter().zip(other).all(|(one, other)| same(one, other))
        }
        (Value::Object(one), Value::Object(other)) => same_row(one, other),
        _ => one == other,
    }
}

fn same_row(one: &Row, other: &Row) -> bool {
    one.len() == other.len() && one.iter().all(|(name, value)| other.get(name).is_some_and(|known| same(value, known)))
}

/// Whether nothing is different but numbers that a device measures all the time.
fn only_measured(one: &Row, other: &Row) -> bool {
    let without = |row: &Row| {
        let mut row = row.clone();
        // Which number it is makes no difference here, but whether there is one does.
        if let Some(value) = row.get_mut("value") {
            *value = Value::Null;
        }
        if let Some(Value::Object(details)) = row.get_mut("details") {
            for (_, number) in details.iter_mut().filter(|(name, _)| ["power", "battery"].contains(&name.as_str())) {
                *number = Value::Null;
            }
        }
        row
    };
    same_row(&without(one), &without(other))
}

/// So that a device looks the same whether the program said something obvious or not.
fn leave_out_defaults(device: &mut Row) {
    device.retain(|name, value| match name.as_str() {
        "reachable" => *value != json!(true),
        "minor" => *value != json!(false),
        "details" => value.as_object().is_none_or(|details| !details.is_empty()),
        "can" | "careful" => value.as_array().is_none_or(|list| !list.is_empty()),
        _ => true,
    });
}

fn check_device(key: &str, device: &mut Row) -> Result<(), TableError> {
    leave_out_defaults(device);
    if device.get("name").and_then(Value::as_str).is_none_or(|name| name.trim().is_empty()) {
        return wrong(format!("The device {key} needs a name"));
    }
    let kind = device.get("kind").and_then(Value::as_str).unwrap_or_default();
    if !DeviceKind::NAMES.contains(&kind) {
        return wrong(format!("The kind of {key} has to be one of {}", DeviceKind::NAMES.join(", ")));
    }
    if let Some(details) = device.get("details")
        && let Err(error) = DeviceDetails::deserialize(details)
    {
        return wrong(format!("The details of {key} do not fit: {error}"));
    }
    let list = |name: &str| -> Result<Vec<&str>, TableError> {
        let Some(list) = device.get(name) else { return Ok(vec![]) };
        let texts = list.as_array().and_then(|list| list.iter().map(Value::as_str).collect::<Option<Vec<_>>>());
        texts.ok_or_else(|| TableError::Wrong(format!("{name} of {key} has to be a list of commands")))
    };
    let (can, careful) = (list("can")?, list("careful")?);
    if let Some(unknown) = can.iter().find(|name| !COMMANDS.iter().any(|(known, _)| known == *name)) {
        let known = COMMANDS.iter().map(|(name, _)| *name).collect::<Vec<_>>().join(", ");
        return wrong(format!("There is no command {unknown}. There are {known}"));
    }
    if let Some(extra) = careful.iter().find(|name| !can.contains(name)) {
        return wrong(format!("{key} is careful with {extra}, but cannot do it"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(value: Value) -> Row {
        value.as_object().cloned().unwrap()
    }

    #[test]
    fn only_what_is_new_counts() {
        let (one, other) = (
            row(json!({ "value": 21, "details": { "least": 5 } })),
            row(json!({ "value": 21.0, "details": { "least": 5.0 } })),
        );
        assert!(same_row(&one, &other));
        assert!(only_measured(&row(json!({ "value": 1, "name": "a" })), &row(json!({ "value": 2, "name": "a" }))));
        assert!(!only_measured(
            &row(json!({ "value": 1, "state": "on" })),
            &row(json!({ "value": 2, "state": "off" }))
        ));
        // Somebody waits for what a lamp does.
        assert!(!only_measured(&row(json!({ "level": 1 })), &row(json!({ "level": 2 }))));
    }

    #[test]
    fn devices_have_to_make_sense() {
        let check = |more: Value| {
            let mut device = row(json!({ "name": "Lamp", "kind": "light" }));
            device.extend(row(more));
            check_device("a", &mut device).map(|()| device).map_err(|error| error.to_string())
        };
        assert_eq!(check(json!({ "reachable": true, "can": [], "minor": false })).unwrap().len(), 2);
        assert!(check(json!({ "kind": "lamp" })).unwrap_err().contains("one of light, switch"));
        assert!(check(json!({ "can": ["explode"] })).unwrap_err().contains("no command explode"));
        assert!(check(json!({ "careful": ["open"] })).unwrap_err().contains("cannot do it"));
        assert!(check(json!({ "details": { "least": "a" } })).is_err());
        assert!(check(json!({ "details": { "entity": "light.a" } })).is_ok());
    }

    #[test]
    fn names_of_tables_are_harmless() {
        let table = |name: &str, column: &str| {
            let about = TableAbout { about: String::new(), columns: [(column.into(), Kind::Text)].into() };
            super::check(&[(name.into(), about)].into()).is_ok()
        };
        assert!(table("parcels", "carrier"));
        for (name, column) in
            [("devices", "a"), ("house_devices", "a"), ("a b", "a"), ("Parcels", "a"), ("a", "key"), ("a", "b\"c")]
        {
            assert!(!table(name, column), "{name} {column}");
        }
    }
}
