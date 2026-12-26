//! The tables of the databases as people read and change them, for the wiki.
//!
//! - [`all`] lists the tables of one database, and [`open`] shows a part of one.
//! - [`change`] changes one by hand: a value, a row, or what a column means. Who did it is written down like everything
//!   else that somebody changes, so it can be undone.
//! - [`origins`] says where the values of a row are from.
//! - [`cells`] says how a value looks to people, also for what a page shows between its words.
//!
//! What a table and its columns are for stands in the comments of the database. So the AI reads the same words when it looks
//! at the shape of a database, and nobody has to keep two texts up to date.

pub mod cells;
mod shape;

use std::time::Duration;

use hub_home::{
    Home, Origin,
    sql::{self, Trouble},
};
use hub_protocol::{
    Audience,
    tables::{
        ColumnKind, MOST_TABLE_ROWS, NewCell, TABLE_ROWS, TableCard, TableCell, TableChange, TableRow, TableRows,
        TableView,
    },
};
use hub_web::ApiError;
use sqlx::{AssertSqlSafe, Connection, PgConnection, Postgres, QueryBuilder};
use uuid::Uuid;

use shape::{Column, Shape, quoted};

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

/// The tables that somebody could look for, those of the hub last. `of` is whose database it is.
pub async fn all(home: &Home, of: Audience) -> Result<Vec<TableCard>> {
    let mut connection = sql::connect(home, LONGEST, "UTC").await?;
    let mut cards = shape::cards(&mut connection, home, of).await?;
    cards.sort_by_key(|card| (card.is_from_hub, card.title.to_lowercase()));
    Ok(cards)
}

/// The rows of one table that somebody wants to see. `zone` is where they are.
pub async fn open(home: &Home, of: Audience, name: &str, view: &TableView, zone: &str) -> Result<TableRows> {
    let mut connection = connect(home, zone).await?;
    let shape = shape::of(&mut connection, home, of, name).await?;
    let mut tx = connection.begin_with("begin read only").await?;
    let count = match view.find.trim() {
        "" => shape.card.rows,
        find => {
            let mut query = QueryBuilder::<Postgres>::new(format!("select count(*) from {}", quoted(name)));
            only(&mut query, find);
            query.build_query_scalar::<i64>().fetch_one(&mut *tx).await? as u64
        }
    };
    let rows = rows(&mut tx, &shape, view).await?;
    let can_change = !shape.card.is_from_hub && shape.is_table;
    let columns = shape.columns.iter().filter(|column| column.is_shown()).map(|column| column.shown.clone()).collect();
    Ok(TableRows { card: shape.card, columns, rows, count, can_change })
}

async fn connect(home: &Home, zone: &str) -> Result<hub_home::HomeConnection> {
    let mut connection = sql::connect(home, LONGEST, zone).await?;
    // The day comes first in most of the world, and nobody writes the month first with dots.
    sqlx::query("set datestyle to 'ISO, DMY'").execute(&mut *connection).await?;
    Ok(connection)
}

/// Those with these words, wherever they stand.
fn only(query: &mut QueryBuilder<Postgres>, find: &str) {
    let find = find.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
    query.push(" t where t::text ilike ").push_bind(format!("%{find}%"));
}

async fn rows(connection: &mut PgConnection, shape: &Shape, view: &TableView) -> Result<Vec<TableRow>> {
    let columns: Vec<&Column> = shape.columns.iter().filter(|column| column.is_shown()).collect();
    let keys: Vec<&Column> = shape.columns.iter().filter(|column| column.is_key).collect();
    let mut query = QueryBuilder::<Postgres>::new("select array[");
    let key = keys.iter().map(|column| format!("t.{}::text", quoted(&column.shown.name)));
    query.push(key.collect::<Vec<_>>().join(", ")).push("]::text[], array[");
    let long = LONGEST_CELL + 1;
    let cell = columns.iter().map(|column| format!("left(t.{}::text, {long})", quoted(&column.shown.name)));
    query.push(cell.collect::<Vec<_>>().join(", ")).push("]::text[], array[");
    // What people call a thing says more than its id.
    let names = columns.iter().filter(|column| column.shown.kind == ColumnKind::Thing);
    let names =
        names.map(|column| format!("(select e.name from entities e where e.id = t.{})", quoted(&column.shown.name)));
    query.push(names.collect::<Vec<_>>().join(", ")).push("]::text[] from ").push(quoted(&shape.card.name));
    match view.find.trim() {
        "" => query.push(" t"),
        find => {
            only(&mut query, find);
            &mut query
        }
    };
    query.push(format!(" order by {}", shape.order(view)));
    let most = view.most.unwrap_or(TABLE_ROWS).min(MOST_TABLE_ROWS);
    query.push(" limit ").push_bind(most as i64).push(" offset ").push_bind(view.from as i64);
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
            TableCell { reads: reads.filter(|reads| Some(reads) != is.as_ref()), is, is_cut }
        });
        TableRow { key, cells: cells.collect() }
    });
    Ok(rows.collect())
}

