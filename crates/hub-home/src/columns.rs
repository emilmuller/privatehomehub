//! New columns for a table, and other names for them. Whoever removes one can undo that, like everything else that somebody
//! changes: its values are written down like all others, and so is what it was.
//!
//! The tables of the hub stay as they are. What people and the AI add to one of them is in a table beside it with the same
//! keys, see [`details_of`]. So a newer hub can change its own tables without coming across a column that somebody else has
//! made, and PostgreSQL can tell whether a program has read what was only added for this home.

use hub_postgres::{quote_name, quote_text};
use sqlx::{AssertSqlSafe, PgConnection};
use uuid::Uuid;

use crate::{Result, announce::give_voice, moving::run};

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

pub(crate) const FUNCTIONS: &str = "
    create table if not exists hub.gone_columns (
        tab   text not null,
        name  text not null,
        kind  text not null,
        about text,
        primary key (tab, name)
    );
    comment on table hub.gone_columns is 'Columns that somebody has removed, for whoever undoes that.';
    create or replace function hub.remove_column(tab text, name text) returns void language plpgsql as $$
    begin
        insert into hub.gone_columns
        select remove_column.tab, remove_column.name, format_type(a.atttypid, a.atttypmod), col_description(a.attrelid, a.attnum)
        from pg_attribute a where a.attrelid = to_regclass(format('public.%I', tab)) and a.attname = remove_column.name
        on conflict on constraint gone_columns_pkey do update set kind = excluded.kind, about = excluded.about;
        execute format('alter table public.%I alter column %I drop not null', tab, name);
        -- So that every value is written down.
        execute format('update public.%1$I set %2$I = null where %2$I is not null', tab, name);
        execute format('alter table public.%I drop column %I', tab, name);
    end
    $$;
    create or replace function hub.rename_column(tab text, name text, into_name text) returns void language plpgsql as $$
    begin
        execute format('alter table public.%I rename column %I to %I', tab, name, into_name);
        update hub.origins o set says = o.says - name || jsonb_build_object(into_name, o.says -> name)
        where o.tab = rename_column.tab and o.says ? name;
        update hub.changes c set was = c.was - name || jsonb_build_object(into_name, c.was -> name)
        where c.tab = rename_column.tab and c.was ? name;
        update hub.changes c set became = c.became - name || jsonb_build_object(into_name, c.became -> name)
        where c.tab = rename_column.tab and c.became ? name;
    end
    $$;
    create or replace function hub.forget_field(tab text, name text, id uuid) returns void language plpgsql as $$
    begin
        -- Every row has all columns, so what happened to others gives away what this one was called.
        update hub.changes c set was = c.was - name, became = c.became - name
        where c.tab = forget_field.tab and (c.was ? name or c.became ? name) and (
            coalesce(c.became, c.was) ->> 'id' = forget_field.id::text or coalesce(c.became ->> name, c.was ->> name) is null);
        delete from hub.changes c
        where c.tab = forget_field.tab and coalesce(c.became, c.was) ->> 'id' = forget_field.id::text
            and jsonb_strip_nulls(coalesce(c.was, '{}') - 'id') = jsonb_strip_nulls(coalesce(c.became, '{}') - 'id');
        update hub.origins o set says = o.says - name
        where o.tab = forget_field.tab and o.says ? name
            and (o.key ->> 'id' = forget_field.id::text or o.says ->> name is null);
        delete from hub.origins o
        where o.tab = forget_field.tab and o.key ->> 'id' = forget_field.id::text and o.says = '{}';
        delete from hub.gone_columns g
        where g.tab = forget_field.tab and g.name = forget_field.name and not exists (
            select from hub.changes c
            where c.tab = g.tab and coalesce(c.became ->> g.name, c.was ->> g.name) is not null);
        perform pg_notify('hub', 'changes');
    end
    $$;
    create or replace function hub.bring_columns_back(tab text, line jsonb) returns void language plpgsql as $$
    -- Those that this row had a value in.
    declare gone hub.gone_columns;
    begin
        for gone in
            select g.* from hub.gone_columns g where g.tab = bring_columns_back.tab and line ->> g.name is not null
        loop
            if not exists (select from pg_attribute a where a.attrelid = to_regclass(format('public.%I', tab))
                    and a.attname = gone.name and not a.attisdropped) then
                execute format('alter table public.%I add column %I %s', tab, gone.name, gone.kind);
                execute format('comment on column public.%I.%I is %L', tab, gone.name, gone.about);
            end if;
            delete from hub.gone_columns g where g.tab = gone.tab and g.name = gone.name;
        end loop;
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
        give_voice(&mut *tx).await?;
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
/// were removed, for whoever moves it to other people. This belongs at the end of the transaction that does so. Otherwise it
/// would be a change itself.
pub async fn forget(tx: &mut PgConnection, table: &str, name: &str, id: Uuid) -> sqlx::Result<()> {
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
