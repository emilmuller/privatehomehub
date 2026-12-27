//! What an assistant has made in a room for whoever it works for: tables, lists of words, functions and views. The tables of
//! the hub stay as they are, see [`columns`](crate::columns).
//!
//! The hub's database keeps how they are made as words, and their rows as JSON, for this audience only. It never runs any of
//! it, and nobody else can even see what the tables are called. Each room is made from that again.
//!
//! Only one change at a time counts, see [`keep`]. So what is unique in a room is unique for good, and whoever comes second
//! does it again with what is there now.

use std::collections::HashSet;

use hub_postgres::quote_name;
use hub_protocol::data::TableCopy;
use serde::{Deserialize, Serialize};
use sqlx::{AssertSqlSafe, FromRow, PgConnection, types::Json};
use uuid::Uuid;

use super::{Kept, run};
use crate::{
    Doer, Result,
    columns::details_of,
    moving::{self, Tie, WHO, create, quoted, ties},
    taking::{Shape, make},
    undo::{self, Change},
};

pub(crate) const TABLES: &str = "
    create table if not exists hub.made (
        one boolean primary key default true check (one),
        shape jsonb not null,
        keys jsonb not null default '{}',
        gone jsonb not null default '[]',
        renamed jsonb not null default '[]'
    );
    create table if not exists hub.made_rows (
        n bigint generated always as identity primary key,
        tab text not null,
        key jsonb not null,
        row jsonb not null
    );
    comment on table hub.made is 'How the tables are made that an assistant has made. Nothing in here ever runs them.';
    comment on column hub.made.keys is 'The columns that name a row, for each table that has some.';
    comment on column hub.made.gone is 'Columns that somebody has removed, for whoever undoes that.';
    comment on column hub.made.renamed is 'What columns were called before.';
    comment on column hub.made_rows.row is 'Without what is worked out.';
    create index if not exists made_rows_key on hub.made_rows (tab, md5(key::text));";

/// For the hub's database and all rooms.
pub(crate) const FUNCTIONS: &str = "
    create or replace function hub.part(it jsonb, names text[]) returns jsonb language sql immutable as
        $$ select jsonb_object_agg(n, it -> n) from unnest(names) n where it ? n $$;
    create or replace function hub.key_columns(tab text) returns text[] language sql stable as
        $$ select array_agg(a.attname::text order by a.attnum) from pg_index i
           join pg_attribute a on a.attrelid = i.indrelid and a.attnum = any(i.indkey)
           where i.indrelid = to_regclass(format('public.%I', tab)) and i.indisprimary and a.attname <> 'seen_by' $$;
    -- Those of a table that an assistant has made, in the hub's database.
    create or replace function hub.made_key(tab text) returns text[] language sql stable as $$ select null::text[] $$;
    create or replace function hub.worked_out(tab text) returns text[] language sql stable as
        $$ select coalesce(array_agg(a.attname::text), '{}') from pg_attribute a
           where a.attrelid = to_regclass(format('public.%I', tab)) and a.attgenerated <> '' and not a.attisdropped $$;";

