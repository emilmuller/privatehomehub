//! The databases as they would be after changes that nobody has made yet.
//!
//! A [`Draft`] is a list of changed rows, the same that [`undo`](crate::undo) keeps, only for the other direction. Work that
//! runs in [`Preview::shows`] sees the databases as if the changes had been made: on each connection that it opens, a table
//! with changes is hidden behind a view of the same name that puts the changes on top of it. So every part of the hub can
//! show a preview without knowing about it, the way it writes down who does something without knowing about
//! [`Doer`](crate::Doer). Nothing is copied, nothing can be written, nobody else sees any of it, and nobody has to wait.
//! What is below the changes is the database as it is now.
//!
//! Whoever keeps in memory what they have worked out has to keep it apart by [`Preview::now`]. A task that is started on the
//! way sees no preview. Three things look past the changes: tables without a primary key, names with `public.` in front, and
//! functions that say where they look.

use std::{
    collections::{BTreeMap, HashMap},
    sync::Arc,
};

use hub_postgres::{quote_name, quote_text};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sqlx::{AssertSqlSafe, Connection, PgConnection, PgPool, Postgres, pool::PoolConnection};
use tokio::sync::OnceCell;
use uuid::Uuid;

use crate::{
    Home, Result,
    changes::without_stamps,
    rooms::{Kept, until_kept},
    undo::{self, Change, Recorded},
};

/// Changes to the rows of one audience that are not made yet.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Draft {
    changes: Recorded,
}

tokio::task_local! {
    static SHOWN: Option<Preview>;
}

/// Drafts for one or more audiences that are looked at together. Cheap to clone.
#[derive(Debug, Clone)]
pub struct Preview {
    id: Uuid,
    /// By who sees them.
    drafts: Arc<HashMap<Uuid, Draft>>,
    /// The views that show them, once somebody needed them.
    views: Arc<Mutex<HashMap<At, Arc<OnceCell<String>>>>>,
    resting: Arc<Resting>,
}

/// The connections that show a preview already. To open one and to put the changes on top takes far longer than most
/// questions, and every part of the hub asks some. They rest in their pool, and whoever needs one there more gets it, so
/// that nobody waits for a preview.
#[derive(Debug, Default)]
struct Resting {
    /// They are kept for as long as this is there.
    whom: Arc<()>,
    pools: Mutex<HashMap<At, PgPool>>,
}

impl Drop for Resting {
    fn drop(&mut self) {
        self.whom = Arc::default();
        // The hub may be stopping.
        let Ok(runtime) = tokio::runtime::Handle::try_current() else { return };
        for pool in std::mem::take(self.pools.get_mut()).into_values() {
            runtime.spawn(pool.close_left_over());
        }
    }
}

/// Whose things a connection reads, and in which database: the hub's or that of a room.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct At {
    pub audience: Uuid,
    pub database: String,
}

