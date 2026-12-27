//! The fields of a thing, whatever it is: a person, a car, an event. A thing has a row in the table of its kind, and what is
//! known about it are the columns of that row. So a new field is a new column, and nobody needs a program for it. The tables
//! of the hub stay as they are, and what is added to a thing in one of them is in a table beside it, see
//! [`hub_home::columns`].
//!
//! The same thing can have a row in several databases. What only one person may know of it is in their own, and what a group
//! may know in that of the group. So PostgreSQL keeps them apart, also from the AI of everyone else, and nobody can tell that
//! there is something they may not see.
//!
//! What the hub has made itself, such as the birthday of a person, is shown by the app that it is for.

use std::collections::{BTreeMap, HashSet};

use hub_home::{Asking, Home, PrivateHomes, SOMEONE, Someone, columns, sql::Trouble, standing_in};
use hub_postgres::quote_text;
use hub_protocol::{
    Audience,
    contacts::Is,
    tables::{
        ChangedCell, ColumnKind, Field, FieldBefore, NamedThing, NewCell, SetField, TableCard, TableChange, ThingFields,
    },
};
use jiff::Timestamp;
use sqlx::{Connection, PgConnection, Postgres, QueryBuilder};
use uuid::Uuid;

use crate::{
    Column, LONGEST_CELL, Result, Shape, TableError, as_sent, connect, in_words, only_row, refused, shape,
    shape::quoted, type_of, value,
};

/// The fields of things in every database that somebody may see. Cheap to clone.
#[derive(Clone)]
pub struct Things {
    family: Home,
    private: PrivateHomes,
}

/// What somebody writes into a field.
#[derive(Debug, Clone, Default)]
pub struct NewField {
    pub title: String,
    /// The way they have written it. Nothing removes it.
    pub is: Option<String>,
    /// Of a new column. Otherwise the value says it.
    pub kind: Option<ColumnKind>,
    /// What a new column means, for whoever reads the table.
    pub about: String,
}

/// A thing, as a database has to know it before it can say something about it.
#[derive(Debug, Clone)]
pub struct Thing {
    pub id: Uuid,
    pub kind: String,
    pub name: String,
    /// Its table where it is from.
    pub table: Option<String>,
    /// Whether it is somebody who belongs to this home.
    pub is_at_home: bool,
}

/// Where a field is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldAt {
    pub table: String,
    pub column: String,
}

/// What it takes to write into a field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Planned {
    pub at: FieldAt,
    /// What stands there now, as people read it.
    pub before: Option<String>,
    /// To run one after the other in the database of the people who see it.
    pub statements: Vec<String>,
}

impl Things {
    pub fn new(family: Home, private: PrivateHomes) -> Self {
        Self { family, private }
    }

    /// Everything with this name that somebody may see, in any of their databases.
    pub async fn called(&self, me: Asking, name: &str) -> Result<Vec<NamedThing>> {
        let mut found: Vec<NamedThing> = Vec::new();
        for (_, home) in self.homes(me).await?.iter().rev() {
            for Thing { id, kind, name, .. } in things_called(home, name).await? {
                if !found.iter().any(|known| known.id == id) {
                    found.push(NamedThing { id, kind, name });
                }
            }
        }
        Ok(found)
    }

    /// All that somebody may see of a thing, first what the most people see.
    pub async fn fields(&self, me: Asking, id: Uuid, zone: &str) -> Result<ThingFields> {
        let mut homes = self.homes(me).await?;
        homes.reverse();
        let mut all = ThingFields::default();
        let mut others = BTreeMap::new();
        for (of, home) in homes {
            let mut connection = connect(&home, zone).await?;
            // What the hub has made itself, the app shows in its own way.
            for table in tables_of(&mut connection, id).await?.into_iter().filter(|table| !home.is_from_hub(table)) {
                let (fields, empty) = fields_in(&mut connection, &home, of, &table, id).await?;
                all.fields.extend(fields);
                others.extend(empty.into_iter().map(|title| (title.to_lowercase(), title)));
            }
        }
        let known: HashSet<String> = all.fields.iter().map(|field| field.column.title.to_lowercase()).collect();
        all.others = others.into_iter().filter(|(title, _)| !known.contains(title)).map(|(_, title)| title).collect();
        Ok(all)
    }