/// Only for the hub's database.
pub(crate) const KEEPS: &str = "
    create or replace function hub.made_key(tab text) returns text[] language sql stable as
        $$ select array(select jsonb_array_elements_text(m.keys -> made_key.tab)) from hub.made m
           where m.seen_by = hub.writes() and jsonb_typeof(m.keys -> made_key.tab) = 'array' $$;
    create or replace function hub.keep_made(tabs text[], keys text[], was text[], new_keys text[], became text[]) returns void
    language plpgsql as $$
    declare
        one record;
        found bigint;
    begin
        for one in select * from unnest(tabs, keys, was, new_keys, became) with ordinality c (tab, key, was, new_key, became, n)
            order by n
        loop
            found := null;
            if one.was is not null then
                select m.n into found from hub.made_rows m where m.seen_by = hub.writes() and m.tab = one.tab
                    and md5(m.key::text) = md5(one.key::jsonb::text) and m.key = one.key::jsonb limit 1;
            end if;
            if found is not null and one.became is not null then
                update hub.made_rows set key = one.new_key::jsonb, row = one.became::jsonb where n = found;
            elsif found is not null then
                delete from hub.made_rows where n = found;
            elsif one.became is not null then
                insert into hub.made_rows (tab, key, row) values (one.tab, one.new_key::jsonb, one.became::jsonb);
            end if;
        end loop;
    end
    $$;
    -- Tells about these rows as if they were in the tables of the assistant.
    create or replace function hub.tell_made() returns trigger language plpgsql as $$
    declare one record;
    begin
        for one in execute case tg_op
            when 'INSERT' then 'select seen_by as whose, tab, array_agg(distinct it.value) filter (where length(it.value) = 36) as ids '
                'from new_rows, jsonb_each_text(key || row) it group by 1, 2'
            when 'DELETE' then 'select seen_by as whose, tab, array_agg(distinct it.value) filter (where length(it.value) = 36) as ids '
                'from old_rows, jsonb_each_text(key || row) it group by 1, 2'
            else 'select seen_by as whose, tab, array_agg(distinct it.value) filter (where length(it.value) = 36) as ids '
                'from (select * from old_rows union all select * from new_rows) r, jsonb_each_text(key || row) it group by 1, 2'
            end
        loop
            perform hub.say(one.whose, one.tab);
            if hub.quiet_in(one.tab) is not null then
                perform hub.say_ids(one.whose, one.ids);
            end if;
        end loop;
        return null;
    end
    $$;
    create or replace trigger hub_rows_added after insert on hub.made_rows referencing new table as new_rows
        for each statement execute function hub.tell_made();
    create or replace trigger hub_rows_changed after update on hub.made_rows
        referencing old table as old_rows new table as new_rows for each statement execute function hub.tell_made();
    create or replace trigger hub_rows_gone after delete on hub.made_rows referencing old table as old_rows
        for each statement execute function hub.tell_made();";

/// Changes with whatever is made, changed or dropped in this schema.
const FINGERPRINT: &str = "select md5(concat_ws(' ',
    (select string_agg(concat(oid, ':', xmin), ',' order by oid) from pg_class where relnamespace = s.oid),
    (select string_agg(concat(a.attrelid, '.', a.attnum, ':', a.xmin), ',' order by a.attrelid, a.attnum)
        from pg_attribute a join pg_class c on c.oid = a.attrelid where c.relnamespace = s.oid and a.attnum > 0),
    (select string_agg(concat(oid, ':', xmin), ',' order by oid) from pg_constraint where connamespace = s.oid),
    (select string_agg(concat(oid, ':', xmin), ',' order by oid) from pg_proc where pronamespace = s.oid),
    (select string_agg(concat(oid, ':', xmin), ',' order by oid) from pg_type where typnamespace = s.oid),
    (select string_agg(concat(t.oid, ':', t.xmin), ',' order by t.oid)
        from pg_trigger t join pg_class c on c.oid = t.tgrelid where c.relnamespace = s.oid),
    (select string_agg(concat(d.objoid, '.', d.objsubid, ':', d.xmin), ',' order by d.objoid, d.objsubid)
        from pg_description d join pg_class c on c.oid = d.objoid where c.relnamespace = s.oid)))
    from pg_namespace s where s.nspname = 'public'";

pub(super) async fn fingerprint(tx: &mut PgConnection) -> Result<String> {
    Ok(sqlx::query_scalar(FINGERPRINT).fetch_one(tx).await?)
}

impl Shape {
    pub(super) fn is_empty(&self) -> bool {
        self.parts.is_empty() && self.tables.is_empty() && self.on_top.is_empty()
    }

    pub(super) fn table(&self, name: &str) -> Option<&TableCopy> {
        self.tables.iter().find(|table| table.name == name)
    }

