//! Undoing changes to the rows of a database, whoever made them and whatever tables they are in.
//!
//! While a transaction [records](record), a trigger on every table writes down each row before and after a change.
//! [`undo`] goes through them backwards. Going back to a restore point does the same with everything that these people have
//! changed since.

use std::collections::{HashMap, HashSet};

use hub_postgres::quote_name;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::{AssertSqlSafe, FromRow, PgConnection};
use uuid::Uuid;

use crate::{columns::gets_columns, sql::starts_with};

/// More than that is not a small change any more. It would take as long to undo as a restore point.
const MOST_ROWS: usize = 2000;
const MOST_LETTERS: usize = 4_000_000;

/// Everything that a piece of work has changed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Recorded {
    /// The tables it created.
    pub tables: Vec<String>,
    /// Those that it gave to other tables.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub columns: Vec<NewColumn>,
    /// In the order in which it happened.
    pub rows: Vec<Change>,
}

impl Recorded {
    /// The first thing that was there before and is now gone or different, for whoever may only add. Rows that were made
    /// here or in `earlier` do not count, and filling in what was empty replaces nothing.
    pub fn replaces(&self, earlier: &[Self]) -> Option<String> {
        self.first_of_others(earlier, Change::replaced)
    }

    /// The same for what is gone altogether.
    pub fn deletes(&self, earlier: &[Self]) -> Option<String> {
        self.first_of_others(earlier, |change| change.replaced().filter(|_| change.became.is_none()))
    }

    fn first_of_others(&self, earlier: &[Self], what: impl Fn(&Change) -> Option<String>) -> Option<String> {
        let mut made: HashSet<&str> = HashSet::new();
        let mut first = None;
        for (change, is_here) in earlier
            .iter()
            .flat_map(|one| &one.rows)
            .map(|row| (row, false))
            .chain(self.rows.iter().map(|row| (row, true)))
        {
            let is_ours = change.was.as_deref().is_none_or(|was| made.remove(was));
            if is_ours {
                made.extend(change.became.as_deref());
            } else if is_here && first.is_none() {
                first = what(change);
            }
        }
        first
    }

    /// The ids of the things that it is about.
    pub fn things(&self) -> impl Iterator<Item = Uuid> {
        self.rows.iter().filter_map(Change::id)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, FromRow)]
pub struct NewColumn {
    #[sqlx(rename = "tab")]
    pub table: String,
    pub name: String,
}

/// Columns that only say when a row was changed.
pub(crate) const STAMPS: &[&str] = &["updated_at", "changed_at", "edited_at", "modified_at"];

/// One row, in the JSON of the database, which knows best how exact a number is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, FromRow)]
pub struct Change {
    #[sqlx(rename = "tab")]
    pub table: String,
    /// None for a new one.
    pub was: Option<String>,
    /// None for one that was deleted.
    pub became: Option<String>,
}

