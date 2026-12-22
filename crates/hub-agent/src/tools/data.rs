//! Reading and changing the databases with plain SQL.
//!
//! PostgreSQL decides what is possible: the connection has the role of the database it is for. What is checked here
//! only prevents accidents.

use std::time::Duration;

use futures::TryStreamExt;
use hub_home::{HomeConnection, HomeError};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::Value;
use sqlx::{
    AssertSqlSafe, Column, Connection, Either, Executor, PgConnection, Row, SqlSafeStr, TypeInfo, ValueRef,
    postgres::PgRow,
};

use super::{Failure, Job, Output, Place, Request, Work, sharing};
use crate::account::Space;

/// A program that needs longer than this is better off as several small ones.
const LONGEST_STATEMENT: Duration = Duration::from_secs(30);

const MOST_ROWS: usize = 200;

/// Making a restore point disconnects everybody for a moment. What was not finished then has not happened, so it is
/// done again.
const TRIES: u32 = 4;

/// Looks at the shape of a database: its tables, columns and what they are for.
#[derive(Deserialize, JsonSchema)]
pub struct DescribeInput {
    database: Place,
    /// Only these tables. All of them when left out.
    #[serde(default)]
    tables: Vec<String>,
}

pub struct DescribeData;

impl Job for DescribeData {
    type Input = DescribeInput;
    const NAME: &'static str = "describe_data";
    const ABOUT: &'static str = "Shows the tables of a database with their columns, rules, comments and number of \
        rows. You usually know the shape already from the start of the conversation. Use this when something is \
        missing there.";

    fn title(input: &Self::Input) -> String {
        match input.database {
            Place::Home => "Looking at what the family keeps".into(),
            Place::Private => "Looking at what your private space holds".into(),
        }
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let wanted = (!input.tables.is_empty()).then_some(input.tables.as_slice());
        let tables = shape(input.database.space(&work.account), wanted, true).await?;
        let text = if tables.is_empty() { "There are no such tables.".into() } else { tables.join("\n\n") };
        // Names and comments can say as much as the data itself.
        Ok(Output { text, private: input.database == Place::Private })
    }
}

/// Every table with its columns, rules and comments, straight from the database, so it cannot be out of date.
pub async fn shape(space: &Space, only: Option<&[String]>, count: bool) -> Result<Vec<String>, Trouble> {
    // Counting is exact as long as it is quick.
    const SHAPE: &str = "select concat(c.relname,
            case when c.relkind in ('v', 'm') then ' (view)'
                when not $2 then ''
                when pg_relation_size(c.oid) < 20000000 then format(' (%s rows)',
                    (xpath('/row/n/text()', query_to_xml(format('select count(*) as n from %s', c.oid::regclass), false, true, '')))[1])
                else format(' (about %s rows)', greatest(c.reltuples, 0)::bigint) end,
            ': ' || obj_description(c.oid, 'pg_class'),
            E'\\n', string_agg(concat('  ', a.attname, ' ', format_type(a.atttypid, a.atttypmod),
                case when a.attnotnull then ' not null' end,
                ' default ' || pg_get_expr(d.adbin, d.adrelid),
                ' -- ' || col_description(c.oid, a.attnum)), E'\\n' order by a.attnum),
            (select string_agg(E'\\n  ' || pg_get_constraintdef(r.oid), '' order by r.contype, r.conname)
                from pg_constraint r where r.conrelid = c.oid and r.contype in ('p', 'u', 'f', 'c')))
        from pg_class c join pg_attribute a on a.attrelid = c.oid and a.attnum > 0 and not a.attisdropped
            left join pg_attrdef d on d.adrelid = c.oid and d.adnum = a.attnum
        where c.relnamespace = 'public'::regnamespace and c.relkind in ('r', 'v', 'm', 'p')
            and c.relname <> 'pages' and c.relname !~ '_migrations$'
            and ($1::text[] is null or c.relname = any($1))
        group by c.oid order by c.relname";
    let mut connection = connect(space).await?;
    Ok(sqlx::query_scalar(SHAPE).bind(only).bind(count).fetch_all(&mut *connection).await?)
}