/// Where the values of a row are from, the latest first. Each one names its columns as people read them, and comes with
/// whether these are all that the row says.
pub async fn origins(home: &Home, of: Audience, name: &str, key: &[String], zone: &str) -> Result<Vec<(Origin, bool)>> {
    let mut connection = connect(home, zone).await?;
    let shape = shape::of(&mut connection, home, of, name).await?;
    let mut query = QueryBuilder::<Postgres>::new(format!("select hub.as_kept(t)::text from {} t", quoted(name)));
    shape.this_row(&mut query, key)?;
    let row: String = query.build_query_scalar().fetch_optional(&mut *connection).await?.ok_or(TableError::NotFound)?;
    drop(connection);
    let says: serde_json::Map<String, serde_json::Value> = serde_json::from_str(&row).unwrap_or_default();
    let shown = |name: &str| {
        let is_it = |column: &&Column| column.shown.name == name && column.is_shown() && !column.is_key;
        shape.columns.iter().find(is_it)
    };
    let is_said = |name: &String| says.get(name).is_some_and(|value| !value.is_null()) && shown(name).is_some();
    let said = says.keys().filter(|name| is_said(name)).count();
    let origins = home.origins(name, &row).await.map_err(Trouble::Home)?;
    let origins = origins.into_iter().map(|mut origin| {
        let columns: Vec<&Column> = origin.columns.iter().filter_map(|name| shown(name)).collect();
        let is_all = columns.len() >= said;
        origin.columns = columns.into_iter().map(|column| column.shown.title.clone()).collect();
        (origin, is_all)
    });
    Ok(origins.collect())
}

/// Changes something in the name of whoever is behind the work that runs now.
pub async fn change(home: &Home, of: Audience, name: &str, change: &TableChange, zone: &str) -> Result<()> {
    let mut connection = connect(home, zone).await?;
    let shape = shape::of(&mut connection, home, of, name).await?;
    if let TableChange::Explain { column, about } = change {
        return explain(&mut connection, &shape, column.as_deref(), about).await;
    }
    if shape.card.is_from_hub || !shape.is_table {
        return Err(refused("This table can't be edited here"));
    }
    let table = quoted(name);
    let mut tx = connection.begin().await?;
    let change = &with_ids(&mut tx, &shape, change).await?;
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
        TableChange::Explain { .. } => return Ok(()),
    };
    match changed {
        Ok(done) if done.rows_affected() == 0 => Err(TableError::Changed),
        Ok(_) => {
            home.note_origins(&mut tx, &[]).await.map_err(Trouble::Home)?;
            Ok(tx.commit().await?)
        }
        Err(error) => Err(in_words(error, &shape, change)),
    }
}

/// The same change with the id of everything that somebody has called by its name.
async fn with_ids(connection: &mut PgConnection, shape: &Shape, change: &TableChange) -> Result<TableChange> {
    let mut change = change.clone();
    let cells: Vec<&mut NewCell> = match &mut change {
        TableChange::Add { cells } => cells.iter_mut().collect(),
        TableChange::Set { cells, .. } => cells.iter_mut().map(|cell| &mut cell.now).collect(),
        TableChange::Remove { .. } | TableChange::Explain { .. } => Vec::new(),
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
            let column = shape.columns.iter().find(|one| one.shown.name == column).ok_or(TableError::NotFound)?;
            format!("column {}.{}", quoted(&shape.card.name), quoted(&column.shown.name))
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