/// Writes down rows for [`record`], and puts one back. JSON shows times in the zone of the connection, so all of them use
/// the same one. Otherwise a row looks as if somebody has changed it.
///
/// A row that somebody else has changed since stays as it is, apart from the columns in which nothing has happened. It
/// answers with null if another row has to be back first, or gone.
///
/// Who sees a row is nowhere in it. It is always whoever this is done for.
pub(crate) const FUNCTIONS: &str = "
    create or replace function hub.record_row() returns trigger language plpgsql set timezone = 'UTC' as $$
    begin
        if tg_op = 'UPDATE' and old is not distinct from new then
            return null;
        end if;
        insert into pg_temp.hub_recorded (tab, was, became) values (tg_table_name,
            case when tg_op <> 'INSERT' then to_jsonb(old) - 'seen_by' end,
            case when tg_op <> 'DELETE' then to_jsonb(new) - 'seen_by' end);
        return null;
    end
    $$;
    create or replace function hub.record_table(tab text) returns void language plpgsql set timezone = 'UTC' as $$
    begin
        delete from pg_temp.hub_recorded r where r.tab = record_table.tab;
        execute format('insert into pg_temp.hub_recorded (tab, became) select %1$L, to_jsonb(t) - ''seen_by'' from public.%1$I t', tab);
    end
    $$;
    create or replace function hub.put_back(tab text, was jsonb, became jsonb) returns boolean language plpgsql
    set timezone = 'UTC' as $$
    declare
        target regclass := to_regclass(format('public.%I', tab));
        names text;
        same text;
        key text;
        is_there boolean;
        done bigint;
    begin
        if target is null then
            return false;
        end if;
        perform hub.bring_columns_back(tab, was);
        if became is null then
            select string_agg(quote_ident(a.attname), ', ') into names from pg_attribute a
            where a.attrelid = target and a.attnum > 0 and not a.attisdropped and a.attgenerated = '' and was ? a.attname;
            execute format('insert into %1$s (%2$s) overriding system value '
                'select %2$s from jsonb_populate_record(null::%1$s, $1) on conflict do nothing', target, names) using was;
            get diagnostics done = row_count;
            return done > 0;
        end if;
        -- It is found by its key and by the columns that were changed. Without a key, all of them have to be the same.
        select string_agg(format('to_jsonb(t) -> %1$L is not distinct from $2 -> %1$L', a.attname), ' and ') into same
        from pg_attribute a
        where a.attrelid = target and a.attnum > 0 and not a.attisdropped and became ? a.attname and (
            was is null or was -> a.attname is distinct from became -> a.attname
            or not exists (select from pg_index i where i.indrelid = target and i.indisprimary)
            or exists (select from pg_index i where i.indrelid = target and i.indisprimary and a.attnum = any(i.indkey)));
        if was is null then
            execute format('delete from %1$s where ctid = (select t.ctid from %1$s t where %2$s limit 1)', target, same) using was, became;
            get diagnostics done = row_count;
            -- It went together with what it belonged to, or somebody has deleted it.
            select string_agg(format('to_jsonb(t) -> %1$L = $1 -> %1$L', a.attname), ' and ') into key
            from pg_index i join pg_attribute a on a.attrelid = i.indrelid and a.attnum = any(i.indkey)
            where i.indrelid = target and i.indisprimary and a.attname <> 'seen_by';
            if done = 0 and key is not null then
                execute format('select exists (select from %1$s t where %2$s)', target, key) into is_there using became;
                return not is_there;
            end if;
            return done > 0;
        else
            select string_agg(format('%1$I = r.%1$I', a.attname), ', ') into names from pg_attribute a
            where a.attrelid = target and a.attnum > 0 and not a.attisdropped and a.attgenerated = ''
                and was -> a.attname is distinct from became -> a.attname;
            if names is null then
                return true;
            end if;
            execute format('update %1$s set %2$s from jsonb_populate_record(null::%1$s, $1) r '
                'where %1$s.ctid = (select t.ctid from %1$s t where %3$s limit 1)', target, names, same) using was, became;
        end if;
        get diagnostics done = row_count;
        return done > 0;
    exception
        when foreign_key_violation then
            return null;
        when unique_violation or check_violation or not_null_violation then
            return false;
    end
    $$;
";

/// Costs next to nothing while nobody records.
pub(crate) const TRIGGERS: &str = "
    do $$
    declare silent regclass;
    begin
        for silent in
            select c.oid from pg_class c
            where c.relnamespace = 'public'::regnamespace and c.relkind in ('r', 'p') and not c.relispartition
              and pg_has_role(c.relowner, 'usage')
              and not exists (select from pg_trigger t where t.tgrelid = c.oid and t.tgname = 'hub_rows_recorded')
        loop
            execute format('create trigger hub_rows_recorded after insert or update or delete on %s for each row '
                'when (current_setting(''hub.records'', true) = ''on'') execute function hub.record_row()', silent);
        end loop;
    end
    $$;
";

const TABLES: &str = "select relname::text from pg_class
    where relnamespace = 'public'::regnamespace and relkind in ('r', 'p') and not relispartition order by oid";

const COLUMNS: &str = "select c.relname::text as tab, a.attname::text as name from pg_class c
    join pg_attribute a on a.attrelid = c.oid and a.attnum > 0 and not a.attisdropped
    where c.relnamespace = 'public'::regnamespace and c.relkind in ('r', 'p') and not c.relispartition
    order by c.oid, a.attnum";

/// What is there before the work begins.
pub struct Recording {
    tables: Vec<String>,
    columns: HashSet<NewColumn>,
}