#[derive(Deserialize, JsonSchema)]
pub struct QueryInput {
    database: Place,
    /// One PostgreSQL query that returns rows, without a semicolon.
    sql: String,
}

pub struct Query;

impl Job for Query {
    type Input = QueryInput;
    const NAME: &'static str = "query";
    const ABOUT: &'static str = "Reads data with one SQL query (PostgreSQL). Cannot change anything. Returns one \
        JSON object per row, 200 rows at most, so let the database count, sum and filter.";

    fn title(input: &Self::Input) -> String {
        match input.database {
            Place::Home => "Reading the family's data".into(),
            Place::Private => "Reading your private data".into(),
        }
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let text = look(input.database.space(&work.account), &input.sql).await?;
        Ok(Output { text, private: input.database == Place::Private })
    }
}

/// Runs one query in a transaction that cannot change anything.
pub async fn look(space: &Space, sql: &str) -> Result<String, Failure> {
    let sql = sql.trim().trim_end_matches(';');
    // Sent as a single statement, so nothing can follow or end the transaction.
    let statement = format!("with q as ({sql}\n) select row_to_json(q)::text from q limit {}", MOST_ROWS + 1);
    let mut tries = 0;
    let rows = loop {
        tries += 1;
        match rows(space, &statement).await {
            Err(trouble) if trouble.is_disconnect() && tries < TRIES => {}
            other => break other?,
        }
    };
    Ok(match rows.len() {
        0 => "No rows.".into(),
        n if n > MOST_ROWS => format!("{}\n[There are more rows. Narrow the query.]", rows[..MOST_ROWS].join("\n")),
        _ => rows.join("\n"),
    })
}

async fn rows(space: &Space, statement: &str) -> Result<Vec<String>, Trouble> {
    let mut connection = connect(space).await?;
    let mut tx = connection.begin_with("begin read only").await?;
    Ok(sqlx::query_scalar(AssertSqlSafe(statement.to_owned())).persistent(false).fetch_all(&mut *tx).await?)
}

#[derive(Deserialize, JsonSchema)]
pub struct ChangeInput {
    database: Place,
    /// What this does, in a few words the person understands, such as "Add milk to the shopping list".
    summary: String,
    /// PostgreSQL statements, one per item, without BEGIN or COMMIT. Either all of them take effect or none.
    statements: Vec<String>,
}

pub struct ChangeData;

impl Job for ChangeData {
    type Input = ChangeInput;
    const NAME: &'static str = "change_data";
    const ABOUT: &'static str = "Changes data or the shape of a database with SQL (PostgreSQL). You may create \
        tables, columns, views, functions and anything else that is useful. The hub makes a restore point before \
        changes that are hard to undo. Add RETURNING to see the changed rows.";
    const CHANGES: bool = true;

    fn title(input: &Self::Input) -> String {
        input.summary.clone()
    }

    async fn permission(work: &Work, input: &Self::Input) -> Result<Option<Request>, Failure> {
        let question = format!("Put this where the whole family can see it? {}", input.summary);
        let details = input.statements.join(";\n\n");
        Ok((input.database == Place::Home).then(|| sharing(work, &question, details)).flatten())
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let space = input.database.space(&work.account);
        if input.statements.is_empty() {
            return Err(Failure("There are no statements".into()));
        }
        for statement in &input.statements {
            check(statement)?;
        }
        if input.statements.iter().any(|statement| is_hard_to_undo(statement)) {
            let label = format!("Before: {}", input.summary);
            space.restore_points.create_before_ai_change(&label).await?;
        }
        let mut tries = 0;
        let results = loop {
            tries += 1;
            match change(space, &input.statements).await {
                Err(trouble) if trouble.is_disconnect() && tries < TRIES => {}
                other => break other?,
            }
        };
        // What rows come back can be private, and the AI wrote the rest itself.
        Ok(Output { text: results.join("\n"), private: input.database == Place::Private })
    }
}

