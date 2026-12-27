//! Takes everything that is in a database out of the hub, and brings it into a database of another hub.
//!
//! Nothing here knows what the tables are for. So whatever a feature or the AI adds comes along without anybody having to
//! think of it, and only what a hub works out by itself has to be named, see [`take`].
//!
//! A copy comes from outside and says itself how its tables are made. So all of it happens in a [room](crate::rooms), and
//! each of its statements can only make something new there, see [`is_harmless`].

use std::{
    borrow::Cow,
    collections::{BTreeSet, HashMap, HashSet},
};

use futures::TryStreamExt;
use hub_protocol::{
    Audience,
    data::{BroughtData, ColumnCopy, DATA_FORMAT, DataCopy, TableCopy},
};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use sqlx::{AssertSqlSafe, Connection, PgConnection, PgPool};
use uuid::Uuid;

use crate::{
    Home, Result,
    moving::{
        FUNCTIONS, TYPES, Tie, VIEWS, WHO, columns_of, count_on, create, quoted, rules_of, run, tables_of, ties,
        triggers_of,
    },
    rooms::{Kept, until_kept},
};

/// Every table of our own, with what it is for. Each feature keeps a list of what it has done, which starts with `_`.
const TABLES: &str = "select c.relname::text, coalesce(obj_description(c.oid, 'pg_class'), '') from pg_class c
    where c.relnamespace = 'public'::regnamespace and c.relkind in ('r', 'p') and not c.relispartition
      and c.relname not like '\\_%' order by c.relname";

/// The names of what the tables are made of, and of what is made of them.
const MADE_OF: [(&str, &str); 2] = [
    ("select typname::text from pg_type where typnamespace = 'public'::regnamespace and typtype = 'e'", TYPES),
    (
        "select distinct p.proname::text from pg_proc p where p.pronamespace = 'public'::regnamespace
            and not exists (select from pg_depend d where d.objid = p.oid and d.deptype = 'e')",
        FUNCTIONS,
    ),
];
const MADE_WITH: (&str, &str) =
    ("select relname::text from pg_class where relnamespace = 'public'::regnamespace and relkind = 'v'", VIEWS);

/// Everything in a database, except for the tables in `leave_out` and the things that only those know something about.
pub async fn take(home: &Home, person: Uuid, audience: Audience, leave_out: &[&str]) -> Result<DataCopy> {
    let others = async || -> Result<Vec<Uuid>> {
        let others = sqlx::query_scalar("select id from entities where seen_by <> hub.writes()");
        Ok(others.fetch_all(&mut *home.connection().await?).await?)
    };
    // Somebody may add or delete some meanwhile.
    let before = others().await?;
    let mut copy = copy(&mut *home.room().await?.connection().await?, leave_out).await?;
    let others = [before, others().await?].concat();
    leave_others(&mut copy.tables, &others);
    Ok(DataCopy { person, audience, ..copy })
}

async fn copy(connection: &mut PgConnection, leave_out: &[&str]) -> Result<DataCopy> {
    let mut tx = connection.begin_with("begin isolation level repeatable read read only").await?;
    run(&mut tx, "set local timezone = 'UTC'".into()).await?;
    let mut shape = shape(&mut tx, leave_out).await?;
    let ties = ties(&mut tx).await?;
    for table in &mut shape.tables {
        table.rows = rows(&mut tx, &table.name, &ties, leave_out).await?;
    }
    tx.commit().await?;
    let Shape { parts, tables, on_top } = shape;
    Ok(DataCopy { format: DATA_FORMAT, person: Uuid::nil(), audience: Audience::Private, parts, tables, on_top })
}

/// Everything in a database from before the first public version, when each person and each circle had one of their own. This
/// can go once no such hub is left.
pub(crate) async fn take_former(former: &PgPool) -> Result<DataCopy> {
    let mut copy = copy(&mut *former.acquire().await?, &[]).await?;
    // The hub itself puts these on its tables.
    copy.on_top.retain(|statement| !statement.contains("hub."));
    Ok(copy)
}