/// A table that a transaction has made, for telling people about it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NewTable {
    pub name: String,
    /// What it is for, if whoever made it has written that down.
    pub about: Option<String>,
    /// The first rows in it, as if somebody had added them one by one.
    pub rows: Vec<Change>,
    /// How many there are.
    pub how_many: usize,
}

/// Looks into tables that this transaction has made, such as [`Recorded::tables`]. Of each, it takes at most so many rows.
pub async fn new_tables(tx: &mut PgConnection, names: &[String], most: usize) -> sqlx::Result<Vec<NewTable>> {
    let mut all = Vec::new();
    for name in names {
        let (quoted, about): (String, Option<String>) =
            sqlx::query_as("select quote_ident($1), obj_description(quote_ident($1)::regclass, 'pg_class')")
                .bind(name)
                .fetch_one(&mut *tx)
                .await?;
        let how_many: i64 =
            sqlx::query_scalar(AssertSqlSafe(format!("select count(*) from {quoted}"))).fetch_one(&mut *tx).await?;
        let rows = format!("select to_jsonb(one)::text from {quoted} one limit $1");
        let rows: Vec<String> = sqlx::query_scalar(AssertSqlSafe(rows)).bind(most as i64).fetch_all(&mut *tx).await?;
        let rows = rows.into_iter().map(|row| Change { table: name.clone(), was: None, became: Some(row) });
        all.push(NewTable { name: name.clone(), about, rows: rows.collect(), how_many: how_many as usize });
    }
    Ok(all)
}

/// Whether these changes can be undone row by row. What changes the shape of the database cannot, except for new tables and
/// columns, and neither can programs, because nobody knows what they do.
pub fn can_undo(statement: &str) -> bool {
    const ROWS: &[&str] = &["insert", "update", "delete", "merge", "with", "select"];
    const NEW: &[&str] = &["create table", "create index", "create unique index", "comment on"];
    starts_with(statement, ROWS) || starts_with(statement, NEW) || gets_columns(statement).is_some()
}

/// The names of all tables that are there now.
pub async fn tables(tx: &mut PgConnection) -> sqlx::Result<Vec<String>> {
    sqlx::query_scalar(TABLES).fetch_all(tx).await
}

/// Writes down everything that this transaction changes from now on.
pub async fn record(tx: &mut PgConnection) -> sqlx::Result<Recording> {
    let tables = tables(tx).await?;
    let columns = sqlx::query_as(COLUMNS).fetch_all(&mut *tx).await?.into_iter().collect();
    sqlx::raw_sql(
        "create temp table hub_recorded
            (id bigint generated always as identity, tab text not null, was jsonb, became jsonb) on commit drop;
         -- What is deleted together with something else is deleted by whoever owns the tables.
         grant insert on pg_temp.hub_recorded to public;
         set local hub.records = 'on'",
    )
    .execute(tx)
    .await?;
    Ok(Recording { tables, columns })
}

impl Recorded {
    /// What undoes this. Undoing that makes the changes again.
    pub(crate) fn turned_around(&self) -> Self {
        let turned = |change: &Change| Change {
            table: change.table.clone(),
            was: change.became.clone(),
            became: change.was.clone(),
        };
        Self { rows: self.rows.iter().rev().map(turned).collect(), ..Self::default() }
    }
}

impl Recording {
    /// Also writes down what is in the tables that were made meanwhile. They had no trigger while they were filled.
    pub(crate) async fn new_tables(&self, tx: &mut PgConnection) -> sqlx::Result<Vec<String>> {
        let mut tables = tables(tx).await?;
        tables.retain(|table| !self.tables.contains(table));
        for table in &tables {
            sqlx::query("select hub.record_table($1)").bind(table).execute(&mut *tx).await?;
        }
        Ok(tables)
    }

    /// What was changed until now. None if that is too much to keep.
    pub async fn so_far(&self, tx: &mut PgConnection) -> sqlx::Result<Option<Recorded>> {
        let tables = self.new_tables(tx).await?;
        let mut columns: Vec<NewColumn> = sqlx::query_as(COLUMNS).fetch_all(&mut *tx).await?;
        columns.retain(|column| !self.columns.contains(column) && !tables.contains(&column.table));
        let (count, letters): (i64, i64) = sqlx::query_as(
            "select count(*), coalesce(sum(length(concat(was, became))), 0)::bigint from pg_temp.hub_recorded",
        )
        .fetch_one(&mut *tx)
        .await?;
        if count as usize > MOST_ROWS || letters as usize > MOST_LETTERS {
            return Ok(None);
        }
        let rows = sqlx::query_as("select tab, was::text, became::text from pg_temp.hub_recorded order by id");
        Ok(Some(Recorded { tables, columns, rows: rows.fetch_all(tx).await? }))
    }
}