    /// What only this one has. A table that both have is only there with what is new about it.
    pub(super) fn without(&self, other: &Self) -> Self {
        let new = |ours: &[String], theirs: &[String]| -> Vec<String> {
            let theirs: HashSet<&String> = theirs.iter().collect();
            ours.iter().filter(|one| !theirs.contains(one)).cloned().collect()
        };
        let tables = self.tables.iter().filter_map(|table| {
            let Some(known) = other.table(&table.name) else { return Some(table.clone()) };
            let columns = table.columns.iter().filter(|column| !known.columns.contains(column));
            let (columns, rules) = (columns.cloned().collect::<Vec<_>>(), new(&table.rules, &known.rules));
            (!columns.is_empty() || !rules.is_empty()).then(|| TableCopy { columns, rules, ..table.clone() })
        });
        let tables = tables.collect();
        Self { parts: new(&self.parts, &other.parts), tables, on_top: new(&self.on_top, &other.on_top) }
    }

    /// What of this an assistant can't do to the hub's own tables, because the hub and everybody else rely on them.
    pub(super) fn refused(&self, hub: &Self) -> Option<String> {
        let mut gone = hub.without(self);
        for table in &mut gone.tables {
            // What it is for can be said in better words.
            table.rules.retain(|rule| !rule.starts_with("comment on"));
        }
        gone.tables.retain(|table| !table.rules.is_empty() || !table.columns.is_empty());
        if gone.tables.is_empty() && !gone.is_empty() {
            return Some("This view or function belongs to the hub and can't be changed".into());
        }
        let strict = |rule: &String| [" CHECK ", " UNIQUE ", " EXCLUDE "].iter().any(|word| rule.contains(word));
        let is_changed = |table: &&TableCopy| !table.columns.is_empty() || table.rules.iter().any(strict);
        let new = self.without(hub);
        let new = new.tables.iter().filter(|table| hub.table(&table.name).is_some()).find(is_changed);
        let name = &gone.tables.first().or(new)?.name;
        Some(format!(
            "“{name}” belongs to the hub, so its columns and rules stay as they are. What is added to its rows stands in \
             “{}”, with the same id. save_field makes that table and its columns by itself",
            details_of(name)
        ))
    }
}

/// Makes everything in a room that is not there yet. Returns what does not work there.
pub(super) async fn build(here: &mut PgConnection, hub: &Shape, known: &Shape, shape: &Shape) -> Result<Vec<String>> {
    run(here, "set local check_function_bodies = off").await?;
    let shape = shape.without(known);
    let mut statements = shape.parts.clone();
    for table in &shape.tables {
        let made = table.columns.iter().map(|column| column.made.as_str());
        if hub.table(&table.name).is_some() || known.table(&table.name).is_some() {
            statements.extend(made.map(|made| format!("alter table public.{} add column {made}", quoted(&table.name))));
        } else {
            statements.push(create(&table.name, made));
        }
        statements.extend(table.rules.iter().cloned());
    }
    statements.extend(shape.on_top.iter().cloned());
    let left = make(here, statements).await?;
    run(here, undo::TRIGGERS).await?;
    Ok(left)
}

/// What the assistant has made, as the hub's database knows it, with the columns that are gone as JSON.
pub(super) async fn shape(there: &mut PgConnection) -> Result<(Shape, String)> {
    let made: Option<(String, String)> =
        sqlx::query_as("select shape::text, gone::text from hub.made where seen_by = hub.writes()")
            .fetch_optional(there)
            .await?;
    let (shape, gone) = made.unwrap_or_else(|| ("{}".into(), "[]".into()));
    Ok((serde_json::from_str(&shape).unwrap_or_default(), gone))
}

/// A column that somebody has removed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Gone {
    tab: String,
    name: String,
    /// How it was made.
    made: String,
    /// The statement that says what it is for.
    about: Option<String>,
}