impl Preview {
    pub fn new<'a>(drafts: impl IntoIterator<Item = (&'a Home, Draft)>) -> Self {
        let drafts = drafts.into_iter().map(|(home, draft)| (home.audience(), draft)).collect();
        Self { id: Uuid::now_v7(), drafts: Arc::new(drafts), views: Arc::default(), resting: Arc::default() }
    }

    /// Does this work as if the changes had been made.
    pub async fn shows<F: Future>(&self, work: F) -> F::Output {
        SHOWN.scope(Some(self.clone()), work).await
    }

    /// Does what has to be real although somebody looks at a preview, such as preparing a database that is used for the
    /// first time.
    pub async fn none<F: Future>(work: F) -> F::Output {
        SHOWN.scope(None, work).await
    }

    /// Which preview is shown to what runs right now. `None` if things are as they are.
    pub fn now() -> Option<Uuid> {
        Self::shown().map(|preview| preview.id)
    }

    pub(crate) fn shown() -> Option<Self> {
        SHOWN.try_with(Clone::clone).ok().flatten()
    }

    /// A connection that shows the changes for as long as it is open. Nothing can be written on it, also if there are no
    /// changes for these people.
    pub(crate) async fn connect(&self, pool: &PgPool, at: At) -> Result<PoolConnection<Postgres>> {
        let mut connection = pool.acquire_for(&self.resting.whom).await?;
        if connection.is_kept() {
            return Ok(connection);
        }
        // Whoever gets it after something went wrong here would see half of the changes.
        connection.close_on_drop();
        let known = self.views.lock().entry(at.clone()).or_default().clone();
        let views = match self.drafts.get(&at.audience) {
            Some(draft) => known.get_or_try_init(|| draft.views(&mut connection)).await?,
            None => "",
        };
        let views = format!("{views}set default_transaction_read_only = on");
        sqlx::raw_sql(AssertSqlSafe(views)).execute(&mut *connection).await?;
        connection.keep_for(&self.resting.whom);
        self.resting.pools.lock().entry(at).or_insert_with(|| pool.clone());
        Ok(connection)
    }
}

/// The views that somebody made on top of these tables, or on top of such views, each after what it needs.
const ON_TOP: &str = "with recursive uses as (
        select distinct r.ev_class as view, d.refobjid as used
        from pg_rewrite r
            join pg_class c on c.oid = r.ev_class and c.relkind = 'v' and c.relnamespace = 'public'::regnamespace
            join pg_depend d on d.classid = 'pg_rewrite'::regclass and d.objid = r.oid
                and d.refclassid = 'pg_class'::regclass and d.refobjid <> r.ev_class
    ), on_top as (
        select view, 1 as depth from uses where used = any(select to_regclass(format('public.%I', t)) from unnest($1::text[]) t)
        union
        select uses.view, depth + 1 from on_top join uses on uses.used = on_top.view where depth < 50
    )
    select c.relname::text, pg_get_viewdef(c.oid) from on_top join pg_class c on c.oid = view
    group by c.oid, c.relname order by max(depth)";

impl Draft {
    pub fn changes(&self) -> &[Change] {
        &self.changes.rows
    }

    pub fn is_empty(&self) -> bool {
        self.changes.rows.is_empty()
    }

    /// Written on a connection, these hide the tables that change, and the views that read them.
    async fn views(&self, connection: &mut PgConnection) -> Result<String> {
        let keys = undo::keys(connection).await?;
        let rows = self.rows(&keys);
        let tables: Vec<&str> = rows.keys().copied().collect();
        // Their words have to be read before the tables are hidden. Afterwards, the names in them mean the new ones.
        let on_top: Vec<(String, String)> = sqlx::query_as(ON_TOP).bind(&tables).fetch_all(connection).await?;
        let mut views = String::new();
        for (table, rows) in &rows {
            let (name, rows) = (quote_name(table), quote_text(&Value::from(rows.clone()).to_string()));
            let key: Vec<_> =
                keys[*table].iter().map(|column| format!("{}, t.{}", quote_text(column), quote_name(column))).collect();
            let key = format!("jsonb_build_object({})", key.join(", "));
            views += &format!(
                "create temp view {name} as
                 with draft as materialized (select d -> 'key' as key, d -> 'new' as new, d -> 'set' as set
                                             from jsonb_array_elements({rows}::jsonb) d)
                 select t.* from public.{name} t where not exists (select from draft where key = {key})
                 union all
                 select r.* from public.{name} t join draft on key = {key} and set <> 'null',
                     lateral jsonb_populate_record(t, set) r
                 union all
                 select r.* from draft, lateral jsonb_populate_record(null::public.{name}, new) r where new <> 'null';"
            );
        }
        for (name, query) in on_top {
            views += &format!("create temp view {} as {};", quote_name(&name), query.trim_end_matches(';'));
        }
        Ok(views)
    }