/// Puts everything back in one transaction. Returns how many changes had to stay, because somebody has changed the same
/// things since, and drops new tables and columns only when nobody uses them.
pub async fn undo(tx: &mut PgConnection, recorded: &Recorded) -> sqlx::Result<usize> {
    let mut stayed = 0;
    let keys = keys(tx).await?;
    let mut left: Vec<(&Change, String)> = Vec::new();
    for change in recorded.rows.iter().rev() {
        left.push((change, format!("{} {}", change.table, change.key(keys.get(&change.table)))));
    }
    // When something is deleted together with what belongs to it, it is not certain what was written down first.
    while !left.is_empty() {
        let before = left.len();
        let mut has_to_wait = HashSet::new();
        let mut later = Vec::new();
        for (change, row) in left {
            // What happened to one row is only undone in the right order.
            let is_back = match has_to_wait.contains(&row) {
                true => None,
                false => put_back(tx, change).await?,
            };
            match is_back {
                Some(is_back) => stayed += usize::from(!is_back),
                None => {
                    has_to_wait.insert(row.clone());
                    later.push((change, row));
                }
            }
        }
        if later.len() == before {
            stayed += before;
            break;
        }
        left = later;
    }
    for column in recorded.columns.iter().rev() {
        stayed += usize::from(!drop_unused(tx, column).await?);
    }
    for table in recorded.tables.iter().rev() {
        let drop = "
            do $$
            declare is_used boolean;
            begin
                if to_regclass({table}) is not null then
                    execute format('select exists (select from %s)', to_regclass({table})) into is_used;
                    if not is_used then
                        execute format('drop table %s', to_regclass({table}));
                    end if;
                end if;
            exception when dependent_objects_still_exist then
                null;
            end
            $$";
        let name: String = sqlx::query_scalar("select quote_literal(format('public.%I', $1::text))")
            .bind(table)
            .fetch_one(&mut *tx)
            .await?;
        sqlx::raw_sql(AssertSqlSafe(drop.replace("{table}", &name))).execute(&mut *tx).await?;
        let is_there: bool = sqlx::query_scalar("select to_regclass(format('public.%I', $1::text)) is not null")
            .bind(table)
            .fetch_one(&mut *tx)
            .await?;
        stayed += usize::from(is_there);
    }
    Ok(stayed)
}

/// Whether it is gone, which it is not as long as there is something in it apart from what every row has there.
async fn drop_unused(tx: &mut PgConnection, NewColumn { table, name }: &NewColumn) -> sqlx::Result<bool> {
    let usual: Option<Option<String>> = sqlx::query_scalar(
        "select pg_get_expr(d.adbin, d.adrelid) from pg_attribute a
             left join pg_attrdef d on d.adrelid = a.attrelid and d.adnum = a.attnum
         where a.attrelid = to_regclass(format('public.%I', $1::text)) and a.attname = $2 and not a.attisdropped",
    )
    .bind(table)
    .bind(name)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(usual) = usual else { return Ok(true) };
    let (table, name) = (quote_name(table), quote_name(name));
    let usual = usual.unwrap_or_else(|| "null".into());
    let is_used = format!("select exists (select from public.{table} where {name} is distinct from ({usual}))");
    if sqlx::query_scalar(AssertSqlSafe(is_used)).fetch_one(&mut *tx).await? {
        return Ok(false);
    }
    // A view can have been made of it since.
    let drop = format!(
        "do $drop$ begin alter table public.{table} drop column {name};
         exception when dependent_objects_still_exist then null; end $drop$"
    );
    sqlx::raw_sql(AssertSqlSafe(drop)).execute(tx).await?;
    Ok(true)
}

async fn put_back(tx: &mut PgConnection, Change { table, was, became }: &Change) -> sqlx::Result<Option<bool>> {
    let back = sqlx::query_scalar("select hub.put_back($1, $2::text::jsonb, $3::text::jsonb)");
    back.bind(table).bind(was).bind(became).fetch_one(tx).await
}