/// The columns that are gone when `was` has become `now`.
fn gone(before: Vec<Gone>, was: &Shape, now: &Shape, renamed: &[Renamed]) -> Vec<Gone> {
    let is_there = |table: &str, name: &str| {
        now.table(table).is_some_and(|table| table.columns.iter().any(|column| column.name == name))
    };
    let is_renamed = |table: &str, name: &str| renamed.iter().any(|one| one.tab == table && one.name == name);
    let mut all: Vec<Gone> = Vec::new();
    for table in was.tables.iter().filter(|table| now.table(&table.name).is_some()) {
        for column in &table.columns {
            if is_there(&table.name, &column.name) || is_renamed(&table.name, &column.name) {
                continue;
            }
            let on = [quote_name(&table.name), table.name.clone()].into_iter().flat_map(|table| {
                [quote_name(&column.name), column.name.clone()]
                    .map(|name| format!("comment on column public.{table}.{name} is "))
            });
            let on: Vec<String> = on.collect();
            let about = table.rules.iter().find(|rule| on.iter().any(|on| rule.starts_with(on)));
            all.push(Gone {
                tab: table.name.clone(),
                name: column.name.clone(),
                // Those that were added since have nothing in it.
                made: column.made.strip_suffix(" not null").unwrap_or(&column.made).to_owned(),
                about: about.cloned(),
            });
        }
    }
    let is_new = |one: &Gone| all.iter().any(|new| (&new.tab, &new.name) == (&one.tab, &one.name));
    let before = before
        .into_iter()
        .filter(|one| now.table(&one.tab).is_some() && !is_there(&one.tab, &one.name) && !is_new(one));
    let mut before: Vec<Gone> = before.collect();
    before.append(&mut all);
    before
}

/// What refers to the hub's tables from others. If something is deleted there, it has to be deleted here too.
pub(super) async fn ties_to_hub(here: &mut PgConnection, hub: &Shape) -> Result<Vec<Tie>> {
    let mut ties = ties(here).await?;
    ties.retain(|tie| hub.table(&tie.child).is_none() && hub.table(&tie.parent).is_some());
    Ok(ties)
}

/// Lets go of what is no longer there, apart from what is only `hidden`. Returns how many rows had to do with it.
pub(super) async fn let_go(here: &mut PgConnection, ties: &[Tie], hidden: &[Uuid]) -> Result<u64> {
    let mut count = 0;
    let hidden = hidden.iter().map(|id| format!("'{id}'")).collect::<Vec<_>>().join(", ");
    for tie in ties {
        let (child, parent) = (quoted(&tie.child), quoted(&tie.parent));
        let mut is_lost = format!("{} and not exists (select from public.{parent} p where {})", tie.refers(), tie.on());
        if let ([column], false) = (tie.columns.as_slice(), hidden.is_empty()) {
            is_lost += &format!(" and c.{}::text <> all(array[{hidden}])", quoted(column));
        }
        let nothing: Vec<_> = tie.columns.iter().map(|column| format!("{} = null", quoted(column))).collect();
        let statement = match tie.goes_along || !tie.can_be_empty {
            true => format!("delete from public.{child} c where {is_lost}"),
            false => format!("update public.{child} c set {} where {is_lost}", nothing.join(", ")),
        };
        count += sqlx::raw_sql(AssertSqlSafe(statement)).execute(&mut *here).await?.rows_affected();
    }
    Ok(count)
}

/// Another name for a column.
#[derive(Debug, Clone, FromRow, Serialize)]
struct Renamed {
    tab: String,
    name: String,
    into_name: String,
}

/// The rows that changed in tables of the assistant.
#[derive(Clone, Default)]
pub(super) struct Changes {
    renamed: Vec<Renamed>,
    tables: Vec<String>,
    /// The key and the row before, and the same after.
    was: Vec<Option<String>>,
    became: Vec<Option<String>>,
    keys: Vec<String>,
    new_keys: Vec<Option<String>>,
}