/// Somebody also sees the people of the family and what is in their groups. That belongs to others, so only what is
/// mentioned comes along, for its name.
fn leave_others(tables: &mut [TableCopy], others: &[Uuid]) {
    let is_about_them = |table: &TableCopy| WHO.contains(&&*table.name);
    let others: HashSet<Uuid> = others
        .iter()
        .filter(|id| {
            let id = id.to_string();
            let mut rest = tables.iter().filter(|table| !is_about_them(table)).flat_map(|table| &table.rows);
            !rest.any(|row| row.get().contains(&id))
        })
        .copied()
        .collect();
    #[derive(Deserialize)]
    struct Row {
        id: Uuid,
    }
    for table in tables.iter_mut().filter(|table| is_about_them(table)) {
        table.rows.retain(|row| !serde_json::from_str(row.get()).is_ok_and(|row: Row| others.contains(&row.id)));
    }
}

/// How the tables of a database are made, see [`DataCopy`].
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct Shape {
    pub(crate) parts: Vec<String>,
    /// Without their rows.
    pub(crate) tables: Vec<TableCopy>,
    pub(crate) on_top: Vec<String>,
}

pub(crate) async fn shape(tx: &mut PgConnection, leave_out: &[&str]) -> Result<Shape> {
    let mut known: Vec<(String, String)> = sqlx::query_as(TABLES).fetch_all(&mut *tx).await?;
    known.retain(|(table, _)| !leave_out.contains(&table.as_str()));
    let names: Vec<String> = known.iter().map(|(name, _)| name.clone()).collect();

    let mut parts = Vec::new();
    for (names, how) in MADE_OF {
        parts.extend(made(&mut *tx, names, how).await?);
    }
    let mut on_top = made(&mut *tx, MADE_WITH.0, MADE_WITH.1).await?;
    on_top.extend(triggers_of(&mut *tx, &names).await?);

    let mut columns = columns_of(&mut *tx, &names).await?;
    let mut rules: HashMap<String, Vec<String>> = HashMap::new();
    for (table, rule) in rules_of(&mut *tx, &names).await? {
        rules.entry(table).or_default().push(rule);
    }
    let table = |(name, about): (String, String)| TableCopy {
        rows: vec![],
        columns: columns
            .remove(&name)
            .unwrap_or_default()
            .into_iter()
            .map(|(name, made)| ColumnCopy { name, made })
            .collect(),
        rules: rules.remove(&name).unwrap_or_default(),
        about,
        name,
    };
    Ok(Shape { parts, tables: known.into_iter().map(table).collect(), on_top })
}

async fn made(connection: &mut PgConnection, names: &'static str, how: &'static str) -> Result<Vec<String>> {
    let names: Vec<String> = sqlx::query_scalar(names).fetch_all(&mut *connection).await?;
    let all: Vec<(String, String)> = sqlx::query_as(how).bind(names).fetch_all(connection).await?;
    // Another hub keeps what it has. PostgreSQL would replace a function.
    Ok(all.into_iter().map(|(_, made)| made.replacen("CREATE OR REPLACE", "CREATE", 1)).collect())
}

/// The rows of one table. One that is the same thing as a row of a table that stays has no use without it.
async fn rows(tx: &mut PgConnection, table: &str, ties: &[Tie], leave_out: &[&str]) -> Result<Vec<Box<RawValue>>> {
    let staying = ties.iter().filter(|tie| tie.is_itself && tie.parent == table && leave_out.contains(&&*tie.child));
    let staying: Vec<String> = staying
        .map(|tie| format!(" and not exists (select from public.{} c where {})", quoted(&tie.child), tie.on()))
        .collect();
    let query = format!("select to_jsonb(p)::text from public.{} p where true{}", quoted(table), staying.concat());
    let rows = sqlx::query_scalar::<_, String>(AssertSqlSafe(query)).fetch(tx);
    let rows = rows.map_ok(|row| RawValue::from_string(row).expect("PostgreSQL writes JSON"));
    Ok(rows.try_collect().await?)
}

