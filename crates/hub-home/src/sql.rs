//! SQL that was not written by us: by the AI, or by something the AI made.
//!
//! PostgreSQL decides what is possible: the connection has the role of the database it is for. What is checked here
//! only prevents accidents.

use std::time::Duration;

use futures::TryStreamExt;
use serde_json::Value;
use sqlx::{
    AssertSqlSafe, Column, Either, Executor, PgConnection, Row, SqlSafeStr, TypeInfo, ValueRef, postgres::PgRow,
};

use crate::{Home, HomeConnection, HomeError};

/// What a statement did.
#[derive(Debug, Default)]
pub struct Done {
    pub changed: u64,
    pub rows: Vec<Value>,
    /// Rows that were left out because there were too many.
    pub more: usize,
}

/// Runs a single statement and returns at most `most` rows.
pub async fn execute(connection: &mut PgConnection, statement: &str, most: usize) -> Result<Done, Trouble> {
    // Only a single statement can be prepared, so none can hide behind another.
    connection.prepare(AssertSqlSafe(statement.to_owned()).into_sql_str()).await?;
    // The simple protocol sends every value as text, whatever its type.
    let mut results = sqlx::raw_sql(AssertSqlSafe(statement.to_owned())).fetch_many(connection);
    let mut done = Done::default();
    while let Some(result) = results.try_next().await? {
        match result {
            Either::Left(result) => done.changed += result.rows_affected(),
            Either::Right(_) if done.rows.len() == most => done.more += 1,
            Either::Right(row) => done.rows.push(json(&row)?),
        }
    }
    Ok(done)
}

/// The same JSON that a query gives.
fn typed(kind: &str, text: &str) -> Value {
    match kind {
        "BOOL" => Value::Bool(text == "t"),
        "INT2" | "INT4" | "INT8" | "FLOAT4" | "FLOAT8" | "NUMERIC" | "JSON" | "JSONB" => {
            serde_json::from_str(text).unwrap_or_else(|_| text.into())
        }
        _ => match kind.strip_suffix("[]") {
            Some(kind) if text.starts_with('{') => array(kind, text),
            _ => text.into(),
        },
    }
}

/// An array the way PostgreSQL writes it, such as `{1,NULL,"a, b"}` or `{{1,2},{3,4}}`.
fn array(kind: &str, text: &str) -> Value {
    let mut open: Vec<Vec<Value>> = Vec::new();
    let mut letters = text.chars().peekable();
    while let Some(letter) = letters.next() {
        match letter {
            '{' => open.push(Vec::new()),
            '}' => {
                let done = Value::Array(open.pop().unwrap_or_default());
                match open.last_mut() {
                    Some(outer) => outer.push(done),
                    None => return done,
                }
            }
            ',' => {}
            _ => {
                let quoted = letter == '"';
                let mut word = String::new();
                if quoted {
                    while let Some(letter) = letters.next().filter(|letter| *letter != '"') {
                        word.extend(if letter == '\\' { letters.next() } else { Some(letter) });
                    }
                } else {
                    word.push(letter);
                    while let Some(letter) = letters.next_if(|letter| !matches!(letter, ',' | '}')) {
                        word.push(letter);
                    }
                }
                let value = if !quoted && word == "NULL" { Value::Null } else { typed(kind, &word) };
                if let Some(items) = open.last_mut() {
                    items.push(value);
                }
            }
        }
    }
    text.into()
}

fn json(row: &PgRow) -> Result<Value, sqlx::Error> {
    let mut object = serde_json::Map::new();
    for column in row.columns() {
        let value = row.try_get_raw(column.ordinal())?;
        let value = if value.is_null() {
            Value::Null
        } else {
            typed(column.type_info().name(), value.as_str().map_err(sqlx::Error::Decode)?)
        };
        object.insert(column.name().into(), value);
    }
    Ok(Value::Object(object))
}

/// A connection for this one piece of work. It is closed afterwards, so that no setting made on it reaches the next.
pub async fn connect(home: &Home, longest: Duration) -> Result<HomeConnection, Trouble> {
    let mut connection = home.connection().await?;
    connection.close_on_drop();
    let limit = format!("set statement_timeout = {}", longest.as_millis());
    sqlx::raw_sql(AssertSqlSafe(limit)).execute(&mut *connection).await?;
    Ok(connection)
}

