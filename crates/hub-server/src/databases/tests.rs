//! Taking things out of a database and bringing them to another one works without knowing what the tables are for. So here is
//! a row in every one of them, also in those that nobody thought of.
//!
//! No hub is running here: it would tidy up rows that mean nothing to it, and add some of its own.

use std::collections::HashMap;

use clap::Parser;
use hub_home::{Home, bring, take};
use hub_live::Live;
use hub_protocol::{Audience, data::DataCopy};
use regex::{Captures, Regex};
use sqlx::{AssertSqlSafe, FromRow, PgConnection};
use tempfile::TempDir;
use uuid::Uuid;

use super::Databases;
use crate::{Config, secrets::Secrets};

/// What a column needs that doesn't take just anything, as SQL. A new table that fails here needs a line.
const EXAMPLES: [(&str, &str, &str); 4] = [
    ("absences", "back_on", "'2027-01-03'"),
    ("calendars", "content", r#"'{"type": "events"}'"#),
    // Only what has changed about one event of many has both.
    ("events", "series_id", "null"),
    ("events", "original", "null"),
];

/// Whom everything mentions.
const PERSON: &str = "people";

#[derive(Debug, FromRow)]
struct Column {
    table: String,
    name: String,
    /// Without what is specific about it, such as the length of a text.
    kind: String,
    /// It is all that says which row this is.
    is_key: bool,
    /// The table that it refers to.
    refers_to: Option<String>,
    /// What it can be, if there is a list.
    one_of: Option<String>,
}

const COLUMNS: &str = "select c.relname::text as \"table\", a.attname::text as name, format_type(a.atttypid, null) as kind,
        exists (select from pg_constraint k where k.conrelid = c.oid and k.contype = 'p' and k.conkey = array[a.attnum]) as is_key,
        (select f.confrelid::regclass::text from pg_constraint f
            where f.conrelid = c.oid and f.contype = 'f' and f.conkey = array[a.attnum]) as refers_to,
        (select (regexp_match(pg_get_constraintdef(k.oid), 'ARRAY\\[(''[^'']*'')'))[1] from pg_constraint k
            where k.conrelid = c.oid and k.contype = 'c' and k.conkey = array[a.attnum] limit 1) as one_of
    from pg_class c join pg_attribute a on a.attrelid = c.oid
    where c.relnamespace = 'public'::regnamespace and c.relkind = 'r' and c.relname not like '\\_%'
      and a.attnum > 0 and not a.attisdropped and a.attgenerated = '' and a.attidentity = '' and a.attname <> 'seen_by'
    order by c.relname, a.attnum";

impl Column {
    /// Something that fits into it. `ids` has the id of the row in each table.
    fn example(&self, ids: &HashMap<String, Uuid>) -> String {
        let is_it = |(table, column, _): &&(&str, &str, &str)| *table == self.table && *column == self.name;
        if let Some((.., example)) = EXAMPLES.iter().find(is_it) {
            return (*example).to_owned();
        }
        if self.kind == "uuid" {
            let row = match self.refers_to.as_deref() {
                _ if self.is_key && self.refers_to.as_deref().is_none_or(|table| table == "entities") => &self.table,
                None | Some("entities") => PERSON,
                Some(table) => table,
            };
            return format!("'{}'", ids[row]);
        }
        if let Some(first) = &self.one_of {
            return first.clone();
        }
        let example = |kind: &str| match kind {
            // Some name things of others, which can be a word or have an id.
            "text" if self.name == "id" => format!("'{}'", ids[PERSON]),
            "text" if self.name == "color" => "'#336699'".into(),
            "text" => "'x'".into(),
            "uuid" => format!("'{}'", ids[PERSON]),
            "jsonb" => format!(r#"'{{"x": "{}"}}'"#, ids[PERSON]),
            "boolean" => "true".into(),
            "smallint" | "integer" | "bigint" | "double precision" | "numeric" => "3".into(),
            "date" => "'2027-01-02'".into(),
            "time without time zone" => "'08:30'".into(),
            "timestamp without time zone" => "'2027-01-02 08:30'".into(),
            "timestamp with time zone" => "'2027-01-02 08:30:00.123456+01'".into(),
            "bytea" => r"'\x00ff'".into(),
            other => panic!("how does {other} look? It is in {}.{}", self.table, self.name),
        };
        match self.kind.strip_suffix("[]") {
            Some(kind) => format!("array[{}]::{}", example(kind), self.kind),
            None => example(&self.kind),
        }
    }
}

/// Puts a row into every table. Returns the id that each of them has, if it has one.
async fn fill(db: &mut PgConnection) -> HashMap<String, Uuid> {
    let columns: Vec<Column> = sqlx::query_as(COLUMNS).fetch_all(&mut *db).await.unwrap();
    let ids: HashMap<String, Uuid> = columns.iter().map(|column| (column.table.clone(), Uuid::now_v7())).collect();
    let mut rows = String::from("begin; set constraints all deferred;");
    for table in columns.chunk_by(|one, next| one.table == next.table) {
        let name = &table[0].table;
        let names: Vec<&str> = table.iter().map(|column| column.name.as_str()).collect();
        let values: Vec<String> = table.iter().map(|column| column.example(&ids)).collect();
        // Whatever has a page of its own is a thing.
        let is_a_thing = table.iter().any(|column| column.is_key && column.refers_to.as_deref() == Some("entities"));
        if is_a_thing {
            let thing = format!("insert into entities (id, kind, name) values ('{}', '{name}', 'x');\n", ids[name]);
            rows.push_str(&thing);
        }
        let row = format!("insert into {name} ({}) values ({});\n", names.join(", "), values.join(", "));
        rows.push_str(&row);
    }
    rows.push_str("commit;");
    if let Err(error) = sqlx::raw_sql(AssertSqlSafe(rows.clone())).execute(&mut *db).await {
        panic!("{error}. If it is about a new table, say in EXAMPLES what a row of it needs\n{rows}");
    }
    ids
}

/// The rows of each table. Whoever has something already gets a new one with another id.
fn rows(copy: &DataCopy, is_exact: bool) -> HashMap<&str, Vec<String>> {
    let id = Regex::new("[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}").unwrap();
    let whose = Regex::new(r#", "seen_by": "[^"]*"|"seen_by": "[^"]*", "#).unwrap();
    let without = |row: &str| {
        let row = whose.replace(row, "");
        match is_exact {
            true => row.into_owned(),
            false => id.replace_all(&row, |_: &Captures| "an id").into_owned(),
        }
    };
    copy.tables.iter().map(|table| (&*table.name, table.rows.iter().map(|row| without(row.get())).collect())).collect()
}

async fn everything(home: &Home) -> DataCopy {
    take(home, Uuid::nil(), Audience::Private, &[]).await.unwrap()
}

/// A copy of a row of every table, without what every hub begins with.
async fn filled(home: &Home) -> DataCopy {
    let ids = fill(&mut *home.connection().await.unwrap()).await;
    let mut copy = everything(home).await;
    let is_from_here = |row: &str| row.contains(r#""x""#) || ids.values().any(|id| row.contains(&id.to_string()));
    copy.tables.iter_mut().for_each(|table| table.rows.retain(|row| is_from_here(row.get())));
    let empty: Vec<_> = copy.tables.iter().filter(|table| table.rows.is_empty()).map(|table| &table.name).collect();
    assert_eq!((copy.tables.len(), empty), (ids.len(), vec![]), "the assistant sees all of it");
    copy
}

/// What the family has, and what two accounts have for themselves.
struct Homes {
    family: Home,
    one: Home,
    another: Home,
}

impl Homes {
    async fn of(databases: &Databases) -> Self {
        let private = async || databases.private_homes.open(Uuid::now_v7()).await.unwrap().home;
        Self { family: databases.home.clone(), one: private().await, another: private().await }
    }
}

async fn comes_along(here: Homes, there: Homes) {
    let (family, private) = (filled(&here.family).await, filled(&here.one).await);
    let ways = [
        (&family, &there.family, true),
        (&private, &there.one, true),
        // It is still there where it was, so it can't have the same ids.
        (&private, &here.another, false),
    ];
    for (copy, to, is_exact) in ways {
        let brought = bring(to, copy).await.unwrap();
        assert_eq!(brought.left_out, Vec::<String>::new());
        let arrived = everything(to).await;
        let arrived = rows(&arrived, is_exact);
        for (table, rows) in rows(copy, is_exact) {
            for row in rows {
                assert!(arrived[table].contains(&row), "{table}: {row} isn't in {:#?}", arrived[table]);
            }
        }
    }
}

#[derive(Parser)]
struct Arguments {
    #[command(flatten)]
    config: Config,
}

async fn open() -> (Databases, TempDir) {
    let folder = tempfile::tempdir().unwrap();
    let config = Config { database_url: None, ..Arguments::parse_from(["homehub"]).config };
    let secrets = Secrets::open(folder.path()).unwrap();
    (Databases::open(&config, folder.path(), &secrets, &Live::default()).await.unwrap(), folder)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_row_of_every_table_comes_along() {
    let ((here, _files), (there, _others)) = tokio::join!(open(), open());
    // By itself, so that the databases are closed even if it fails.
    let test = tokio::spawn(comes_along(Homes::of(&here).await, Homes::of(&there).await)).await;
    let (here, there) = tokio::join!(here.close(), there.close());
    test.unwrap();
    here.and(there).unwrap();
}