/// The columns that name a row, for every table that has some.
pub async fn keys(tx: &mut PgConnection) -> sqlx::Result<HashMap<String, Vec<String>>> {
    let keys: Vec<(String, Vec<String>)> = sqlx::query_as(
        "select c.relname::text, array_agg(a.attname::text) from pg_index i
             join pg_class c on c.oid = i.indrelid and c.relnamespace = 'public'::regnamespace
             join pg_attribute a on a.attrelid = i.indrelid and a.attnum = any(i.indkey)
         where i.indisprimary and a.attname <> 'seen_by' group by c.oid, c.relname",
    )
    .fetch_all(tx)
    .await?;
    Ok(keys.into_iter().collect())
}

impl Change {
    /// The id of the thing that it is about.
    pub(crate) fn id(&self) -> Option<Uuid> {
        let row: Value = serde_json::from_str(self.became.as_ref().or(self.was.as_ref())?).ok()?;
        row["id"].as_str()?.parse().ok()
    }

    /// What stood in this row and does not any more.
    fn replaced(&self) -> Option<String> {
        let row = |text: &Option<String>| serde_json::from_str::<Value>(text.as_deref()?).ok();
        let (was, became) = (row(&self.was)?, row(&self.became));
        let is_empty = |value: &Value| match value {
            Value::Null => true,
            Value::String(text) => text.trim().is_empty(),
            Value::Array(all) => all.is_empty(),
            Value::Object(all) => all.is_empty(),
            Value::Bool(_) | Value::Number(_) => false,
        };
        let Some(became) = became else { return Some(format!("a row of {}", self.table)) };
        let is_replaced = |(column, value): &(&String, &Value)| {
            !is_empty(value) && became[column.as_str()] != **value && !STAMPS.contains(&column.as_str())
        };
        was.as_object()?.iter().find(is_replaced).map(|(column, _)| format!("{column} in {}", self.table))
    }

    /// The same for every change of one row, unless it has no key.
    fn key(&self, columns: Option<&Vec<String>>) -> String {
        let row = self.became.as_ref().or(self.was.as_ref()).map_or("", String::as_str);
        let Some(columns) = columns else { return row.into() };
        let row: Value = serde_json::from_str(row).unwrap_or_default();
        columns.iter().map(|column| format!("{} ", row[column])).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn change(was: Option<&str>, became: Option<&str>) -> Change {
        Change { table: "events".into(), was: was.map(Into::into), became: became.map(Into::into) }
    }

    fn recorded(rows: impl IntoIterator<Item = Change>) -> Recorded {
        Recorded { rows: rows.into_iter().collect(), ..Recorded::default() }
    }

    #[test]
    fn it_knows_what_was_there_before() {
        let dinner = r#"{"id": 1, "notes": "Pesto", "place": null, "tags": [], "done": false, "updated_at": "1"}"#;
        let replaces = |became: Option<&str>| recorded([change(Some(dinner), became)]).replaces(&[]);
        let filled = r#"{"id": 1, "notes": "Pesto", "place": "Oslo", "tags": ["a"], "done": false, "updated_at": "2"}"#;
        assert_eq!(replaces(Some(filled)), None);
        assert_eq!(replaces(Some(&dinner.replace("Pesto", "Pesto, without nuts"))).unwrap(), "notes in events");
        assert_eq!(replaces(Some(&dinner.replace("false", "true"))).unwrap(), "done in events");
        assert_eq!(replaces(None).unwrap(), "a row of events");
        let deletes = |became: Option<&str>| recorded([change(Some(dinner), became)]).deletes(&[]);
        assert_eq!(deletes(Some(&dinner.replace("Pesto", "Pesto, without nuts"))), None);
        assert_eq!(deletes(None).unwrap(), "a row of events");

        // What it made itself, it can also change, also in a later step.
        let [first, second] = [r#"{"id": 2, "notes": "a"}"#, r#"{"id": 2, "notes": "b"}"#];
        let made = recorded([change(None, Some(first))]);
        let corrected = recorded([change(Some(first), Some(second)), change(Some(second), None)]);
        assert_eq!(corrected.replaces(&[made]), None);
        assert_eq!(corrected.replaces(&[]).unwrap(), "notes in events");
    }
}