    /// Writes into a field in the name of whoever is behind the work that runs now.
    pub async fn set(&self, me: Asking, id: Uuid, new: &SetField, zone: &str) -> Result<()> {
        let homes = self.homes(me).await?;
        let home_of = |of: Audience| {
            let found = homes.iter().find(|(audience, _)| *audience == of);
            found.map(|(_, home)| home).ok_or(TableError::NotFound)
        };
        let thing = self.thing(&homes, id).await?.ok_or(TableError::NotFound)?;
        let home = home_of(new.of)?;
        let at = |before: &FieldBefore| FieldAt { table: before.table.clone(), column: before.column.clone() };
        let elsewhere = match new.before.as_ref().filter(|before| before.of != new.of) {
            Some(before) => {
                let there = home_of(before.of)?;
                still_says(&mut *connect(there, zone).await?, &at(before), id, &before.is).await?;
                Some((there, before))
            }
            None => None,
        };
        let field = NewField { title: new.title.clone(), is: new.is.clone(), kind: new.kind, about: String::new() };
        let mut connection = connect(home, zone).await?;
        let mut tx = connection.begin().await?;
        let before = new.before.as_ref();
        if let Some(before) = before.filter(|before| before.of == new.of) {
            // It has to say what somebody has seen, whatever becomes of it.
            still_says(&mut tx, &at(before), id, &before.is).await?;
        }
        let written = write(&mut tx, home, &thing, &field).await?;
        // The field that it was until now goes.
        let moved = before.filter(|before| before.of == new.of && at(before) != written.at);
        if let Some(before) = moved {
            clear(&mut tx, home, &before.table, &before.column, id).await?;
        }
        home.note_origins(&mut tx, &[]).await.map_err(Trouble::Home)?;
        tx.commit().await?;
        drop(connection);
        // In this order, so that it is there twice instead of nowhere if something goes wrong in between.
        if let Some((there, before)) = elsewhere {
            let mut connection = connect(there, zone).await?;
            let mut tx = connection.begin().await?;
            still_says(&mut tx, &at(before), id, &before.is).await?;
            clear(&mut tx, there, &before.table, &before.column, id).await?;
            // Whoever can't see it any more would find it in Activity.
            columns::forget(&mut tx, &before.table, &before.column, id).await?;
            tx.commit().await?;
        }
        Ok(())
    }

    /// Every database that somebody may see, the family's last.
    pub(crate) async fn homes(&self, me: Asking) -> Result<Vec<(Audience, Home)>> {
        Ok(self.private.everywhere(&self.family, me.user, me.person).await.map_err(Trouble::Home)?)
    }

    async fn thing(&self, homes: &[(Audience, Home)], id: Uuid) -> Result<Option<Thing>> {
        // Where it is from knows it best, and a copy in a private database has only what was needed there.
        for (_, home) in homes.iter().rev() {
            if let Some(thing) = thing_in(home, id).await? {
                return Ok(Some(thing));
            }
        }
        Ok(None)
    }
}

/// A thing as one database knows it.
pub async fn thing_in(home: &Home, id: Uuid) -> Result<Option<Thing>> {
    let mut connection = home.connection().await.map_err(Trouble::Home)?;
    let found: Option<(String, String)> = sqlx::query_as("select kind, name from entities where id = $1")
        .bind(id)
        .fetch_optional(&mut *connection)
        .await?;
    let Some((kind, name)) = found else { return Ok(None) };
    let table = tables_of(&mut connection, id).await?.into_iter().next();
    let table = table.map(|table| home.says_more_about(&table).map(str::to_owned).unwrap_or(table));
    let is_at_home = sqlx::query_scalar("select exists (select from people where id = $1 and at_home)");
    let is_at_home = is_at_home.bind(id).fetch_one(&mut *connection).await?;
    Ok(Some(Thing { id, kind, name, table, is_at_home }))
}

/// Those with this name. The assistant has one too, and is no thing.
pub async fn things_called(home: &Home, name: &str) -> Result<Vec<Thing>> {
    const MOST: i64 = 6;
    let mut connection = home.connection().await.map_err(Trouble::Home)?;
    let ids: Vec<Uuid> = sqlx::query_scalar(
        "select id from entities where lower(name) = lower($1) and kind <> 'assistant' order by created_at limit $2",
    )
    .bind(name.trim())
    .bind(MOST)
    .fetch_all(&mut *connection)
    .await?;
    drop(connection);
    let mut things = Vec::new();
    for id in ids {
        things.extend(thing_in(home, id).await?);
    }
    Ok(things)
}