/// Gives things the ids that they have in this hub, wherever a copy mentions them.
pub fn rename(copy: &mut DataCopy, same: &HashMap<Uuid, Uuid>) {
    let same: Vec<_> = same.iter().filter(|(theirs, ours)| theirs != ours).collect();
    let same: Vec<_> = same.iter().map(|(theirs, ours)| (theirs.to_string(), ours.to_string())).collect();
    for row in copy.tables.iter_mut().flat_map(|table| &mut table.rows) {
        if same.iter().any(|(theirs, _)| row.get().contains(theirs)) {
            // All at once, because one of ours can be one of theirs too.
            let words = same.iter().fold(row.get().to_owned(), |row, (theirs, _)| row.replace(theirs, &marked(theirs)));
            let words = same.iter().fold(words, |row, (theirs, ours)| row.replace(&marked(theirs), ours));
            *row = RawValue::from_string(words).expect("an id is as good as another");
        }
    }
}

fn marked(id: &str) -> String {
    format!("<{id}>")
}

/// Brings a copy into a database. What is there already stays the way it is, so doing it again only adds what is new.
///
/// A row that refers to something that did not come along refers to nothing here, or stays behind if it cannot. Either all
/// of the rest arrives, or nothing changes.
pub async fn bring(home: &Home, copy: &DataCopy) -> Result<BroughtData> {
    let room = home.room().await?;
    let mut copy = Cow::Borrowed(copy);
    let taken = room.as_room()?.taken(&copy).await?;
    if !taken.is_empty() {
        rename(copy.to_mut(), &taken);
    }
    until_kept(|| async {
        let (brought, kept) = bring_once(&room, &copy).await?;
        Ok((kept, brought))
    })
    .await
}

async fn bring_once(home: &Home, copy: &DataCopy) -> Result<(BroughtData, Kept)> {
    let mut brought = BroughtData::default();
    let mut connection = home.connection().await?;
    let mut tx = connection.begin().await?;
    let begun = home.begins(&mut tx).await?;
    run(&mut tx, "set local timezone = 'UTC'; set local check_function_bodies = off".into()).await?;
    let known = tables_of(&mut tx).await?;
    let tables: Vec<&TableCopy> = copy.tables.iter().filter(|table| !table.name.starts_with('_')).collect();

    let mut statements = copy.parts.clone();
    for table in &tables {
        let columns = table.columns.iter().map(|column| column.made.as_str());
        if !known.contains(&table.name) {
            statements.push(create(&table.name, columns));
            statements.extend(table.rules.iter().cloned());
            continue;
        }
        let there =
            columns_of(&mut tx, std::slice::from_ref(&table.name)).await?.remove(&table.name).unwrap_or_default();
        let mut new = table.columns.iter().filter(|column| !there.iter().any(|(name, _)| *name == column.name));
        if home.is_from_hub(&table.name) {
            // A newer hub may know more about it than this one.
            if new.next().is_some() {
                brought.left_out.push(format!("{}: some columns don't exist in this hub", in_words(&table.name)));
            }
            continue;
        }
        statements
            .extend(new.map(|column| format!("alter table public.{} add column {}", quoted(&table.name), column.made)));
    }
    let not_made = make(&mut tx, harmless(statements)).await?;
    home.announce_new_tables(&mut tx).await?;

    let known = tables_of(&mut tx).await?;
    let ties = ties(&mut tx).await?;
    for table in in_order(&tables, &ties) {
        if table.rows.is_empty() {
            continue;
        }
        let Some(arrived) = (match known.contains(&table.name) {
            true => arrive(&mut tx, table, &ties).await?,
            false => None,
        }) else {
            brought.left_out.push(format!("{}: this table doesn't fit into this hub", in_words(&table.name)));
            continue;
        };
        tracing::debug!(table = table.name, new = arrived.new, "Brought rows from another hub");
        brought.new += arrived.new;
        let words = match arrived.left_out {
            // A link only says that two things have to do with each other. Nobody misses it without one of them.
            _ if table.name == "links" => continue,
            0 => continue,
            1 => "1 entry belongs to something that isn't here, or its number is already used".into(),
            some => format!("{some} entries belong to something that isn't here, or their number is already used"),
        };
        brought.left_out.push(format!("{}: {words}", in_words(&table.name)));
    }
    // Some of what could not be made before needed the tables.
    let on_top = harmless(copy.on_top.clone());
    let not_made = make(&mut tx, not_made.into_iter().chain(on_top).collect()).await?;
    for statement in &not_made {
        tracing::warn!("A part of an export was left out: {}", statement.chars().take(200).collect::<String>());
    }
    Ok((brought, home.keeps(tx, begun).await?))
}