#[derive(Debug, thiserror::Error)]
pub enum Trouble {
    #[error("{}", readable(.0))]
    Database(#[from] sqlx::Error),
    #[error("{0}")]
    Home(#[from] HomeError),
    #[error("{0}")]
    Other(String),
}

impl Trouble {
    /// Whether the hub made a restore point in the middle. Nothing has happened then, so it can be done again.
    pub fn is_disconnect(&self) -> bool {
        matches!(self, Self::Database(sqlx::Error::Database(error)) if is_disconnect(error.code().as_deref()))
    }
}

/// PostgreSQL's hints are often what helps a model to correct its query.
pub fn readable(error: &sqlx::Error) -> String {
    let sqlx::Error::Database(database) = error else { return error.to_string() };
    let mut text = database.message().to_owned();
    if let Some(error) = database.try_downcast_ref::<sqlx::postgres::PgDatabaseError>() {
        for (name, more) in [("Detail", error.detail()), ("Hint", error.hint())] {
            if let Some(more) = more {
                text.push_str(&format!("\n{name}: {more}"));
            }
        }
    }
    text
}

pub fn is_disconnect(code: Option<&str>) -> bool {
    code == Some("57P01")
}

/// The words a statement starts with, in lower case and without comments in front.
pub fn starts_with(statement: &str, words: &[&str]) -> bool {
    let mut rest = statement.trim_start();
    loop {
        rest = if let Some(comment) = rest.strip_prefix("--") {
            comment.split_once('\n').map_or("", |(_, rest)| rest).trim_start()
        } else if let Some(comment) = rest.strip_prefix("/*") {
            comment.split_once("*/").map_or("", |(_, rest)| rest).trim_start()
        } else {
            break;
        };
    }
    let start: Vec<_> = rest.split_whitespace().take(3).map(str::to_lowercase).collect();
    let start = start.join(" ") + " ";
    words.iter().any(|word| start.starts_with(word) && !start[word.len()..].starts_with(|c: char| c.is_alphanumeric()))
}

/// Refuses what would get in the way of the hub.
pub fn check(statement: &str) -> Result<(), Trouble> {
    if starts_with(statement, &["begin", "commit", "rollback", "start", "end", "abort", "savepoint", "prepare"]) {
        return Err(Trouble::Other("Leave out BEGIN and COMMIT, the hub adds them".into()));
    }
    if starts_with(statement, &["alter role", "alter user", "alter database", "alter system", "reassign"]) {
        return Err(Trouble::Other("The hub takes care of its own access to the database".into()));
    }
    Ok(())
}

/// Whether a restore point should come first.
pub fn is_hard_to_undo(statement: &str) -> bool {
    starts_with(statement, &["drop", "truncate", "alter", "delete", "update", "merge", "do", "with", "call", "select"])
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn arrays_become_json() {
        assert_eq!(typed("INT4[]", "{1,NULL,3}"), json!([1, null, 3]));
        assert_eq!(typed("FLOAT8[]", "{{1.5,2},{3,4}}"), json!([[1.5, 2], [3, 4]]));
        assert_eq!(typed("TEXT[]", r#"{a,"b, \"c\"","NULL",""}"#), json!(["a", "b, \"c\"", "NULL", ""]));
        assert_eq!(typed("TEXT[]", "{}"), json!([]));
    }

    #[test]
    fn statements_are_recognised_by_how_they_start() {
        assert!(starts_with("  -- a note\n /* and */ DROP  table x", &["drop"]));
        assert!(starts_with("do $$ begin end $$", &["do"]));
        assert!(!starts_with("dogs", &["do"]));
        assert!(!starts_with("insert into x values ('drop')", &["drop"]));
        assert!(check("COMMIT").is_err());
        assert!(check("comment on table x is 'y'").is_ok());
        assert!(check("Alter   Role hub_ai password 'x'").is_err());
    }
}
