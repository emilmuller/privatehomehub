//! New columns for a table, and other names for them. Whoever removes one can undo that, like everything else that somebody
//! changes: its values are written down like all others, and so is what it was.
//!
//! The tables of the hub stay as they are. What people and the AI add to one of them is in a table beside it with the same
//! keys, see [`details_of`]. So a newer hub can change its own tables without coming across a column that somebody else has
//! made, and PostgreSQL can tell whether a program has read what was only added for this home.

use hub_postgres::{quote_name, quote_text};
use sqlx::{AssertSqlSafe, PgConnection};
use uuid::Uuid;

use crate::{Result, moving::run, undo};

pub(crate) const DETAILS: &str = "_details";

/// The table for what is added to one of the hub, such as `people_details`.
pub fn details_of(table: &str) -> String {
    format!("{table}{DETAILS}")
}

/// The statements that make it. Every row is about the thing with the same id.
pub fn making_details_of(table: &str) -> [String; 2] {
    let details = quote_name(&details_of(table));
    let about =
        format!("What was added about each thing in {table}, with a column for every field. save_field writes it.");
    [
        format!(
            "create table if not exists public.{details} (id uuid primary key references entities on delete cascade)"
        ),
        format!("comment on table public.{details} is {}", quote_text(&about)),
    ]
}