    /// What has become of each row in the end: its key, and either all of it if it is new, or the columns that are
    /// different. Neither if it is gone.
    fn rows<'a>(&'a self, keys: &HashMap<String, Vec<String>>) -> BTreeMap<&'a str, Vec<Value>> {
        type Row = Option<Map<String, Value>>;
        let read = |row: &Option<String>| -> Row { serde_json::from_str(row.as_deref()?).ok() };
        let mut found: BTreeMap<(&str, String), (Value, Row, Row)> = BTreeMap::new();
        for change in &self.changes.rows {
            let Some(columns) = keys.get(&change.table) else { continue };
            let (was, became) = (read(&change.was), read(&change.became));
            let Some(any) = was.as_ref().or(became.as_ref()) else { continue };
            let key: Map<_, _> = columns.iter().map(|column| (column.clone(), any[column].clone())).collect();
            let key = Value::from(key);
            let row = found.entry((&change.table, key.to_string())).or_insert((key, was, None));
            row.2 = became;
        }
        let mut rows: BTreeMap<&str, Vec<Value>> = BTreeMap::new();
        for ((table, _), (key, was, became)) in found {
            let row = match (was, became) {
                (None, None) => continue,
                (None, Some(new)) => json!({ "key": key, "new": new, "set": null }),
                (Some(_), None) => json!({ "key": key, "new": null, "set": null }),
                (Some(was), Some(mut became)) => {
                    became.retain(|column, value| was.get(column) != Some(value));
                    json!({ "key": key, "new": null, "set": became })
                }
            };
            rows.entry(table).or_default().push(row);
        }
        rows
    }
}

/// What became of making the changes of a draft.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Applied {
    /// All of them are made. These are the rows that have changed, for whoever wants to undo it.
    Made(Recorded),
    /// None of them is made, because somebody has changed the same since.
    Outdated,
}

impl Home {
    /// Makes the changes for good, all of them or none, in the name of the current [`Doer`](crate::Doer).
    pub async fn apply(&self, draft: &Draft) -> Result<Applied> {
        self.make(draft, true).await
    }

    /// Whether the changes could still be made. Nobody hears of it.
    pub async fn still_fits(&self, draft: &Draft) -> Result<bool> {
        Ok(self.make(draft, false).await? != Applied::Outdated)
    }

    async fn make(&self, draft: &Draft, for_good: bool) -> Result<Applied> {
        let home = self.with_all(draft.changes()).await?;
        until_kept(|| async {
            let mut connection = home.connection().await?;
            let mut tx = connection.begin().await?;
            let begun = home.begins(&mut tx).await?;
            if !fits_in(&mut tx, &draft.changes).await? {
                return Ok((Kept::Yes, Applied::Outdated));
            }
            // If that is too much to keep here, it is still in the list of recent changes.
            let made = Applied::Made(begun.so_far(&mut tx).await?.unwrap_or_default());
            Ok(if for_good { (home.keeps(tx, begun).await?, made) } else { (Kept::Yes, made) })
        })
        .await
    }
}

/// Makes these changes in this transaction. If it says no, somebody has changed the same since, and it has to be taken back.
pub(crate) async fn fits_in(tx: &mut PgConnection, changes: &Recorded) -> Result<bool> {
    // Whoever has changed something else about the same thing meanwhile is not in the way.
    let rows = changes.rows.iter().cloned().map(without_stamps).collect();
    let changes = Recorded { rows, ..Recorded::default() };
    Ok(undo::undo(tx, &changes.turned_around()).await? == 0)
}

impl From<Recorded> for Draft {
    /// What was recorded while something was tried out. New tables are not a part of it, and neither is what is in them.
    fn from(Recorded { tables, mut rows, columns }: Recorded) -> Self {
        rows.retain(|row| !tables.contains(&row.table));
        Self { changes: Recorded { tables: Vec::new(), rows, columns } }
    }
}