impl Changes {
    fn add(&mut self, table: String, [key, was, new_key, became]: [Option<String>; 4]) {
        self.tables.push(table);
        self.keys.push(key.or_else(|| new_key.clone()).unwrap_or_default());
        self.was.push(was);
        self.new_keys.push(new_key);
        self.became.push(became);
    }

    pub(super) fn is_empty(&self) -> bool {
        self.tables.is_empty()
    }

    /// Every id that stands in the new rows.
    pub(super) fn mentions(&self) -> Vec<Uuid> {
        let words = self.became.iter().flatten().flat_map(|row| row.split('"'));
        let ids: HashSet<Uuid> = words.filter(|word| word.len() == 36).filter_map(|word| word.parse().ok()).collect();
        ids.into_iter().collect()
    }
}

/// Makes these changes in the hub's database, for the audience of this login. `shape` is what has changed about the tables
/// themselves, and `here` is the room, which has all of their rows then. What the room looked like when the work began is
/// `since`: if something of this has changed meanwhile, nothing happens.
pub(super) async fn keep(
    there: &mut PgConnection,
    here: &mut PgConnection,
    audience: Uuid,
    since: &str,
    changes: &Changes,
    hub: &Shape,
    shape: Option<&Shape>,
) -> Result<Kept> {
    sqlx::query("select pg_advisory_xact_lock(hashtextextended($1::text, 0))")
        .bind(audience)
        .execute(&mut *there)
        .await?;
    let is_overtaken: bool = sqlx::query_scalar(
        "select exists (select from hub.touched_since($1::text::pg_snapshot) where tab in ('hub.made', 'hub.made_rows'))",
    )
    .bind(since)
    .fetch_one(&mut *there)
    .await?;
    if is_overtaken {
        return Ok(Kept::No);
    }
    // In the order in which it happened.
    sqlx::query(
        "with changed as (
             select tab, key::jsonb, was::jsonb, new_key::jsonb, became::jsonb, n
             from unnest($1::text[], $2::text[], $3::text[], $4::text[], $5::text[])
                 with ordinality c (tab, key, was, new_key, became, n)
         ), doer as (
             select string_to_array(nullif(current_setting('hub.doer', true), ''), ' ') as d
         )
         insert into hub.changes (deed, person, by_assistant, home, tab, was, became)
         select d[1]::uuid, nullif(d[2], 'nobody')::uuid, d[3] = 'assistant', nullif(array_to_string(d[4:], ' '), ''), tab,
             key || was, new_key || became
         from changed, doer where d is not null order by n",
    )
    .bind(&changes.tables)
    .bind(&changes.keys)
    .bind(&changes.was)
    .bind(&changes.new_keys)
    .bind(&changes.became)
    .execute(&mut *there)
    .await?;
    for Renamed { tab, name, into_name } in &changes.renamed {
        let renamed = sqlx::query("select hub.renamed_column($1, $2, $3)");
        renamed.bind(tab).bind(name).bind(into_name).execute(&mut *there).await?;
    }
    if !changes.is_empty() && Doer::now().is_some() {
        sqlx::query("select hub.say(hub.writes(), 'changes')").execute(&mut *there).await?;
    }
    let Some(shape) = shape else {
        sqlx::query("select hub.keep_made($1, $2, $3, $4, $5)")
            .bind(&changes.tables)
            .bind(&changes.keys)
            .bind(&changes.was)
            .bind(&changes.new_keys)
            .bind(&changes.became)
            .execute(there)
            .await?;
        return Ok(Kept::Yes);
    };
    let own: Vec<&TableCopy> = shape.tables.iter().filter(|table| hub.table(&table.name).is_none()).collect();
    let names: Vec<&str> = own.iter().map(|table| table.name.as_str()).collect();
    let keys = "select coalesce(jsonb_object_agg(t, hub.key_columns(t)), '{}')::text from unnest($1::text[]) t";
    let keys: String = sqlx::query_scalar(keys).bind(&names).fetch_one(&mut *here).await?;
    let (was, before) = self::shape(&mut *there).await?;
    let gone = gone(serde_json::from_str(&before).unwrap_or_default(), &was, shape, &changes.renamed);
    sqlx::query(
        "insert into hub.made as m (shape, keys, gone, renamed) values ($1, $2::text::jsonb, $3, $4) on conflict (seen_by, one)
         do update set shape = excluded.shape, keys = excluded.keys, gone = excluded.gone, renamed = m.renamed || excluded.renamed",
    )
    .bind(Json(shape))
    .bind(keys)
    .bind(Json(gone))
    .bind(Json(&changes.renamed))
    .execute(&mut *there)
    .await?;
    run(there, "create temp table hub_all_made (tab text, key jsonb, row jsonb) on commit drop").await?;
    // A new column or type changes rows as well, and nobody writes that down.
    run(here, "set local timezone = 'UTC'").await?;
    for table in own {
        let rows = format!(
            "select coalesce(hub.part(it, hub.key_columns($1)), it)::text, it::text
             from (select to_jsonb(t) - hub.worked_out($1) as it from public.{} t) t",
            quoted(&table.name)
        );
        let rows: Vec<(String, String)> =
            sqlx::query_as(AssertSqlSafe(rows)).bind(&table.name).fetch_all(&mut *here).await?;
        for rows in rows.chunks(5000) {
            let (keys, rows): (Vec<&str>, Vec<&str>) = rows.iter().map(|(key, row)| (&**key, &**row)).unzip();
            sqlx::query(
                "insert into pg_temp.hub_all_made (tab, key, row)
                 select $1, r.key::jsonb, r.row::jsonb from unnest($2::text[], $3::text[]) r (key, row)",
            )
            .bind(&table.name)
            .bind(keys)
            .bind(rows)
            .execute(&mut *there)
            .await?;
        }
    }
    // Most rows are as they were, and nobody has to look at those again. The same row can be there twice without a key.
    run(
        there,
        "create temp table hub_same_made on commit drop as
             select m.n, a.at from (select *, row_number() over (partition by tab, key, row) as nth from hub.made_rows
                                    where seen_by = hub.writes()) m
             full join (select *, ctid as at, row_number() over (partition by tab, key, row) as nth from pg_temp.hub_all_made) a
                 using (tab, key, row, nth);
         delete from hub.made_rows m using pg_temp.hub_same_made s where s.n = m.n and s.at is null;
         insert into hub.made_rows (tab, key, row)
             select a.tab, a.key, a.row from pg_temp.hub_all_made a join pg_temp.hub_same_made s on s.at = a.ctid
             where s.n is null;
         drop table pg_temp.hub_all_made, pg_temp.hub_same_made",
    )
    .await?;
    Ok(Kept::Yes)
}

