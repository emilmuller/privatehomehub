//! The tables of the hub's database as people read and change them, for the wiki.
//!
//! - [`everywhere`] lists the tables that somebody may see, each of them once, and shows the rows of one.
//! - [`change`] changes one by hand: a value, a row, or what a column means. Who did it is written down like everything
//!   else that somebody changes, so it can be undone.
//! - [`columns`] adds columns to a table, and renames and removes those that somebody has added.
//! - [`Things`] shows and changes the fields of a thing, such as a person: what its rows say to every audience that
//!   somebody belongs to.
//! - [`origins`] says where the values of a row are from.
//! - [`cells`] says how a value looks to people, also for what a page shows between its words.
//!
//! What a table and its columns are for stands in the comments of the database. So the AI reads the same words when it looks
//! at the shape of a database, and nobody has to keep two texts up to date.

pub mod cells;
mod columns;
pub mod everywhere;
mod fields;
mod routes;
mod shape;

use std::time::Duration;

use hub_home::{
    Home, HomeError, Origin,
    columns::making_details_of,
    rooms::{Kept, until_kept},
    sql::{self, Trouble},
};
use hub_protocol::tables::{ColumnKind, NewCell, TableCard, TableCell, TableChange};
use hub_web::ApiError;
use sqlx::{AssertSqlSafe, Connection, PgConnection, Postgres, QueryBuilder};
use uuid::Uuid;

pub use columns::type_of;
pub use fields::{FieldAt, NewField, Planned, Thing, Things, plan, says, thing_in, things_called, write};
pub use routes::router;
use shape::{Column, Of, Shape, quoted};

/// Nobody waits longer for a page.
const LONGEST: Duration = Duration::from_secs(10);

/// What does not fit into a cell. Whoever wants to read all of it opens it where it belongs.
const LONGEST_CELL: usize = 2_000;

