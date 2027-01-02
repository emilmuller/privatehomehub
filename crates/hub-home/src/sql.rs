//! SQL that was not written by us: by the AI, or by something the AI made.
//!
//! PostgreSQL decides what is possible: the connection has the role of the database it is for. What is checked here
//! only prevents accidents.

use std::time::Duration;

use futures::TryStreamExt;
use hub_postgres::quote_text;
use serde_json::Value;
use sqlx::{
    AssertSqlSafe, Column, Either, Executor, PgConnection, Row, SqlSafeStr, Statement, TypeInfo, ValueRef,
    postgres::{PgColumn, PgRow},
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

/// The rows of a query for whoever reads them, with the columns in their order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Table {
    pub columns: Vec<TableColumn>,
    /// Every value the way PostgreSQL writes it.
    pub rows: Vec<Vec<Option<String>>>,
    /// Rows that were left out because there were too many.
    pub more: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableColumn {
    pub name: String,
    /// Such as `DATE` or `INT4[]`, see [`typed`].
    pub kind: String,
}

/// Runs a single query and returns at most `most` rows. The columns are there without any rows, too.
pub async fn table(connection: &mut PgConnection, statement: &str, most: usize) -> Result<Table, Trouble> {
    let prepared = connection.prepare(AssertSqlSafe(statement.to_owned()).into_sql_str()).await?;
    let column = |column: &PgColumn| TableColumn { name: column.name().into(), kind: column.type_info().name().into() };
    let mut table = Table { columns: prepared.columns().iter().map(column).collect(), ..Table::default() };
    let mut rows = sqlx::raw_sql(AssertSqlSafe(statement.to_owned())).fetch(connection);
    while let Some(row) = rows.try_next().await? {
        if table.rows.len() == most {
            table.more += 1;
            continue;
        }
        let cells = (0..row.len()).map(|at| {
            let value = row.try_get_raw(at)?;
            if value.is_null() { Ok(None) } else { value.as_str().map(|text| Some(text.to_owned())) }
        });
        table.rows.push(cells.collect::<Result<_, sqlx::error::BoxDynError>>().map_err(sqlx::Error::Decode)?);
    }
    Ok(table)
}

/// What a value is that PostgreSQL has written as text, as JSON.
pub fn typed(kind: &str, text: &str) -> Value {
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

/// A connection to the [room](Home::room) of these people for this one piece of work. No setting made on it reaches the next.
///
/// `zone` is the time zone of whoever it is for. Events and most other times are kept as clocks show them there. In
/// another zone, now() and every time with an offset would be some hours off beside them.
pub async fn connect(home: &Home, longest: Duration, zone: &str) -> Result<HomeConnection, Trouble> {
    let mut connection = home.room().await?.connection_for_program().await?;
    // All of it at once, because whoever opens a page waits for it. Values in programs are written the way the first one has
    // it.
    let settings = format!(
        "set standard_conforming_strings = on; set statement_timeout = {}; select set_config('timezone', {}, false)",
        longest.as_millis(),
        quote_text(zone)
    );
    sqlx::raw_sql(AssertSqlSafe(settings)).execute(&mut *connection).await?;
    Ok(connection)
}

#[derive(Debug, thiserror::Error)]
pub enum Trouble {
    #[error("{}", readable(.0))]
    Database(#[from] sqlx::Error),
    #[error("{0}")]
    Home(#[from] HomeError),
    /// Somebody has changed the same at that moment, and nothing has happened.
    #[error("Someone else changed the same data at the same time")]
    Overtaken,
    #[error("{0}")]
    Other(String),
}

impl Trouble {
    /// Whether something came in between. Nothing has happened then, so it can be done again.
    pub fn can_go_again(&self) -> bool {
        match self {
            Self::Overtaken => true,
            Self::Database(sqlx::Error::Database(error)) => is_disconnect(error.code().as_deref()),
            _ => false,
        }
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

/// What kind of statement it is, such as `create view`, for the log. The rest of it can say what somebody keeps for
/// themselves.
pub(crate) fn kind_of(statement: &str) -> String {
    statement.split_whitespace().take(2).collect::<Vec<_>>().join(" ").to_lowercase()
}

/// The statements of a script. A semicolon in a text, a name, a comment or the body of a function ends nothing.
pub fn split(script: &str) -> Vec<&str> {
    let bytes = script.as_bytes();
    // Where the first of these words ends, from here on. Without one it goes on to the end.
    let after = |from: usize, end: &str| script[from..].find(end).map_or(script.len(), |at| from + at + end.len());
    let is_word = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_' || byte >= 0x80;
    let (mut all, mut start, mut at) = (Vec::new(), 0, 0);
    while at < bytes.len() {
        let is_after_word = at > 0 && is_word(bytes[at - 1]);
        at = match bytes[at] {
            b';' => {
                all.push(&script[start..at]);
                start = at + 1;
                start
            }
            quote @ (b'\'' | b'"') => {
                // Only in E'…' a backslash protects what comes next.
                let is_letter_e = at > 0 && matches!(bytes[at - 1], b'e' | b'E') && (at < 2 || !is_word(bytes[at - 2]));
                let escapes = quote == b'\'' && is_letter_e;
                let mut end = at + 1;
                while end < bytes.len() {
                    // A quotation mark in a text is written twice.
                    let is_twice = bytes[end] == quote && bytes.get(end + 1) == Some(&quote);
                    end += match bytes[end] {
                        byte if byte == quote && !is_twice => break,
                        byte if is_twice || escapes && byte == b'\\' => 2,
                        _ => 1,
                    };
                }
                end + 1
            }
            b'$' if !is_after_word => {
                let name = bytes[at + 1..].iter().take_while(|byte| is_word(**byte)).count();
                let is_quote = bytes.get(at + 1 + name) == Some(&b'$') && !bytes[at + 1].is_ascii_digit();
                let mark = at + name + 2;
                if is_quote { after(mark, &script[at..mark]) } else { at + 1 }
            }
            b'-' if bytes.get(at + 1) == Some(&b'-') => after(at, "\n"),
            b'/' if bytes.get(at + 1) == Some(&b'*') => after(at + 2, "*/"),
            _ => at + 1,
        };
    }
    all.push(&script[start.min(script.len())..]);
    // Comments alone are no statement.
    all.retain(|statement| !starts_with(statement, &[" "]));
    all.into_iter().map(str::trim).collect()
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
    fn scripts_are_split_where_statements_end() {
        let script = "insert into a values ('x; it''s', \"b;\"); -- a; comment\n
            create function f() returns void language sql as $body$ select 1; select '$$'; $body$;
            /* nothing; */ select E'a''\\'; still', $1, a$b; select 'ø;å';\n -- the end;\n";
        let all = split(script);
        assert_eq!(all.len(), 4, "{all:#?}");
        assert_eq!(all[0], "insert into a values ('x; it''s', \"b;\")");
        assert!(all[1].starts_with("-- a; comment") && all[1].ends_with("$body$"));
        assert!(all[2].ends_with("a$b"));
        assert_eq!(all[3], "select 'ø;å'");
        assert_eq!(split("select 1"), ["select 1"]);
        assert_eq!(split(" ; ;"), [""; 0]);
        // Whatever is not closed goes on to the end.
        assert_eq!(split("select 'a; b").len() + split("select $$a; b").len() + split("a 'é\\").len(), 3);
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