/// Whether some of these rows can't be changed because they are there for others too, such as people.
pub(super) async fn belongs_to_others(there: &mut PgConnection, rows: &[Change]) -> Result<bool> {
    let ids: Vec<String> = rows
        .iter()
        .filter(|row| row.was.is_some() && WHO.contains(&&*row.table))
        .filter_map(|row| {
            serde_json::from_str::<serde_json::Value>(row.was.as_deref()?).ok()?["id"].as_str().map(str::to_owned)
        })
        .collect();
    let others = "select exists (select from entities where id::text = any($1) and seen_by <> hub.writes())";
    Ok(sqlx::query_scalar(others).bind(ids).fetch_one(there).await?)
}

/// Leaves nothing about these rows among the last changes, or about these tables. Returns the ids that the rows had.
pub(super) async fn forget(
    there: &mut PgConnection,
    rows: &[Change],
    made: &Changes,
    tables: &[String],
) -> Result<Vec<Uuid>> {
    let gone =
        rows.iter().filter(|row| row.became.is_none()).filter_map(|row| Some((&*row.table, row.was.as_deref()?)));
    let own = made.tables.iter().zip(&made.keys).zip(&made.became).filter(|(_, became)| became.is_none());
    let own = own.map(|((table, key), _)| (table.as_str(), key.as_str()));
    let (names, lines): (Vec<&str>, Vec<&str>) = gone.chain(own).unzip();
    // The hub can have written down a lot, and many rows can be gone. With `is true`, PostgreSQL looks for each change among
    // the keys. Without it, it can decide to compare every change with every key.
    let ids = "with moved as (
            select tab, line::jsonb as it from unnest($1::text[], $2::text[]) m (tab, line)
        ), tables as (
            select tab, hub.key_columns(tab) as names from (select distinct tab from moved) m
        ), keys as (
            select tab, coalesce(hub.part(it, names), it) as key from moved join tables using (tab)
        ), changes as (
            delete from hub.changes c using tables t where c.seen_by = hub.writes() and c.tab = t.tab
                and ((c.tab, (select jsonb_object_agg(n, coalesce(c.became, c.was) -> n) from unnest(t.names) n))
                     in (select tab, key from keys)) is true
        ), made as (
            delete from hub.changes c where c.seen_by = hub.writes() and c.tab = 'hub.made_rows'
                and ((coalesce(c.became, c.was) ->> 'tab', coalesce(c.became, c.was) -> 'key')
                     in (select tab, key from keys)) is true
        ), origins as (
            delete from hub.origins o where o.seen_by = hub.writes()
                and ((o.tab, o.key) in (select tab, key from keys)) is true
        ) select distinct it ->> 'id' from moved where it ->> 'id' is not null";
    let ids: Vec<String> = sqlx::query_scalar(ids).bind(names).bind(lines).fetch_all(&mut *there).await?;
    for query in [
        "delete from hub.changes where seen_by = hub.writes() and (tab = any($1)
             or tab = 'hub.made_rows' and coalesce(became, was) ->> 'tab' = any($1))",
        "delete from hub.origins where seen_by = hub.writes() and tab = any($1)",
    ] {
        sqlx::query(query).bind(tables).execute(&mut *there).await?;
    }
    Ok(ids.iter().filter_map(|id| id.parse().ok()).collect())
}