#[derive(Debug, thiserror::Error)]
pub enum TableError {
    #[error("this table no longer exists")]
    NotFound,
    /// In words for whoever wanted to change something.
    #[error("{0}")]
    Refused(String),
    /// Somebody else was faster.
    #[error("Someone changed this in the meantime")]
    Changed,
    #[error(transparent)]
    Trouble(#[from] Trouble),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

type Result<T> = std::result::Result<T, TableError>;

impl From<HomeError> for TableError {
    fn from(error: HomeError) -> Self {
        match error {
            HomeError::Stays(why) => Self::Refused(why),
            error => Self::Trouble(Trouble::Home(error)),
        }
    }
}

impl From<TableError> for ApiError {
    fn from(error: TableError) -> Self {
        match error {
            TableError::NotFound => Self::not_found(),
            TableError::Refused(_) | TableError::Changed => Self::refused(error.to_string()),
            TableError::Trouble(error) => Self::internal(error),
            TableError::Database(error) => Self::internal(error),
        }
    }
}

fn refused(words: impl Into<String>) -> TableError {
    TableError::Refused(words.into())
}

/// In a room, because that's where the tables of the assistant are.
async fn connect(home: &Home, zone: &str) -> Result<hub_home::HomeConnection> {
    let mut connection = sql::connect(&home.room().await?, LONGEST, zone).await?;
    // The day comes first in most of the world, and nobody writes the month first with dots.
    sqlx::query("set datestyle to 'ISO, DMY'").execute(&mut *connection).await?;
    Ok(connection)
}

/// Those with these words, wherever they stand. It goes on with a condition.
fn only(query: &mut QueryBuilder<Postgres>, shape: &Shape, find: &str) {
    let find = find.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
    query.push(format!(" and {} ilike ", shape.whole())).push_bind(format!("%{find}%"));
}

/// The one with this key, if it is there.
async fn only_row(connection: &mut PgConnection, shape: &Shape, key: &[String]) -> Result<Option<Cells>> {
    let rows = read(connection, shape, Rows::All, |query| shape.this_row(query, key)).await?;
    Ok(rows.into_iter().next().map(|(_, cells)| cells))
}

type Cells = Vec<TableCell>;

/// Which rows to read.
enum Rows<'a> {
    /// Those that the end of the query says.
    All,
    /// What there is about these things, also if it is only what was added to them.
    About(&'a [Uuid]),
}

/// Rows with what tells them from all others. `which` ends the query.
async fn read(
    connection: &mut PgConnection,
    shape: &Shape,
    rows: Rows<'_>,
    which: impl FnOnce(&mut QueryBuilder<Postgres>) -> Result<()>,
) -> Result<Vec<(Vec<String>, Cells)>> {
    let columns: Vec<&Column> = shape.columns.iter().filter(|column| column.is_shown()).collect();
    let keys = shape.columns.iter().filter(|column| column.is_key);
    let mut query = QueryBuilder::<Postgres>::new("select array[");
    let key: Vec<String> = match rows {
        Rows::All => keys.map(|column| format!("{}::text", column.called())).collect(),
        Rows::About(_) => vec!["s.id::text".into()],
    };
    query.push(key.join(", ")).push("]::text[], array[");
    let long = LONGEST_CELL + 1;
    let cell = columns.iter().map(|column| format!("left({}::text, {long})", column.called()));
    query.push(cell.collect::<Vec<_>>().join(", ")).push("]::text[], array[");
    // What people call a thing says more than its id.
    let names = columns.iter().filter(|column| column.shown.kind == ColumnKind::Thing);
    let names = names.map(|column| shape::name_of(&column.called()));
    query.push(names.collect::<Vec<_>>().join(", ")).push("]::text[] from ");
    match rows {
        Rows::All => drop(query.push(shape.rows())),
        Rows::About(things) => shape.rows_about(&mut query, things),
    }
    which(&mut query)?;
    let found: Vec<(Vec<String>, Vec<Option<String>>, Vec<Option<String>>)> =
        query.build_query_as().fetch_all(connection).await?;
    let rows = found.into_iter().map(|(key, cells, names)| {
        let mut names = names.into_iter();
        let cells = cells.into_iter().zip(&columns).map(|(is, column)| {
            let reads = match (&is, column.shown.kind) {
                (_, ColumnKind::Thing) => names.next().flatten(),
                (Some(text), _) => Some(cells::in_a_cell(&column.kind, text)),
                (None, _) => None,
            };
            let is_cut = is.as_ref().is_some_and(|text| text.chars().nth(LONGEST_CELL).is_some());
            TableCell { reads: reads.filter(|reads| Some(reads) != is.as_ref()), is, is_cut, ..TableCell::default() }
        });
        (key, cells.collect())
    });
    Ok(rows.collect())
}

/// Where the values of a row are from, the latest first. Each one names its columns as people read them, and comes with
/// whether these are all that the row says.
pub async fn origins(home: &Home, name: &str, key: &[String], zone: &str) -> Result<Vec<(Origin, bool)>> {
    let mut connection = connect(home, zone).await?;
    let shape = shape::of(&mut connection, home, name).await?;
    let added = shape.details.as_ref().filter(|details| details.is_there).map(|details| details.table.as_str());
    let (mut said, mut all) = (0, Vec::new());
    for (part, table) in [(Of::Table, Some(name)), (Of::Details, added)] {
        let Some(table) = table else { continue };
        let mut query = QueryBuilder::<Postgres>::new(format!("select hub.as_kept(t)::text from {} t", quoted(table)));
        shape.this_row(&mut query, key)?;
        let row: Option<String> = query.build_query_scalar().fetch_optional(&mut *connection).await?;
        let Some(row) = row else {
            if part == Of::Table {
                return Err(TableError::NotFound);
            }
            continue;
        };
        let says: serde_json::Map<String, serde_json::Value> = serde_json::from_str(&row).unwrap_or_default();
        let shown = |name: &str| {
            let is_it = |column: &&Column| {
                (column.of, &*column.shown.name) == (part, name) && column.is_shown() && !column.is_key
            };
            shape.columns.iter().find(is_it)
        };
        said += says.iter().filter(|(name, value)| !value.is_null() && shown(name).is_some()).count();
        for mut origin in home.origins(table, &row).await? {
            let titles = origin.columns.iter().filter_map(|name| shown(name)).map(|column| column.shown.title.clone());
            origin.columns = titles.collect();
            all.push(origin);
        }
    }
    all.sort_by_key(|origin| std::cmp::Reverse(origin.at));
    let whether_all = |origin: Origin| {
        let is_all = origin.columns.len() >= said;
        (origin, is_all)
    };
    Ok(all.into_iter().map(whether_all).collect())
}

/// Changes something in the name of whoever is behind the work that runs now.
pub async fn change(home: &Home, name: &str, change: &TableChange, zone: &str) -> Result<()> {
    let room = home.room().await?;
    until_kept(|| async {
        let mut connection = connect(&room, zone).await?;
        let shape = shape::of(&mut connection, &room, name).await?;
        let mut tx = connection.begin().await?;
        let begun = room.begins(&mut tx).await?;
        change_in(&mut tx, &room, shape, change).await?;
        let mut hub = match room.into_hub(tx, begun).await? {
            Ok(hub) => hub,
            Err(kept) => return Ok((kept, ())),
        };
        room.note_origins(&mut hub, &[]).await?;
        Ok((Kept::by(hub).await?, ()))
    })
    .await
}

async fn change_in(tx: &mut PgConnection, home: &Home, mut shape: Shape, change: &TableChange) -> Result<()> {
    if let TableChange::Explain { column, about } = change {
        return explain(tx, &shape, column.as_deref(), about).await;
    }
    if shape.card.is_from_hub {
        shape = added(&mut *tx, home, &shape, change).await?;
    }
    if !shape.is_table {
        return Err(refused("This table can't be edited here"));
    }
    let table = quoted(&shape.card.name);
    if columns::change(&mut *tx, &shape, change).await? {
        return Ok(());
    }
    let change = &with_ids(&mut *tx, &shape, change).await?;
    let changed = match change {
        TableChange::Add { cells } => {
            let mut set = Vec::new();
            for cell in cells {
                set.push((shape.changeable(&cell.column)?, cell));
            }
            let missing = shape.columns.iter().map(|column| &column.shown).find(|column| {
                column.is_required && !cells.iter().any(|cell| cell.column == column.name && cell.is.is_some())
            });
            if let Some(column) = missing {
                return Err(refused(format!("Fill in “{}”", column.title)));
            }
            if set.is_empty() {
                return Err(refused("Fill in at least one field"));
            }
            let mut query = QueryBuilder::<Postgres>::new(format!("insert into {table} ("));
            let names: Vec<String> = set.iter().map(|(column, _)| quoted(&column.shown.name)).collect();
            query.push(names.join(", ")).push(") values (");
            for (at, (column, cell)) in set.into_iter().enumerate() {
                if at > 0 {
                    query.push(", ");
                }
                value(&mut query, column, cell.is.as_deref());
            }
            query.push(")");
            query.build().execute(&mut *tx).await
        }
        TableChange::Set { cells, .. } if cells.is_empty() => return Ok(()),
        TableChange::Set { key, cells } => {
            let mut query = QueryBuilder::<Postgres>::new(format!("update {table} t set "));
            for (at, cell) in cells.iter().enumerate() {
                let column = shape.changeable(&cell.now.column)?;
                query.push(format!("{}{} = ", if at == 0 { "" } else { ", " }, quoted(&cell.now.column)));
                value(&mut query, column, cell.now.is.as_deref());
            }
            shape.this_row(&mut query, key)?;
            for cell in cells {
                // Whoever changes a long text has seen its beginning.
                let now = format!("left(t.{}::text, {})", quoted(&cell.now.column), LONGEST_CELL + 1);
                query.push(format!(" and {now} is not distinct from ")).push_bind(&cell.was);
            }
            query.build().execute(&mut *tx).await
        }
        TableChange::Remove { key } => {
            let mut query = QueryBuilder::<Postgres>::new(format!("delete from {table} t"));
            shape.this_row(&mut query, key)?;
            query.build().execute(&mut *tx).await
        }
        _ => return Ok(()),
    };
    match changed {
        Ok(done) if done.rows_affected() == 0 => Err(TableError::Changed),
        Ok(_) => Ok(()),
        Err(error) => Err(in_words(error, &shape, change)),
    }
}

/// The table that a change of one of the hub is about, which is the one with what was added to it.
async fn added(tx: &mut PgConnection, home: &Home, shape: &Shape, change: &TableChange) -> Result<Shape> {
    let no = || refused("This table can't be edited here");
    let details = shape.details.as_ref().ok_or_else(no)?;
    match change {
        TableChange::AddColumn { title, .. } => {
            // Two columns next to each other can't have the same name for people.
            columns::new_name(shape, title)?;
        }
        TableChange::RenameColumn { column, title } => {
            // One of the hub in the same table can have that name.
            if TableCard::name_of(title) != shape.own_column(column)?.shown.name {
                columns::new_name(shape, title)?;
            }
        }
        TableChange::RemoveColumn { column } => drop(shape.own_column(column)?),
        TableChange::Set { cells, .. } => {
            for cell in cells {
                let column = &shape.column(&cell.now.column)?.shown;
                if !column.is_own {
                    return Err(refused(format!("“{}” can't be edited here", column.title)));
                }
            }
        }
        _ => return Err(no()),
    }
    if !details.is_there {
        for statement in making_details_of(&shape.card.name) {
            sqlx::raw_sql(AssertSqlSafe(statement)).execute(&mut *tx).await?;
        }
        home.announce_new_tables(tx).await?;
    }
    if let TableChange::Set { key, .. } = change {
        let mut row =
            QueryBuilder::<Postgres>::new(format!("insert into {} (id) select t.id from ", quoted(&details.table)));
        row.push(format!("{} t", quoted(&shape.card.name)));
        shape.this_row(&mut row, key)?;
        row.push(" on conflict (id) do nothing").build().execute(&mut *tx).await?;
    }
    shape::alone(tx, home, &details.table).await
}

/// The same change with the id of everything that somebody has called by its name.
async fn with_ids(connection: &mut PgConnection, shape: &Shape, change: &TableChange) -> Result<TableChange> {
    let mut change = change.clone();
    let cells: Vec<&mut NewCell> = match &mut change {
        TableChange::Add { cells } => cells.iter_mut().collect(),
        TableChange::Set { cells, .. } => cells.iter_mut().map(|cell| &mut cell.now).collect(),
        _ => Vec::new(),
    };
    for cell in cells {
        let is_thing = |column: &&Column| column.shown.name == cell.column && column.shown.kind == ColumnKind::Thing;
        let Some(name) = cell.is.as_deref().map(str::trim).filter(|name| name.parse::<Uuid>().is_err()) else {
            continue;
        };
        let Some(column) = shape.columns.iter().find(is_thing) else { continue };
        let named = |choice: &&TableCell| choice.reads().to_lowercase() == name.to_lowercase();
        let id = match column.shown.choices.iter().find(named) {
            Some(choice) => choice.is.clone(),
            None => {
                let query = "select id::text from entities where lower(name) = lower($1) order by id limit 1";
                sqlx::query_scalar(query).bind(name).fetch_optional(&mut *connection).await?
            }
        };
        cell.is = Some(id.ok_or_else(|| refused(format!("There is nothing named “{name}”")))?);
    }
    Ok(change)
}

/// A new value the way somebody has written it, for a column.
fn value(query: &mut QueryBuilder<Postgres>, column: &Column, text: Option<&str>) {
    let text = text.map(|text| as_sent(column.shown.kind, text));
    query.push_bind(text).push(format!("::text::{}", column.written_kind));
}

fn as_sent(kind: ColumnKind, text: &str) -> String {
    match kind {
        ColumnKind::Number => as_number(text),
        ColumnKind::Text | ColumnKind::Other => text.to_owned(),
        _ => text.trim().to_owned(),
    }
}

/// `13 850,50` is a number everywhere but in the database.
fn as_number(text: &str) -> String {
    let plain: String = text.chars().filter(|letter| !letter.is_whitespace()).collect();
    let plain = plain.replace('\u{2212}', "-");
    if plain.contains('.') { plain.replace(',', "") } else { plain.replacen(',', ".", 1) }
}

async fn explain(connection: &mut PgConnection, shape: &Shape, column: Option<&str>, about: &str) -> Result<()> {
    let about = about.split_whitespace().collect::<Vec<_>>().join(" ");
    let on = match column {
        Some(column) => {
            let column = shape.column(column)?;
            let table = match (column.of, &shape.details) {
                (Of::Details, Some(details)) => &details.table,
                _ => &shape.card.name,
            };
            format!("column {}.{}", quoted(table), quoted(&column.shown.name))
        }
        None => format!("{} {}", if shape.is_table { "table" } else { "view" }, quoted(&shape.card.name)),
    };
    // A comment takes no parameters, so PostgreSQL writes the text itself.
    let text: String = sqlx::query_scalar("select quote_literal($1)").bind(&about).fetch_one(&mut *connection).await?;
    sqlx::raw_sql(AssertSqlSafe(format!("comment on {on} is {text}"))).execute(connection).await?;
    Ok(())
}

/// What is wrong with a change, for whoever made it.
fn in_words(error: sqlx::Error, shape: &Shape, change: &TableChange) -> TableError {
    let sqlx::Error::Database(problem) = &error else { return error.into() };
    let title = |column: &str| {
        let known = shape.columns.iter().find(|one| one.shown.name == column);
        known.map_or_else(|| column.to_owned(), |known| known.shown.title.clone())
    };
    let cells: Vec<&NewCell> = match change {
        TableChange::Add { cells } => cells.iter().collect(),
        TableChange::Set { cells, .. } => cells.iter().map(|cell| &cell.now).collect(),
        _ => Vec::new(),
    };
    let known = |cell: &NewCell| shape.columns.iter().map(|column| &column.shown).find(|one| one.name == cell.column);
    // PostgreSQL repeats the value that it did not understand. With one field, everybody knows which one it is.
    let is_wrong = |cell: &&&NewCell| {
        let sent = known(cell).zip(cell.is.as_deref()).map(|(column, is)| as_sent(column.kind, is));
        sent.is_some_and(|sent| problem.message().contains(&format!("\"{sent}\"")))
    };
    let wrong = if cells.len() == 1 { cells.first() } else { cells.iter().find(is_wrong) };
    let column = wrong.and_then(|cell| known(cell));
    let kind = column.map(|column| column.kind);
    let into = column.filter(|_| cells.len() > 1).map(|column| format!(" for “{}”", column.title)).unwrap_or_default();
    let words = match problem.code().as_deref() {
        // Invalid dates and times
        Some("22007" | "22008") => match kind {
            Some(ColumnKind::Time) => format!("Enter a time{into}, such as 14:30"),
            Some(ColumnKind::Moment) => format!("Enter a date and a time{into}, such as 14 Oct 2026 14:30"),
            _ => format!("Enter a date{into}, such as 14 Oct 2026"),
        },
        // Text that is no value of its type
        Some("22P02" | "22003") => match kind {
            Some(ColumnKind::Number) => format!("Enter a number{into}"),
            Some(ColumnKind::YesOrNo) => format!("Enter Yes or No{into}"),
            _ => "This value doesn't fit here".into(),
        },
        Some("23502") => {
            let column = problem
                .try_downcast_ref::<sqlx::postgres::PgDatabaseError>()
                .and_then(|problem| problem.column())
                .unwrap_or_default();
            format!("Fill in “{}”", title(column))
        }
        Some("23505") => "There is already an entry with this value".into(),
        Some("23503") if matches!(change, TableChange::Remove { .. }) => "Something else still uses this entry".into(),
        Some("23503") => "There is nothing with this name".into(),
        Some("23514") => "This value isn't allowed here".into(),
        _ => return error.into(),
    };
    refused(words)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_understood_the_way_people_write_them() {
        for (written, number) in
            [("13 850", "13850"), ("13\u{a0}850,50", "13850.50"), ("1,234.5", "1234.5"), ("\u{2212}3", "-3")]
        {
            assert_eq!(as_number(written), number);
        }
    }
}