/// What rooms and the hub's database do with columns. What somebody has removed is in `hub.made`, and a room knows it while
/// something is changed there, see [`rooms`](crate::rooms).
pub(crate) const FUNCTIONS: &str = r"
    create or replace function hub.remove_column(tab text, name text) returns void language plpgsql as $$
    begin
        execute format('alter table public.%I alter column %I drop not null', tab, name);
        -- So that every value is written down.
        execute format('update public.%1$I set %2$I = null where %2$I is not null', tab, name);
        execute format('alter table public.%I drop column %I', tab, name);
    end
    $$;
    create or replace function hub.rename_column(tab text, name text, into_name text) returns void language plpgsql as $$
    begin
        execute format('alter table public.%I rename column %I to %I', tab, name, into_name);
        create temp table if not exists hub_renamed
            (n bigint generated always as identity, tab text, name text, into_name text) on commit drop;
        insert into pg_temp.hub_renamed (tab, name, into_name) values (tab, name, into_name);
    end
    $$;
    create or replace function hub.know_gone(gone jsonb) returns void language plpgsql as $$
    begin
        create temp table if not exists hub_gone (tab text, name text, made text, about text) on commit drop;
        insert into pg_temp.hub_gone
            select * from jsonb_to_recordset(gone) as g (tab text, name text, made text, about text);
    end
    $$;
    create or replace function hub.bring_columns_back(tab text, line jsonb) returns void language plpgsql as $$
    -- Those that this row had a value in.
    declare gone record;
    begin
        if line is null or to_regclass('pg_temp.hub_gone') is null then
            return;
        end if;
        for gone in
            select g.* from pg_temp.hub_gone g where g.tab = bring_columns_back.tab and line ->> g.name is not null
                and not exists (select from pg_attribute a where a.attrelid = to_regclass(format('public.%I', g.tab))
                    and a.attname = g.name and not a.attisdropped)
        loop
            execute format('alter table public.%I add column %s', tab, gone.made);
            if gone.about is not null then
                execute gone.about;
            end if;
        end loop;
    end
    $$;
    create or replace function hub.renamed_column(tab text, name text, into_name text) returns void language plpgsql as $$
    -- In what was written down about it.
    begin
        update hub.origins o set says = o.says - name || jsonb_build_object(into_name, o.says -> name)
        where o.seen_by = hub.writes() and o.tab = renamed_column.tab and o.says ? name;
        update hub.changes c set was = c.was - name || jsonb_build_object(into_name, c.was -> name)
        where c.seen_by = hub.writes() and c.tab = renamed_column.tab and c.was ? name;
        update hub.changes c set became = c.became - name || jsonb_build_object(into_name, c.became -> name)
        where c.seen_by = hub.writes() and c.tab = renamed_column.tab and c.became ? name;
    end
    $$;
    create or replace function hub.called(tab text, name text) returns text[] language plpgsql stable as $$
    -- What a column is called, and what it was called before.
    begin
        return (with recursive called (name) as (
            select called.name
            union
            select r ->> 'name' from called c join hub.made m on m.seen_by = hub.writes(), jsonb_array_elements(m.renamed) r
            where r ->> 'tab' = called.tab and r ->> 'into_name' = c.name
        ) select array_agg(c.name) from called c);
    end
    $$;
    create or replace function hub.forget_values(tab text, key jsonb, names text[]) returns void language plpgsql as $$
    -- Of one row. The rows of the assistant's tables are written down once more, for restore points, where columns have the
    -- names that they had then.
    begin
        update hub.changes c set was = c.was - names, became = c.became - names
        where c.seen_by = hub.writes() and c.tab = forget_values.tab
            and coalesce(c.became, c.was) @> forget_values.key;
        names := array(select unnest(hub.called(tab, n)) from unnest(names) n);
        update hub.changes c set was = jsonb_set(c.was, '{row}', (c.was -> 'row') - names),
            became = jsonb_set(c.became, '{row}', (c.became -> 'row') - names)
        where c.seen_by = hub.writes() and c.tab = 'hub.made_rows'
            and coalesce(c.became, c.was) @> jsonb_build_object('tab', forget_values.tab, 'key', forget_values.key);
    end
    $$;
    create or replace function hub.made_without(made jsonb, tab text, names text[]) returns jsonb language plpgsql immutable as $$
    -- How the tables are made, as if this one had never had such a column.
    declare word text := '\m(' || (select string_agg(regexp_replace(n, '(\W)', '\\\1', 'g'), '|') from unnest(names) n) || ')\M';
    begin
        return made || jsonb_build_object(
            'gone', (select coalesce(jsonb_agg(g order by at), '[]') from jsonb_array_elements(made -> 'gone') with ordinality as x (g, at)
                where g ->> 'tab' <> made_without.tab or g ->> 'name' <> all (names)),
            'renamed', (select coalesce(jsonb_agg(r order by at), '[]') from jsonb_array_elements(made -> 'renamed') with ordinality as x (r, at)
                where r ->> 'tab' <> made_without.tab or r ->> 'name' <> all (names)),
            'shape', made -> 'shape' || jsonb_build_object(
                'tables', (select coalesce(jsonb_agg(case when t ->> 'name' <> made_without.tab then t else t || jsonb_build_object(
                        'columns', (select coalesce(jsonb_agg(c order by n), '[]') from jsonb_array_elements(t -> 'columns') with ordinality as y (c, n)
                            where c ->> 'name' <> all (names)),
                        'rules', (select coalesce(jsonb_agg(r order by n), '[]') from jsonb_array_elements(t -> 'rules') with ordinality as y (r, n)
                            where r #>> '{}' !~ word)) end order by at), '[]')
                    from jsonb_array_elements(made -> 'shape' -> 'tables') with ordinality as x (t, at)),
                'on_top', (select coalesce(jsonb_agg(o order by at), '[]') from jsonb_array_elements(made -> 'shape' -> 'on_top') with ordinality as x (o, at)
                    where strpos(o #>> '{}', made_without.tab) = 0 or o #>> '{}' !~ word)));
    end
    $$;
    create or replace function hub.forget_field(tab text, name text, id uuid) returns void language plpgsql as $$
    declare
        itself jsonb := jsonb_build_object('id', id);
        names text[] := hub.called(tab, name);
    begin
        perform hub.forget_values(tab, itself, array[name]);
        -- Every row has all columns, so what happened to others gives away what this one was called.
        update hub.changes c set was = c.was - name, became = c.became - name
        where c.seen_by = hub.writes() and c.tab = forget_field.tab and (c.was ? name or c.became ? name)
            and coalesce(c.became ->> name, c.was ->> name) is null;
        update hub.changes c set
            was = jsonb_set(c.was, '{row}', (select jsonb_object_agg(k, v) from jsonb_each(c.was -> 'row') as r (k, v)
                where k <> all (names) or v <> 'null')),
            became = jsonb_set(c.became, '{row}', (select jsonb_object_agg(k, v) from jsonb_each(c.became -> 'row') as r (k, v)
                where k <> all (names) or v <> 'null'))
        where c.seen_by = hub.writes() and c.tab = 'hub.made_rows' and coalesce(c.became, c.was) ->> 'tab' = forget_field.tab
            and (c.was -> 'row' ?| names or c.became -> 'row' ?| names);
        delete from hub.changes c
        where c.seen_by = hub.writes() and c.tab = forget_field.tab and coalesce(c.became, c.was) @> itself
            and jsonb_strip_nulls(coalesce(c.was, '{}') - 'id') = jsonb_strip_nulls(coalesce(c.became, '{}') - 'id');
        update hub.origins o set says = o.says - name
        where o.seen_by = hub.writes() and o.tab = forget_field.tab and o.says ? name
            and (o.key @> itself or o.says ->> name is null);
        delete from hub.origins o
        where o.seen_by = hub.writes() and o.tab = forget_field.tab and o.key @> itself and o.says = '{}';

        -- Without anything in it, now or before, the column itself is nobody's business any more.
        if exists (select from hub.made m, jsonb_array_elements(m.shape -> 'tables') t, jsonb_array_elements(t -> 'columns') c
                where m.seen_by = hub.writes() and t ->> 'name' = forget_field.tab and c ->> 'name' = forget_field.name)
            or exists (select from hub.changes c where c.seen_by = hub.writes() and c.tab = forget_field.tab
                and coalesce(c.became ->> forget_field.name, c.was ->> forget_field.name) is not null) then
            perform hub.say(hub.writes(), 'changes');
            return;
        end if;
        update hub.made m set (shape, gone, renamed) = (
            select w -> 'shape', w -> 'gone', w -> 'renamed' from hub.made_without(to_jsonb(m), forget_field.tab, names) w)
        where m.seen_by = hub.writes();
        update hub.changes c set was = hub.made_without(c.was, forget_field.tab, names),
            became = hub.made_without(c.became, forget_field.tab, names)
        where c.seen_by = hub.writes() and c.tab = 'hub.made' and exists (
                select from unnest(names) n where strpos(c.was::text, n) > 0 or strpos(c.became::text, n) > 0);
        perform hub.say(hub.writes(), 'changes');
    end
    $$;
";

/// The statements for a new column. `kind` is a type of PostgreSQL. A table that has such a column already stays as it is.
pub fn adding(table: &str, name: &str, kind: &str, about: &str) -> Vec<String> {
    let (table, name) = (quote_name(table), quote_name(name));
    let mut statements = vec![format!("alter table public.{table} add column if not exists {name} {kind}")];
    if !about.trim().is_empty() {
        statements.push(format!("comment on column public.{table}.{name} is {}", quote_text(about.trim())));
    }
    statements
}

/// The statement for another type. The values that are there stay, as long as they are something of that type too.
pub fn retyping(table: &str, name: &str, kind: &str) -> String {
    let (table, name) = (quote_name(table), quote_name(name));
    format!("alter table public.{table} alter column {name} type {kind} using {name}::text::{kind}")
}

pub async fn add(tx: &mut PgConnection, table: &str, name: &str, kind: &str, about: &str) -> sqlx::Result<()> {
    for statement in adding(table, name, kind, about) {
        sqlx::raw_sql(AssertSqlSafe(statement)).execute(&mut *tx).await?;
    }
    Ok(())
}

/// What was added about something stays with it when its row is in another table of the hub from now on, because it turns
/// out to be something else. Every field keeps its name.
pub(crate) async fn take_along(tx: &mut PgConnection, from: &str, to: &str, id: Uuid) -> Result<()> {
    let (before, after) = (details_of(from), details_of(to));
    let is_there = "select to_regclass(format('public.%I', $1::text)) is not null";
    if !sqlx::query_scalar(is_there).bind(&before).fetch_one(&mut *tx).await? {
        return Ok(());
    }
    // Its type stays the way it is there if both have such a field, and a text takes everything.
    let fields = "select a.attname::text, format_type(a.atttypid, a.atttypmod), col_description(a.attrelid, a.attnum)
        from pg_attribute a where a.attrelid = to_regclass(format('public.%I', $1::text)) and a.attnum > 0
          and not a.attisdropped and a.attname <> 'id' order by a.attnum";
    let fields: Vec<(String, String, Option<String>)> =
        sqlx::query_as(fields).bind(&before).fetch_all(&mut *tx).await?;
    for (name, kind, about) in fields {
        let (column, table) = (quote_name(&name), quote_name(&before));
        let says = format!("select {column}::text from public.{table} where id = $1");
        let says: Option<Option<String>> =
            sqlx::query_scalar(AssertSqlSafe(says)).bind(id).fetch_optional(&mut *tx).await?;
        let Some(says) = says.flatten() else { continue };
        let making = making_details_of(to).into_iter();
        for statement in making.chain(adding(&after, &name, &kind, &about.unwrap_or_default())) {
            run(tx, statement).await?;
        }
        sqlx::raw_sql(undo::TRIGGERS).execute(&mut *tx).await?;
        let known = "select format_type(a.atttypid, a.atttypmod) from pg_attribute a
            where a.attrelid = to_regclass(format('public.%I', $1::text)) and a.attname = $2 and not a.attisdropped";
        let mut known: String = sqlx::query_scalar(known).bind(&after).bind(&name).fetch_one(&mut *tx).await?;
        if known != kind && known != "text" {
            run(tx, retyping(&after, &name, "text")).await?;
            known = "text".into();
        }
        let (table, says) = (quote_name(&after), quote_text(&says));
        let row = format!(
            "insert into public.{table} (id, {column}) values ('{id}', {says}::{known})
             on conflict (id) do update set {column} = excluded.{column}"
        );
        run(tx, row).await?;
    }
    run(tx, format!("delete from public.{} where id = '{id}'", quote_name(&before))).await?;
    Ok(())
}

pub async fn rename(tx: &mut PgConnection, table: &str, name: &str, into: &str) -> sqlx::Result<()> {
    let rename = sqlx::query("select hub.rename_column($1, $2, $3)");
    rename.bind(table).bind(name).bind(into).execute(tx).await.map(drop)
}

pub async fn remove(tx: &mut PgConnection, table: &str, name: &str) -> sqlx::Result<()> {
    sqlx::query("select hub.remove_column($1, $2)").bind(table).bind(name).execute(tx).await.map(drop)
}

/// Leaves nothing about one field of a thing among the last changes, among what values are from or among the columns that
/// were removed, for whoever moves it to other people. This belongs at the end of the transaction that does so.
pub(crate) async fn forget(tx: &mut PgConnection, table: &str, name: &str, id: Uuid) -> sqlx::Result<()> {
    sqlx::query("select hub.forget_field($1, $2, $3)").bind(table).bind(name).bind(id).execute(tx).await.map(drop)
}

/// The table that a statement gives new columns to, if it does nothing else.
pub fn gets_columns(statement: &str) -> Option<String> {
    /// They begin a rule for a table, where a column could stand as well.
    const RULES: [&str; 6] = ["constraint", "primary", "unique", "check", "foreign", "exclude"];
    let words = words_of(statement);
    let mut words = words.iter().map(String::as_str).peekable();
    if (words.next(), words.next()) != (Some("alter"), Some("table")) {
        return None;
    }
    while words.next_if(|word| ["if", "exists", "only", "public"].contains(word)).is_some() {}
    let table = words.next()?;
    loop {
        words.next_if_eq(&"add")?;
        while words.next_if(|word| ["column", "if", "not", "exists"].contains(word)).is_some() {}
        words.next_if(|word| !RULES.contains(word))?;
        // Goes on behind the next comma that is not inside of brackets, as in `numeric(4, 1)`.
        let mut depth = 0;
        let is_part = |word: &&str| {
            depth += i32::from(*word == "(") - i32::from(*word == ")");
            (*word, depth) != (",", 0)
        };
        if words.by_ref().skip_while(is_part).next().is_none() {
            return Some(table.to_owned());
        }
    }
}

/// A statement in small letters, without what it says in texts.
fn words_of(statement: &str) -> Vec<String> {
    let outside = statement.split('\'').step_by(2).collect::<Vec<_>>().join(" ").to_lowercase();
    let mut words = vec![String::new()];
    for letter in outside.chars() {
        match letter {
            '(' | ')' | ',' => words.extend([letter.into(), String::new()]),
            _ if letter.is_alphanumeric() || letter == '_' => words.last_mut().expect("there is one").push(letter),
            _ => words.push(String::new()),
        }
    }
    words.retain(|word| !word.is_empty());
    words
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_a_statement_that_only_adds_columns() {
        for (statement, table) in [
            ("alter table people add column shoe_size numeric(4, 1)", Some("people")),
            ("alter table public.\"people\" add column if not exists \"shoe_size\" text", Some("people")),
            (
                "ALTER TABLE cars ADD seen date, ADD COLUMN IF NOT EXISTS \"Color\" text default 'a, drop b';",
                Some("cars"),
            ),
            ("alter table cars add constraint one unique (seen)", None),
            ("alter table cars add column seen date, drop column color", None),
            ("alter table cars alter column seen type text", None),
            ("alter table cars rename to vans", None),
            ("drop table cars", None),
        ] {
            assert_eq!(gets_columns(statement).as_deref(), table, "{statement}");
        }
    }
}
