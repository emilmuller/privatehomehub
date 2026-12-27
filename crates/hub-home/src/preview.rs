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
use sqlx::{AssertSqlSafe, Connection, PgConnection, Postgres, pool::PoolConnection};
use tokio::sync::OnceCell;
use uuid::Uuid;

use crate::{
    Home, Result,
    changes::without_stamps,
    undo::{self, Change, Recorded},
};

/// Changes to the rows of one database that are not made yet.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Draft {
    changes: Recorded,
}

tokio::task_local! {
    static SHOWN: Option<Preview>;
}

/// Drafts of one or more databases that are looked at together. Cheap to clone.
#[derive(Debug, Clone)]
pub struct Preview {
    id: Uuid,
    /// By the name of the database, each with the views that show it, once somebody needed them.
    drafts: Arc<HashMap<String, (Draft, OnceCell<String>)>>,
    /// Connections that show it already, and that nobody needs right now. To open one and to put the changes on top takes
    /// far longer than most questions, and every part of the hub asks some.
    kept: Arc<Mutex<HashMap<String, Vec<PoolConnection<Postgres>>>>>,
}

/// For each database. The others are closed, because everybody who wants something from a database shares a few.
const MOST_KEPT: usize = 6;

impl Preview {
    pub fn new<'a>(drafts: impl IntoIterator<Item = (&'a Home, Draft)>) -> Self {
        let drafts = drafts.into_iter().map(|(home, draft)| (home.database(), (draft, OnceCell::new()))).collect();
        Self { id: Uuid::now_v7(), drafts: Arc::new(drafts), kept: Arc::default() }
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

    /// Shows the changes on this connection for as long as it is open. Nothing can be written on it, also if there are no
    /// changes for this database.
    pub(crate) async fn show(&self, database: &str, connection: &mut PoolConnection<Postgres>) -> Result<()> {
        connection.close_on_drop();
        let views = match self.drafts.get(database) {
            Some((draft, views)) => views.get_or_try_init(|| draft.views(connection)).await?,
            None => "",
        };
        let views = format!("{views}set default_transaction_read_only = on");
        sqlx::raw_sql(AssertSqlSafe(views)).execute(&mut **connection).await?;
        Ok(())
    }

    /// Takes back a connection that shows it.
    pub(crate) fn keep(&self, database: String, connection: PoolConnection<Postgres>) {
        let mut kept = self.kept.lock();
        let kept = kept.entry(database).or_default();
        if kept.len() < MOST_KEPT {
            kept.push(connection);
        }
    }

    /// One that was taken back. It may be gone by now, because a restore point disconnects everybody.
    pub(crate) async fn kept(&self, database: &str) -> Option<PoolConnection<Postgres>> {
        loop {
            let mut connection = self.kept.lock().get_mut(database)?.pop()?;
            if connection.ping().await.is_ok() {
                return Some(connection);
            }
        }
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
    /// The name of the database, which nobody else has.
    pub(crate) fn database(&self) -> String {
        self.pool.connect_options().get_database().unwrap_or_default().to_owned()
    }

    /// Makes the changes for good, all of them or none, in the name of the current [`Doer`](crate::Doer).
    pub async fn apply(&self, draft: &Draft) -> Result<Applied> {
        self.make(draft, true).await
    }

    /// Whether the changes could still be made. Nobody hears of it.
    pub async fn still_fits(&self, draft: &Draft) -> Result<bool> {
        Ok(self.make(draft, false).await? != Applied::Outdated)
    }

    async fn make(&self, draft: &Draft, for_good: bool) -> Result<Applied> {
        let mut connection = self.connection().await?;
        let mut tx = connection.begin().await?;
        let recording = undo::record(&mut tx).await?;
        // Whoever has changed something else about the same thing meanwhile is not in the way.
        let rows = draft.changes.rows.iter().cloned().map(without_stamps).collect();
        let changes = Recorded { rows, ..Recorded::default() };
        let misfits = undo::undo(&mut tx, &changes.turned_around()).await?;
        // If that is too much to keep here, it is still in the list of recent changes.
        let recorded = recording.end(&mut tx).await?.unwrap_or_default();
        if misfits > 0 {
            tx.rollback().await?;
            return Ok(Applied::Outdated);
        }
        if for_good {
            tx.commit().await?
        } else {
            tx.rollback().await?
        };
        Ok(Applied::Made(recorded))
    }
}

impl From<Recorded> for Draft {
    /// What was recorded while something was tried out. New tables are not a part of it, and neither is what is in them.
    fn from(Recorded { tables, mut rows, columns }: Recorded) -> Self {
        rows.retain(|row| !tables.contains(&row.table));
        Self { changes: Recorded { tables: Vec::new(), rows, columns } }
    }
}