/// Brings rows into the room: all of them if it is new, and otherwise those with these keys.
pub(super) async fn bring(
    here: &mut PgConnection,
    there: &mut PgConnection,
    hub: &Shape,
    shape: &Shape,
    keys: Option<&[(String, String)]>,
) -> Result<()> {
    const ALL: &str = "select tab, null::text, jsonb_agg(key || row)::text from (
            select *, (row_number() over (partition by tab order by n) - 1) / 2000 as part
            from hub.made_rows where seen_by = hub.writes()
        ) r group by tab, part order by tab, part";
    const SOME: &str =
        "with k as (select distinct tab, key::jsonb as key from unnest($1::text[], $2::text[]) k (tab, key)),
            r as (select m.tab, jsonb_agg(m.key || m.row) as rows from hub.made_rows m join k
                      on m.tab = k.tab and md5(m.key::text) = md5(k.key::text) and m.key = k.key
                  where m.seen_by = hub.writes() group by m.tab)
        select k.tab, jsonb_agg(k.key)::text, coalesce((select r.rows from r where r.tab = k.tab), '[]')::text
        from k group by k.tab";
    let parts: Vec<(String, Option<String>, String)> = match keys {
        None => sqlx::query_as(ALL).fetch_all(there).await?,
        Some(keys) => {
            let (tables, keys): (Vec<&str>, Vec<&str>) = keys.iter().map(|(table, key)| (&**table, &**key)).unzip();
            sqlx::query_as(SOME).bind(tables).bind(keys).fetch_all(there).await?
        }
    };
    run(here, "set local session_replication_role = replica; set local timezone = 'UTC'").await?;
    for (table, keys, rows) in parts {
        let name = format!("public.{}", quoted(&table));
        let (columns, key): (Option<Vec<String>>, Option<Vec<String>>) = sqlx::query_as(
            "select (select array_agg(attname::text order by attnum) from pg_attribute
                     where attrelid = to_regclass($2) and attnum > 0 and not attisdropped and attgenerated = ''),
                 hub.key_columns($1)",
        )
        .bind(&table)
        .bind(&name)
        .fetch_one(&mut *here)
        .await?;
        let Some(columns) = columns else { continue };
        let same = key.map(|key| {
            let same = key.iter().map(|column| format!("t.{0} = r.{0}", quoted(column)));
            same.collect::<Vec<_>>().join(" and ")
        });
        let from = format!("jsonb_populate_recordset(null::{name}, $1::text::jsonb) r");
        let mut run = async |statement: String, rows: &str| {
            sqlx::query(AssertSqlSafe(statement)).bind(rows).execute(&mut *here).await
        };
        if let Some(keys) = keys {
            let gone = match same {
                Some(same) => format!("delete from {name} t using {from} where {same}"),
                None => format!(
                    "delete from {name} t where to_jsonb(t) - hub.worked_out({}) in (
                         select it from jsonb_array_elements($1::text::jsonb) it)",
                    hub_postgres::quote_text(&table)
                ),
            };
            run(gone, &keys).await?;
        }
        let columns = columns.iter().map(|column| quoted(column)).collect::<Vec<_>>().join(", ");
        run(format!("insert into {name} ({columns}) overriding system value select {columns} from {from}"), &rows)
            .await?;
    }
    if keys.is_none() {
        count_on(here, hub, shape).await?;
    }
    Ok(())
}