/// The tables whose rows are things.
async fn tables_of_things(connection: &mut PgConnection) -> Result<Vec<String>> {
    let tables = "select c.relname::text from pg_class c
             join pg_constraint its on its.conrelid = c.oid and its.contype = 'p' and cardinality(its.conkey) = 1
             join pg_attribute a on a.attrelid = c.oid and a.attnum = its.conkey[1] and a.attname = 'id'
             join pg_constraint leads on leads.conrelid = c.oid and leads.contype = 'f' and leads.conkey = its.conkey
                 and leads.confrelid in (to_regclass('public.entities'), to_regclass('public.people'))
         where c.relnamespace = 'public'::regnamespace and c.relkind in ('r', 'p') order by c.oid";
    Ok(sqlx::query_scalar(tables).fetch_all(connection).await?)
}

/// Those of them that have a row about this one.
async fn tables_of(connection: &mut PgConnection, id: Uuid) -> Result<Vec<String>> {
    let all = tables_of_things(connection).await?;
    if all.is_empty() {
        return Ok(all);
    }
    let mut query = QueryBuilder::<Postgres>::new("select array[");
    for (at, table) in all.iter().enumerate() {
        query.push(if at == 0 { "" } else { ", " });
        query.push(format!("exists (select from {} where id = ", quoted(table))).push_bind(id).push(")");
    }
    let is_there: Vec<bool> = query.push("]").build_query_scalar().fetch_one(connection).await?;
    Ok(all.into_iter().zip(is_there).filter_map(|(table, is_there)| is_there.then_some(table)).collect())
}

/// What this table says about a thing, and the titles of the columns that say nothing about it.
async fn fields_in(
    connection: &mut PgConnection,
    home: &Home,
    of: Audience,
    table: &str,
    id: Uuid,
) -> Result<(Vec<Field>, Vec<String>)> {
    let shape = shape::alone(connection, home, table).await?;
    let row = only_row(connection, &shape, &[id.to_string()]).await?;
    let (mut fields, mut empty) = (Vec::new(), Vec::new());
    let columns = shape.columns.into_iter().filter(|column| column.is_shown());
    for (column, is) in columns.zip(row.into_iter().flatten()).filter(|(column, _)| !column.is_key) {
        match is.reads().trim().is_empty() {
            true => empty.push(column.shown.title),
            false => fields.push(Field { of, table: table.to_owned(), column: column.shown, is }),
        }
    }
    Ok((fields, empty))
}

/// Finds out how to write into a field of a thing, in a table where it has one or could have one. What is missing is made: the
/// thing in this database, its table and the column.
pub async fn plan(connection: &mut PgConnection, home: &Home, thing: &Thing, new: &NewField) -> Result<Planned> {
    let name = TableCard::name_of(&new.title);
    if name.is_empty() {
        return Err(refused("Enter a name for it, such as Shoe size"));
    }
    let is = new.is.as_deref().map(str::trim).filter(|is| !is.is_empty());
    if is.is_some_and(|is| is.chars().count() > LONGEST_CELL) {
        return Err(refused("This is too long. Save it as a file or a page"));
    }
    let id = thing.id.to_string();
    let mut statements = Vec::new();
    let (at, kind, before) = match find(connection, home, thing.id, &name).await? {
        Some((column, shape)) => {
            let kind = fitting(connection, (&shape, &column), new, &id, &mut statements).await?;
            let before = reads(connection, &shape, &[id.clone()], &column).await?;
            (FieldAt { table: shape.card.name, column }, kind, before)
        }
        None => {
            let is = is.ok_or(TableError::NotFound)?;
            statements.extend(knowing(connection, thing).await?);
            let table = table_for(connection, home, thing).await?;
            // Another thing may have one like it already.
            let known = if is_there(connection, &table).await? {
                let shape = shape::alone(connection, home, &table).await?;
                called(&shape, &name).map(|column| (column, shape))
            } else {
                match home.says_more_about(&table) {
                    Some(of_hub) => statements.extend(columns::making_details_of(of_hub)),
                    None => {
                        let key = "id uuid primary key references entities on delete cascade";
                        statements.push(format!("create table public.{} ({key})", quoted(&table)));
                    }
                }
                None
            };
            statements.push(row_in(&table, &id));
            match known {
                Some((column, shape)) => {
                    let kind = fitting(connection, (&shape, &column), new, &id, &mut statements).await?;
                    (FieldAt { table, column }, kind, None)
                }
                None => {
                    let kind = new.kind.unwrap_or_else(|| kind_of(is));
                    statements.extend(columns::adding(&table, &name, type_of(kind), &new.about));
                    (FieldAt { table, column: name }, (kind, written_kind(kind).to_owned()), None)
                }
            }
        }
    };
    let value = match is {
        Some(is) => format!("{}::{}", quote_text(&as_sent(kind.0, is)), kind.1),
        None => "null".into(),
    };
    let (table, column) = (quoted(&at.table), quoted(&at.column));
    statements.push(format!(
        "update public.{table} set {column} = {value} where id = {} and {column} is distinct from {value}",
        quote_text(&id)
    ));
    Ok(Planned { at, before, statements })
}

