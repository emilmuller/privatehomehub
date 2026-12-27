//! New columns for a table, whatever it is about. Those that the hub has made itself stay as they are.

use hub_home::columns;
use hub_protocol::tables::{ColumnKind, TableCard, TableChange};
use sqlx::PgConnection;

use crate::{Result, Shape, TableError, refused};

/// What a kind is in the database.
pub fn type_of(kind: ColumnKind) -> &'static str {
    match kind {
        ColumnKind::Text | ColumnKind::Other => "text",
        ColumnKind::Number => "numeric",
        ColumnKind::YesOrNo => "boolean",
        ColumnKind::Date => "date",
        ColumnKind::Time => "time",
        ColumnKind::Moment => "timestamptz",
        ColumnKind::Thing => "uuid references entities on delete set null",
    }
}

/// Whether it was a change of the columns.
pub async fn change(tx: &mut PgConnection, shape: &Shape, change: &TableChange) -> Result<bool> {
    let table = &shape.card.name;
    match change {
        TableChange::AddColumn { title, about, kind } => {
            let name = new_name(shape, title)?;
            columns::add(tx, table, &name, type_of(*kind), about.trim()).await?;
        }
        TableChange::RenameColumn { column, title } => {
            let before = shape.own_column(column)?;
            let name = TableCard::name_of(title);
            if name != before.shown.name {
                columns::rename(tx, table, column, &new_name(shape, title)?).await?;
            }
        }
        TableChange::RemoveColumn { column } => {
            shape.own_column(column)?;
            columns::remove(tx, table, column).await.map_err(|error| match &error {
                sqlx::Error::Database(problem) if problem.code().as_deref() == Some("2BP01") => {
                    refused("Something else still uses this column")
                }
                _ => TableError::from(error),
            })?;
        }
        _ => return Ok(false),
    }
    Ok(true)
}

pub fn new_name(shape: &Shape, title: &str) -> Result<String> {
    let name = TableCard::name_of(title);
    if name.is_empty() {
        return Err(refused("Enter a name"));
    }
    match shape.columns.iter().find(|column| column.shown.name == name) {
        Some(column) => Err(refused(format!("There is already a column “{}”", column.shown.title))),
        None => Ok(name),
    }
}