/// Numbers that count up by themselves go on behind those that are there.
pub(super) async fn count_on(here: &mut PgConnection, hub: &Shape, shape: &Shape) -> Result<()> {
    for table in shape.tables.iter().filter(|table| hub.table(&table.name).is_none()) {
        moving::count_on(here, &table.name).await?;
    }
    Ok(())
}

/// What a transaction in a room has changed, apart into the hub's tables and those of the assistant.
pub(super) async fn changes(here: &mut PgConnection, hub: &[String]) -> Result<Option<(Vec<Change>, Changes)>> {
    const MOST: i64 = 200_000;
    const WHAT: &str = "select r.tab, t.is_hubs, coalesce(hub.part(it.was, keys), it.was)::text, it.was::text,
            coalesce(hub.part(it.became, keys), it.became)::text, it.became::text
        from pg_temp.hub_recorded r
        cross join lateral (select r.tab = any($1) as is_hubs, hub.key_columns(r.tab) as keys,
                                   hub.worked_out(r.tab) as others) t
        cross join lateral (select case when is_hubs then r.was else r.was - others end as was,
                                   case when is_hubs then r.became else r.became - others end as became) it
        where to_regclass(format('public.%I', r.tab)) is not null order by r.id";
    run(here, "set local hub.records = 'off'").await?;
    let count: i64 = sqlx::query_scalar("select count(*) from pg_temp.hub_recorded").fetch_one(&mut *here).await?;
    if count > MOST {
        return Ok(None);
    }
    type Row = (String, bool, Option<String>, Option<String>, Option<String>, Option<String>);
    let (mut rows, mut made) = (Vec::new(), Changes::default());
    let what: Vec<Row> = sqlx::query_as(WHAT).bind(hub).fetch_all(&mut *here).await?;
    for (table, is_hubs, key, was, new_key, became) in what.into_iter().filter(|(.., was, _, became)| was != became) {
        match is_hubs {
            true => rows.push(Change { table, was, became }),
            false => made.add(table, [key, was, new_key, became]),
        }
    }
    let has_renamed: bool =
        sqlx::query_scalar("select to_regclass('pg_temp.hub_renamed') is not null").fetch_one(&mut *here).await?;
    if has_renamed {
        let renamed = "select tab, name, into_name from pg_temp.hub_renamed where tab <> all($1) order by n";
        made.renamed = sqlx::query_as(renamed).bind(hub).fetch_all(here).await?;
    }
    Ok(Some((rows, made)))
}