/// The type of a column that something new is written into, which becomes another one if the new value needs that.
async fn fitting(
    connection: &mut PgConnection,
    (shape, column): (&Shape, &str),
    new: &NewField,
    id: &str,
    statements: &mut Vec<String>,
) -> Result<(ColumnKind, String)> {
    let known = shape.changeable(column)?;
    let is = new.is.as_deref().map(str::trim).filter(|is| !is.is_empty());
    let wrong = match is {
        Some(is) => misfit(connection, known, is).await?.map(|wrong| (is, wrong)),
        None => None,
    };
    let Some((is, wrong)) = wrong else { return Ok((known.shown.kind, known.written_kind.clone())) };
    let is_own = known.shown.is_own && matches!(known.shown.kind, ColumnKind::Date | ColumnKind::Number);
    if !is_own || new.kind.is_some() {
        return Err(in_words(wrong, shape, &as_change(id, column, is)));
    }
    // “42” was a size, and now somebody has one that is “42 wide”. The words of people count more than a type.
    statements.push(columns::retyping(&shape.card.name, column, type_of(ColumnKind::Text)));
    Ok((ColumnKind::Text, type_of(ColumnKind::Text).into()))
}

/// Does what [`plan`] has found out.
pub async fn write(tx: &mut PgConnection, home: &Home, thing: &Thing, new: &NewField) -> Result<Planned> {
    let planned = plan(tx, home, thing, new).await?;
    for statement in &planned.statements {
        let done = sqlx::raw_sql(sqlx::AssertSqlSafe(statement.clone())).execute(&mut *tx).await;
        if let Err(error) = done {
            let shape = shape::alone(tx, home, &planned.at.table).await;
            let Ok(shape) = shape else { return Err(error.into()) };
            let is = new.is.as_deref().unwrap_or_default();
            return Err(in_words(error, &shape, &as_change(&thing.id.to_string(), &planned.at.column, is)));
        }
        // From here on the database writes down what gets into it, so that it can be undone and says where it is from.
        if statement.starts_with("create table") {
            home.announce_new_tables(tx).await.map_err(Trouble::Home)?;
        }
    }
    Ok(planned)
}

/// The column with this name in one of the tables that have a row about a thing.
async fn find(tx: &mut PgConnection, home: &Home, id: Uuid, name: &str) -> Result<Option<(String, Shape)>> {
    for table in tables_of(tx, id).await? {
        let shape = shape::alone(tx, home, &table).await?;
        if let Some(column) = called(&shape, name) {
            return Ok(Some((column, shape)));
        }
    }
    Ok(None)
}

/// What a field says now, and since when, as far as somebody has written that down.
pub async fn says(home: &Home, id: Uuid, title: &str, zone: &str) -> Result<Option<(String, Option<Timestamp>)>> {
    let mut connection = connect(home, zone).await?;
    let Some((column, shape)) = find(&mut connection, home, id, &TableCard::name_of(title)).await? else {
        return Ok(None);
    };
    let key = [id.to_string()];
    let Some(is) = reads(&mut connection, &shape, &key, &column).await? else { return Ok(None) };
    let mut query =
        QueryBuilder::<Postgres>::new(format!("select hub.as_kept(t)::text from {} t", quoted(&shape.card.name)));
    shape.this_row(&mut query, &key)?;
    let row: String = query.build_query_scalar().fetch_one(&mut *connection).await?;
    drop(connection);
    let origins = home.origins(&shape.card.name, &row).await.map_err(Trouble::Home)?;
    let since = origins.into_iter().filter(|origin| origin.columns.contains(&column)).map(|origin| origin.at).max();
    Ok(Some((is, since)))
}

/// The same as a change of the table, for [`in_words`].
fn as_change(id: &str, column: &str, is: &str) -> TableChange {
    let now = NewCell { column: column.to_owned(), is: Some(is.to_owned()) };
    TableChange::Set { key: vec![id.to_owned()], cells: vec![ChangedCell { was: None, now }] }
}