async fn change(space: &Space, statements: &[String]) -> Result<Vec<String>, Trouble> {
    let mut connection = connect(space).await?;
    let mut tx = connection.begin().await?;
    let mut results = Vec::new();
    for (number, statement) in statements.iter().enumerate() {
        let statement = statement.trim().trim_end_matches(';');
        let result = execute(&mut tx, statement).await.map_err(|error| match error {
            Trouble::Database(sqlx::Error::Database(error)) if !is_disconnect(error.code().as_deref()) => {
                let why = readable(&sqlx::Error::Database(error));
                Trouble::Other(format!("Statement {} failed, so nothing was changed: {why}", number + 1))
            }
            other => other,
        })?;
        results.push(format!("{}. {result}", number + 1));
    }
    let missing = space.home.missing_parts_seen_by(&mut tx).await?;
    if !missing.is_empty() {
        return Err(Trouble::Other(format!(
            "Nothing was changed. The hub itself needs {}, so these have to stay as they are.",
            missing.join(", ")
        )));
    }
    space.home.announce_new_tables(&mut tx).await?;
    tx.commit().await.map_err(|error| Trouble::Other(format!("It is not clear whether this took effect: {error}")))?;
    let _ = connection.close().await;
    if statements.iter().any(|s| starts_with(s, &["create table"]))
        && !statements.iter().any(|s| starts_with(s, &["comment on"]))
    {
        results
            .push("Please describe new tables with COMMENT ON, so that you and others understand them later.".into());
    }
    Ok(results)
}

async fn execute(connection: &mut PgConnection, statement: &str) -> Result<String, Trouble> {
    // Only a single statement can be prepared, so none can hide behind another.
    connection.prepare(AssertSqlSafe(statement.to_owned()).into_sql_str()).await?;
    // The simple protocol sends every value as text, whatever its type.
    let mut results = sqlx::raw_sql(AssertSqlSafe(statement.to_owned())).fetch_many(connection);
    let (mut changed, mut rows, mut more) = (0, Vec::new(), 0);
    while let Some(result) = results.try_next().await? {
        match result {
            Either::Left(done) => changed += done.rows_affected(),
            Either::Right(_) if rows.len() == MOST_ROWS => more += 1,
            Either::Right(row) => rows.push(json(&row)?),
        }
    }
    let mut text = if changed == 0 { "Done".to_owned() } else { format!("Done, {changed} rows") };
    for row in &rows {
        text.push_str(&format!("\n{row}"));
    }
    if more > 0 {
        text.push_str(&format!("\n[{more} more rows]"));
    }
    Ok(text)
}

/// The same JSON that a query gives.
fn typed(kind: &str, text: &str) -> Value {
    match kind {
        "BOOL" => Value::Bool(text == "t"),
        "INT2" | "INT4" | "INT8" | "FLOAT4" | "FLOAT8" | "NUMERIC" | "JSON" | "JSONB" => {
            serde_json::from_str(text).unwrap_or_else(|_| text.into())
        }
        _ => text.into(),
    }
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
async fn connect(space: &Space) -> Result<HomeConnection, Trouble> {
    let mut connection = space.home.connection().await?;
    connection.close_on_drop();
    let limit = format!("set statement_timeout = {}", LONGEST_STATEMENT.as_millis());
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
    fn is_disconnect(&self) -> bool {
        matches!(self, Self::Database(sqlx::Error::Database(error)) if is_disconnect(error.code().as_deref()))
    }
}

/// PostgreSQL's hints are often what helps a model to correct its query.
fn readable(error: &sqlx::Error) -> String {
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

fn is_disconnect(code: Option<&str>) -> bool {
    code == Some("57P01")
}

/// The words a statement starts with, in lower case and without comments in front.
fn starts_with(statement: &str, words: &[&str]) -> bool {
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

fn check(statement: &str) -> Result<(), Failure> {
    if starts_with(statement, &["begin", "commit", "rollback", "start", "end", "abort", "savepoint", "prepare"]) {
        return Err(Failure("Leave out BEGIN and COMMIT, the hub adds them".into()));
    }
    if starts_with(statement, &["alter role", "alter user", "alter database", "alter system", "reassign"]) {
        return Err(Failure("The hub takes care of its own access to the database".into()));
    }
    Ok(())
}

fn is_hard_to_undo(statement: &str) -> bool {
    starts_with(statement, &["drop", "truncate", "alter", "delete", "update", "merge", "do", "with", "call", "select"])
}

#[cfg(test)]
mod tests {
    use super::*;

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