/// What people know a table by.
fn in_words(table: &str) -> String {
    let words = table.replace('_', " ");
    let mut letters = words.chars();
    letters.next().map(|first| first.to_uppercase().chain(letters).collect()).unwrap_or_default()
}

/// Makes what is not there yet. Returns what does not work here. One can need another one that comes later, so it goes on
/// for as long as something new works.
pub(crate) async fn make(tx: &mut PgConnection, mut waiting: Vec<String>) -> Result<Vec<String>> {
    loop {
        let before = waiting.len();
        let mut left = Vec::new();
        for statement in waiting {
            if !works(tx, &statement).await? {
                left.push(statement);
            }
        }
        if left.is_empty() || left.len() == before {
            return Ok(left);
        }
        waiting = left;
    }
}

/// Leaves out everything that does more than that.
fn harmless(mut statements: Vec<String>) -> Vec<String> {
    statements.retain(|statement| {
        let is_harmless = is_harmless(statement);
        if !is_harmless {
            tracing::warn!("An export wants something that no export has");
        }
        is_harmless
    });
    statements
}

/// Whether a statement can only add something of its own. More than one at a time cannot be prepared, so none can hide
/// behind another.
fn is_harmless(statement: &str) -> bool {
    const ADDS: [&str; 9] = [
        "create type public.",
        "create function public.",
        "create procedure public.",
        "create table public.",
        "create view public.",
        "create index ",
        "create unique index ",
        "create trigger ",
        "comment on ",
    ];
    let words = statement.trim_start().to_lowercase();
    let adds_to_a_table = || {
        let to = words.strip_prefix("alter table public.");
        to.is_some_and(|to| to.contains(" add constraint ") || to.contains(" add column "))
    };
    // What the hub itself keeps is in a schema of this name.
    (ADDS.iter().any(|begin| words.starts_with(begin)) || adds_to_a_table()) && !words.contains("hub.")
}

/// Runs a single statement. If it does not work, it is as if nobody had tried.
async fn works(tx: &mut PgConnection, statement: &str) -> Result<bool> {
    const THERE_ALREADY: [&str; 6] = ["42P07", "42710", "42723", "42701", "42P16", "23505"];
    let mut point = tx.begin().await?;
    let done = sqlx::query(AssertSqlSafe(statement.to_owned())).persistent(false).execute(&mut *point).await;
    match done {
        Ok(_) => {
            point.commit().await?;
            Ok(true)
        }
        Err(sqlx::Error::Database(error)) => {
            point.rollback().await?;
            Ok(THERE_ALREADY.contains(&error.code().unwrap_or_default().as_ref()))
        }
        Err(error) => Err(error.into()),
    }
}

/// What others refer to comes first. Tables that refer to each other come as they are.
fn in_order<'a>(tables: &[&'a TableCopy], ties: &[Tie]) -> Vec<&'a TableCopy> {
    let mut left = tables.to_vec();
    let mut order = Vec::new();
    while !left.is_empty() {
        let names: BTreeSet<&str> = left.iter().map(|table| table.name.as_str()).collect();
        let waits = |table: &&TableCopy| {
            let mut ties = ties.iter().filter(|tie| tie.child == table.name && tie.parent != tie.child);
            ties.any(|tie| names.contains(tie.parent.as_str()))
        };
        let (mut later, mut next): (Vec<_>, Vec<_>) = left.into_iter().partition(waits);
        if next.is_empty() {
            next = std::mem::take(&mut later);
        }
        order.extend(next);
        left = later;
    }
    order
}