/// The statements for a database that doesn't know of this thing yet, because it is from another one.
async fn knowing(connection: &mut PgConnection, thing: &Thing) -> Result<Vec<String>> {
    let who = thing.table.as_deref().filter(|table| SOMEONE.contains(table));
    let known = format!("select exists (select from public.{} where id = $1)", quoted(who.unwrap_or("entities")));
    if sqlx::query_scalar(sqlx::AssertSqlSafe(known)).bind(thing.id).fetch_one(connection).await? {
        return Ok(Vec::new());
    }
    let is = [Is::Person, Is::Organization].into_iter().find(|is| who.is_some() && is.kind() == thing.kind);
    if let Some(is) = is {
        let someone = Someone { id: thing.id, name: thing.name.clone(), is, at_home: thing.is_at_home };
        return Ok(standing_in(&someone).into());
    }
    let [id, kind, name] = [&*thing.id.to_string(), &thing.kind, &thing.name].map(quote_text);
    Ok(vec![format!(
        "insert into public.entities (id, kind, name) values ({id}, {kind}, {name}) on conflict (id) do nothing"
    )])
}

fn row_in(table: &str, id: &str) -> String {
    format!("insert into public.{} (id) values ({}) on conflict (id) do nothing", quoted(table), quote_text(id))
}

/// The table for a new field of a thing. If it is in one of the hub, that is the one beside it. In a table that wants more than
/// an id from every row, nobody could write just that.
async fn table_for(connection: &mut PgConnection, home: &Home, thing: &Thing) -> Result<String> {
    let known = tables_of(connection, thing.id).await?;
    if let Some(of_hub) = known.iter().find(|table| home.is_from_hub(table)) {
        return Ok(columns::details_of(of_hub));
    }
    if let Some(own) = known.into_iter().next() {
        return Ok(own);
    }
    let usual = match &thing.table {
        Some(table) => table.clone(),
        None => table_of_kind(connection, &thing.kind).await?.unwrap_or_else(|| many(&TableCard::name_of(&thing.kind))),
    };
    if home.is_from_hub(&usual) {
        if thing.table.is_none() {
            return Err(refused(format!(
                "“{}” is not there yet. Add it first, the way people do that in the app",
                thing.name
            )));
        }
        return Ok(columns::details_of(&usual));
    }
    for table in [columns::details_of(&usual), usual].into_iter().rev() {
        if !is_there(connection, &table).await? {
            return Ok(table);
        }
        let shape = shape::alone(connection, home, &table).await?;
        let wants_more = shape.columns.iter().any(|column| column.shown.is_required && column.shown.name != "id");
        if !wants_more && tables_of_things(connection).await?.contains(&table) {
            return Ok(table);
        }
    }
    Err(refused(format!("Nothing can be added to “{}”", thing.name)))
}

/// The table with the others of this kind.
async fn table_of_kind(connection: &mut PgConnection, kind: &str) -> Result<Option<String>> {
    for table in tables_of_things(connection).await? {
        let has_one = format!(
            "select exists (select from public.{} join public.entities e using (id) where e.kind = $1)",
            quoted(&table)
        );
        if sqlx::query_scalar(sqlx::AssertSqlSafe(has_one)).bind(kind).fetch_one(&mut *connection).await? {
            return Ok(Some(table));
        }
    }
    Ok(None)
}

async fn is_there(connection: &mut PgConnection, table: &str) -> Result<bool> {
    let query = sqlx::query_scalar("select to_regclass(format('public.%I', $1::text)) is not null");
    Ok(query.bind(table).fetch_one(connection).await?)
}

/// `car` is one of the `cars`.
fn many(kind: &str) -> String {
    match kind.as_bytes() {
        [.., b's' | b'x' | b'z'] | [.., b'c' | b's', b'h'] => format!("{kind}es"),
        [rest @ .., b'y'] if rest.last().is_some_and(|letter| !b"aeiou".contains(letter)) => {
            format!("{}ies", &kind[..kind.len() - 1])
        }
        _ => format!("{kind}s"),
    }
}

/// The column with this name, also if somebody has written it a little differently, such as `shoesize`.
fn called(shape: &Shape, name: &str) -> Option<String> {
    let plain = |name: &str| name.replace('_', "");
    let columns = || shape.columns.iter().filter(|column| !column.is_key).map(|column| &column.shown.name);
    columns().find(|column| *column == name).or_else(|| columns().find(|column| plain(column) == plain(name))).cloned()
}