struct Arrived {
    new: u64,
    left_out: u64,
}

/// Brings the rows of one table. `None` if they do not fit into the one that is here.
async fn arrive(tx: &mut PgConnection, table: &TableCopy, ties: &[Tie]) -> Result<Option<Arrived>> {
    let mut point = tx.begin().await?;
    match place(&mut point, table, ties).await {
        Ok(arrived) => {
            point.commit().await?;
            Ok(Some(arrived))
        }
        Err(sqlx::Error::Database(error)) => {
            tracing::warn!("The rows of a table do not fit in here: {error}");
            point.rollback().await?;
            Ok(None)
        }
        Err(error) => Err(error.into()),
    }
}

async fn place(tx: &mut PgConnection, table: &TableCopy, ties: &[Tie]) -> sqlx::Result<Arrived> {
    const AT_ONCE: usize = 500;
    let name = quoted(&table.name);
    let mut run = async |statement: String| -> sqlx::Result<u64> {
        Ok(sqlx::raw_sql(AssertSqlSafe(statement)).execute(&mut *tx).await?.rows_affected())
    };
    run("drop table if exists pg_temp.hub_arriving, pg_temp.hub_rows;
         create temp table hub_arriving (it jsonb not null) on commit drop"
        .into())
    .await?;
    for rows in table.rows.chunks(AT_ONCE) {
        let rows: Vec<&str> = rows.iter().map(|row| row.get()).collect();
        let note = "insert into pg_temp.hub_arriving select it::jsonb from unnest($1::text[]) n (it)";
        sqlx::query(note).bind(rows).execute(&mut *tx).await?;
    }
    // Not the columns that this hub works out, or that only it has.
    let written = "select a.attname::text from pg_attribute a
        where a.attrelid = to_regclass(format('public.%I', $1::text)) and a.attnum > 0 and not a.attisdropped
          and a.attgenerated = '' and a.attname = any($2) order by a.attnum";
    let theirs: Vec<&str> = table.columns.iter().map(|column| column.name.as_str()).collect();
    let written: Vec<String> = sqlx::query_scalar(written).bind(&table.name).bind(theirs).fetch_all(&mut *tx).await?;
    let columns =
        |of: &str| written.iter().map(|column| format!("{of}{}", quoted(column))).collect::<Vec<_>>().join(", ");

    let mut run = async |statement: String| -> sqlx::Result<u64> {
        Ok(sqlx::raw_sql(AssertSqlSafe(statement)).execute(&mut *tx).await?.rows_affected())
    };
    let new = "select it from pg_temp.hub_arriving";
    run(format!(
        "create temp table hub_rows on commit drop as
         select {} from ({new}) a, jsonb_populate_record(null::public.{name}, a.it) r",
        columns("r.")
    ))
    .await?;
    let all = run("select from pg_temp.hub_rows".into()).await?;
    loop {
        let mut lost = 0;
        for tie in ties.iter().filter(|tie| tie.child == table.name) {
            if !tie.columns.iter().all(|column| written.contains(column)) {
                continue;
            }
            let (on, refers, parent) = (tie.on(), tie.refers(), quoted(&tie.parent));
            let or_new = match tie.parent == table.name {
                true => format!(" and not exists (select from pg_temp.hub_rows p where {on})"),
                false => String::new(),
            };
            let missing = format!("{refers} and not exists (select from public.{parent} p where {on}){or_new}");
            let nothing: Vec<_> = tie.columns.iter().map(|column| format!("{} = null", quoted(column))).collect();
            lost += match tie.can_be_empty {
                true => run(format!("update pg_temp.hub_rows c set {} where {missing}", nothing.join(", "))).await?,
                false => run(format!("delete from pg_temp.hub_rows c where {missing}")).await?,
            };
        }
        if lost == 0 {
            break;
        }
    }
    let key = "select a.attname::text from pg_index i join pg_attribute a on a.attrelid = i.indrelid and a.attnum = any(i.indkey)
        where i.indisprimary and i.indrelid = to_regclass(format('public.%I', $1::text))";
    let key: Vec<String> = sqlx::query_scalar(key).bind(&table.name).fetch_all(&mut *tx).await?;
    let is = |one: &str, other: &str| {
        let row = |of: &str| format!("to_jsonb((select x from (select {}) x))", columns(&format!("{of}.")));
        format!("{} = {}", row(one), row(other))
    };
    let mut run = async |statement: String| -> sqlx::Result<u64> {
        Ok(sqlx::raw_sql(AssertSqlSafe(statement)).execute(&mut *tx).await?.rows_affected())
    };
    let has_key = !key.is_empty() && key.iter().all(|column| written.contains(column));
    let there = match has_key {
        true => {
            let same = key.iter().map(|column| format!("t.{0} = r.{0}", quoted(column)));
            same.collect::<Vec<_>>().join(" and ")
        }
        // Without a key, only a row that is the same in everything is the same one.
        false => is("t", "r"),
    };
    let new = run(format!(
        "insert into public.{name} ({}) overriding system value select {} from pg_temp.hub_rows r
         where not exists (select from public.{name} t where {there}) on conflict do nothing",
        columns(""),
        columns("r.")
    ))
    .await?;
    // An id is the same thing wherever it is, whatever happened to it since. A number can be something else here.
    let is_id = "(select format_type(a.atttypid, null) = 'uuid' from pg_attribute a where a.attrelid = 'pg_temp.hub_rows'::regclass
        and a.attname = $1)";
    let is_id: Option<bool> = match key.as_slice() {
        [one] if has_key => {
            sqlx::query_scalar(AssertSqlSafe(format!("select {is_id}"))).bind(one).fetch_one(&mut *tx).await?
        }
        _ => None,
    };
    let is_there = match is_id {
        Some(true) => there,
        _ => format!("{there} and {}", is("t", "r")),
    };
    let here =
        format!("select count(*) from pg_temp.hub_rows r where exists (select from public.{name} t where {is_there})");
    let here: i64 = sqlx::query_scalar(AssertSqlSafe(here)).fetch_one(&mut *tx).await?;
    count_on(tx, &table.name).await.map_err(|error| match error {
        crate::HomeError::Database(error) => error,
        other => sqlx::Error::Protocol(other.to_string()),
    })?;
    Ok(Arrived { new, left_out: all.saturating_sub(here as u64) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_export_can_only_add_something() {
        for good in [
            "CREATE FUNCTION public.f() RETURNS trigger LANGUAGE plpgsql AS $$ begin return null; end $$",
            "create table public.books (id uuid not null)",
            "alter table public.\"Reading notes\" add constraint x primary key (n)",
            "CREATE UNIQUE INDEX books_by ON public.books USING btree (id)",
        ] {
            assert!(is_harmless(good), "{good}");
        }
        for bad in [
            "drop table public.books",
            "CREATE OR REPLACE FUNCTION public.f() RETURNS int LANGUAGE sql AS 'select 1'",
            "alter table public.books disable trigger all",
            "create trigger x after insert on public.books execute function hub.keep_row()",
            "create function hub.tell_ids(ids text[]) returns void language sql as ''",
            "delete from public.books",
        ] {
            assert!(!is_harmless(bad), "{bad}");
        }
    }

    #[test]
    fn ids_change_wherever_they_are() {
        let (one, two) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let row = format!("{{\"id\": \"{one}\", \"people\": [\"{two}\", \"{one}\"]}}");
        let table = TableCopy {
            name: "x".into(),
            about: String::new(),
            columns: vec![],
            rules: vec![],
            rows: vec![RawValue::from_string(row).unwrap()],
        };
        let mut copy = DataCopy {
            format: DATA_FORMAT,
            person: one,
            audience: Audience::Private,
            parts: vec![],
            tables: vec![table],
            on_top: vec![],
        };
        rename(&mut copy, &HashMap::from([(one, two), (two, one)]));
        let expected = format!("{{\"id\": \"{two}\", \"people\": [\"{one}\", \"{two}\"]}}");
        assert_eq!(copy.tables[0].rows[0].get(), expected);
    }
}