/// Numbers stay a text unless somebody says what they are, because most of them are none, such as `0047 12 34`. Nobody counts
/// with a shoe size either.
fn kind_of(is: &str) -> ColumnKind {
    match is.parse::<jiff::civil::Date>() {
        Ok(_) if is.len() == "2026-12-26".len() => ColumnKind::Date,
        _ => ColumnKind::Text,
    }
}

async fn reads(tx: &mut PgConnection, shape: &Shape, key: &[String], column: &str) -> Result<Option<String>> {
    let columns = shape.columns.iter().filter(|column| column.is_shown());
    let row = only_row(tx, shape, key).await?.ok_or(TableError::NotFound)?;
    let cell = columns.zip(row).find(|(one, _)| one.shown.name == column).map(|(_, cell)| cell);
    Ok(cell.filter(|cell| cell.is.is_some()).map(|cell| cell.reads().to_owned()))
}

/// Why the database doesn't take this value for the column, if it doesn't.
async fn misfit(connection: &mut PgConnection, column: &Column, is: &str) -> Result<Option<sqlx::Error>> {
    let sent = as_sent(column.shown.kind, is);
    let fits: bool = sqlx::query_scalar("select pg_input_is_valid($1, $2)")
        .bind(&sent)
        .bind(&column.written_kind)
        .fetch_one(&mut *connection)
        .await?;
    if fits {
        return Ok(None);
    }
    let mut attempt = connection.begin().await?;
    let is = format!("select ($1::text::{})::text", column.written_kind);
    let tried = sqlx::query(sqlx::AssertSqlSafe(is)).bind(&sent).fetch_one(&mut *attempt).await;
    attempt.rollback().await?;
    Ok(tried.err())
}

/// How the database writes a type that [`type_of`] has made.
fn written_kind(kind: ColumnKind) -> &'static str {
    type_of(kind).split(' ').next().unwrap_or("text")
}

async fn set(tx: &mut PgConnection, shape: &Shape, key: &[String], column: &str, is: Option<&str>) -> sqlx::Result<()> {
    let Ok(known) = shape.column(column) else { return Err(sqlx::Error::RowNotFound) };
    let mut query = QueryBuilder::<Postgres>::new(format!("update {} t set ", quoted(&shape.card.name)));
    query.push(quoted(column)).push(" = ");
    value(&mut query, known, is);
    shape.this_row(&mut query, key).map_err(|_| sqlx::Error::RowNotFound)?;
    query.push(format!(" and t.{} is distinct from ", quoted(column)));
    value(&mut query, known, is);
    query.build().execute(tx).await.map(drop)
}

/// Whoever changes something has seen what stands there now.
async fn still_says(tx: &mut PgConnection, at: &FieldAt, id: Uuid, was: &Option<String>) -> Result<()> {
    if !tables_of(tx, id).await?.contains(&at.table) {
        return Err(TableError::Changed);
    }
    let query = format!("select t.{}::text from {} t where t.id = $1", quoted(&at.column), quoted(&at.table));
    let query = sqlx::query_scalar(sqlx::AssertSqlSafe(query)).bind(id);
    let is: Option<Option<String>> = query.fetch_optional(tx).await?;
    if is.flatten() == *was { Ok(()) } else { Err(TableError::Changed) }
}

/// Empties a field that is somewhere else now, or has another name. If nobody else has one like it, nobody needs the column.
async fn clear(tx: &mut PgConnection, home: &Home, table: &str, column: &str, id: Uuid) -> Result<()> {
    let shape = shape::alone(tx, home, table).await?;
    shape.changeable(column)?;
    set(tx, &shape, &[id.to_string()], column, None).await?;
    let is_used = format!("select exists (select from {} where {} is not null)", quoted(table), quoted(column));
    let is_used: bool = sqlx::query_scalar(sqlx::AssertSqlSafe(is_used)).fetch_one(&mut *tx).await?;
    if !is_used && home.says_more_about(table).is_some() {
        columns::remove(tx, table, column).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_table_is_called_like_many_of_its_kind() {
        for (one, all) in
            [("car", "cars"), ("box", "boxes"), ("policy", "policies"), ("key", "keys"), ("dish", "dishes")]
        {
            assert_eq!(many(one), all);
        }
    }

    #[test]
    fn a_number_is_a_text_until_somebody_says_otherwise() {
        assert_eq!(kind_of("2026-03-04"), ColumnKind::Date);
        for is in ["42", "010203 12345", "2026-3", "Peanuts", "20260304"] {
            assert_eq!(kind_of(is), ColumnKind::Text, "{is}");
        }
    }
}
