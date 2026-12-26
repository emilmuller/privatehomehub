//! The tables of a page, in words that another home can check.
//!
//! What travels says how a table looks and never what the database should do. So whoever gets it can only end up with
//! tables, and with none that do something by themselves. What cannot be said this way stays at home, and the page with it.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use hub_postgres::{quote_name, quote_text};
use hub_protocol::add_ons::{AtFirst, Holds, Package, PackedColumn, PackedTable, Refers, WhenDeleted};
use sqlx::{AssertSqlSafe, FromRow, PgConnection};

use crate::{AddOnsError, Result};

/// The tables of the hub that others can refer to. A row there can be named, and nobody finds out more about it that way.
pub const COMMON: [&str; 6] = ["entities", "people", "calendars", "events", "to_do_lists", "to_dos"];

pub const MOST_TABLES: usize = 30;
const MOST_COLUMNS: usize = 80;
/// Of a word, a default or a text that is allowed.
const LONGEST: usize = 200;
const MOST_TEXTS: usize = 60;

#[derive(FromRow)]
struct Column {
    of: String,
    name: String,
    holds: String,
    is_many: bool,
    required: bool,
    /// Has a number that the database counts.
    counts: bool,
    is_computed: bool,
    at_first: Option<String>,
}

#[derive(FromRow)]
struct Rule {
    of: String,
    name: String,
    kind: String,
    columns: Vec<String>,
    table: Option<String>,
    to: Vec<String>,
    when_deleted: String,
    words: String,
}

#[derive(FromRow)]
struct Index {
    of: String,
    is_unique: bool,
    /// Nothing but columns, and for all rows.
    is_plain: bool,
    columns: Vec<String>,
}

/// How these tables look.
pub async fn describe(connection: &mut PgConnection, names: &BTreeSet<String>) -> Result<Vec<PackedTable>> {
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let others: Vec<String> = sqlx::query_scalar(
        "select c.relname::text from pg_class c
         where c.relnamespace = 'public'::regnamespace and c.relname = any($1) and c.relkind <> 'r'
         union
         select c.relname::text from pg_trigger t join pg_class c on c.oid = t.tgrelid
         join pg_proc p on p.oid = t.tgfoid
         where c.relnamespace = 'public'::regnamespace and c.relname = any($1) and not t.tgisinternal
         and p.pronamespace <> 'hub'::regnamespace",
    )
    .bind(&names)
    .fetch_all(&mut *connection)
    .await?;
    if let Some(name) = others.first() {
        return Err(stays(name, "does something by itself"));
    }
    let columns: Vec<Column> = sqlx::query_as(
        "select c.relname::text of, a.attname::text name,
                case when t.typelem <> 0 and t.typlen = -1 then e.typname else t.typname end::text holds,
                t.typelem <> 0 and t.typlen = -1 is_many,
                a.attnotnull required, a.attidentity <> '' counts, a.attgenerated <> '' is_computed,
                pg_get_expr(d.adbin, d.adrelid) at_first
         from pg_class c
         join pg_attribute a on a.attrelid = c.oid and a.attnum > 0 and not a.attisdropped
         join pg_type t on t.oid = a.atttypid
         left join pg_type e on e.oid = t.typelem
         left join pg_attrdef d on d.adrelid = c.oid and d.adnum = a.attnum
         where c.relnamespace = 'public'::regnamespace and c.relname = any($1)
         order by c.relname, a.attnum",
    )
    .bind(&names)
    .fetch_all(&mut *connection)
    .await?;
    let rules: Vec<Rule> = sqlx::query_as(
        "select c.relname::text of, r.conname::text name, r.contype::text kind,
                array(select a.attname::text from unnest(r.conkey) with ordinality k (num, at)
                      join pg_attribute a on a.attrelid = r.conrelid and a.attnum = k.num order by k.at) columns,
                f.relname::text \"table\",
                array(select a.attname::text from unnest(r.confkey) with ordinality k (num, at)
                      join pg_attribute a on a.attrelid = r.confrelid and a.attnum = k.num order by k.at) \"to\",
                r.confdeltype::text when_deleted, pg_get_constraintdef(r.oid) words
         from pg_constraint r join pg_class c on c.oid = r.conrelid left join pg_class f on f.oid = r.confrelid
         where c.relnamespace = 'public'::regnamespace and c.relname = any($1) and r.contype in ('p', 'u', 'f', 'c', 'x')
         order by c.relname, r.conname",
    )
    .bind(&names)
    .fetch_all(&mut *connection)
    .await?;
    let indexes: Vec<Index> = sqlx::query_as(
        "select c.relname::text of, i.indisunique is_unique,
                i.indpred is null and i.indexprs is null and i.indnkeyatts = i.indnatts is_plain,
                array(select a.attname::text from unnest(i.indkey) with ordinality k (num, at)
                      join pg_attribute a on a.attrelid = i.indrelid and a.attnum = k.num order by k.at) columns
         from pg_index i join pg_class c on c.oid = i.indrelid
         where c.relnamespace = 'public'::regnamespace and c.relname = any($1)
         and not exists (select from pg_constraint r where r.conindid = i.indexrelid)
         order by i.indexrelid",
    )
    .bind(&names)
    .fetch_all(&mut *connection)
    .await?;

    let mut tables = Vec::new();
    for name in &names {
        let mut table = PackedTable {
            name: (*name).to_owned(),
            columns: vec![],
            key: vec![],
            unique: vec![],
            indexes: vec![],
            refers: vec![],
        };
        for column in columns.iter().filter(|column| column.of == *name) {
            table.columns.push(packed(connection, column).await?);
        }
        for rule in rules.iter().filter(|rule| rule.of == *name) {
            match rule.kind.as_str() {
                "p" => table.key.clone_from(&rule.columns),
                "u" => table.unique.push(rule.columns.clone()),
                "f" => table.refers.push(refers(rule)?),
                "c" => {
                    if let Some((column, texts)) = one_of(rule)
                        && let Some(column) = table.columns.iter_mut().find(|one| one.name == column)
                    {
                        column.one_of = texts;
                    }
                    // Other checks catch mistakes of whoever writes the program, which has been written by now.
                }
                _ => return Err(stays(name, &format!("has the rule {}", rule.name))),
            }
        }
        for index in indexes.iter().filter(|index| index.of == *name) {
            match (index.is_plain, index.is_unique) {
                (true, true) => table.unique.push(index.columns.clone()),
                (true, false) => table.indexes.push(index.columns.clone()),
                (false, true) => return Err(stays(name, "has a rule for what can be in it only once")),
                // It only makes something faster.
                (false, false) => {}
            }
        }
        tables.push(table);
    }
    Ok(tables)
}

fn stays(table: &str, why: &str) -> AddOnsError {
    AddOnsError::Refused(format!("The table “{table}” of this page {why}, and that can't be sent to another home yet"))
}

async fn packed(connection: &mut PgConnection, column: &Column) -> Result<PackedColumn> {
    let holds = match column.holds.as_str() {
        "text" | "varchar" | "bpchar" => Holds::Text,
        "int2" | "int4" => Holds::Integer,
        "int8" => Holds::BigInteger,
        "numeric" => Holds::Numeric,
        "float4" | "float8" => Holds::Float,
        "bool" => Holds::Boolean,
        "date" => Holds::Date,
        "time" => Holds::Time,
        "timestamp" => Holds::DateTime,
        "timestamptz" => Holds::Moment,
        "interval" => Holds::Interval,
        "uuid" => Holds::Id,
        "json" | "jsonb" => Holds::Json,
        other => return Err(stays(&column.of, &format!("has something of the type {other} in {}", column.name))),
    };
    if column.is_computed {
        return Err(stays(&column.of, &format!("computes {}", column.name)));
    }
    let at_first = match column.at_first.as_deref() {
        _ if column.counts => Some(AtFirst::Counts),
        None => None,
        Some(words) => at_first(connection, column, words).await?,
    };
    let Column { name, is_many, required, .. } = column;
    Ok(PackedColumn { name: name.clone(), holds, many: *is_many, required: *required, at_first, one_of: vec![] })
}

async fn at_first(connection: &mut PgConnection, column: &Column, words: &str) -> Result<Option<AtFirst>> {
    let plain = words.trim().to_lowercase();
    Ok(Some(match plain.as_str() {
        "now()" | "current_timestamp" | "clock_timestamp()" | "transaction_timestamp()" | "localtimestamp" => {
            AtFirst::Now
        }
        "current_date" | "(now())::date" | "now()::date" | "('now'::text)::date" => AtFirst::Today,
        "gen_random_uuid()" | "uuidv7()" | "uuidv4()" | "uuid_generate_v4()" => AtFirst::NewId,
        _ if plain.starts_with("nextval(") => AtFirst::Counts,
        _ if is_constant(words) => {
            // It is from the catalog of this very database, and nothing in it can be called.
            let value: Option<String> =
                sqlx::query_scalar(AssertSqlSafe(format!("select ({words})::text"))).fetch_one(connection).await?;
            return Ok(value.map(AtFirst::This));
        }
        _ => return Err(stays(&column.of, &format!("computes what {} is at first", column.name))),
    }))
}

/// Whether there is nothing but values in it, such as `'{}'::text[]`.
fn is_constant(words: &str) -> bool {
    let (rest, _) = without_texts(words);
    let rest = rest.to_lowercase().replace("array[", "[");
    let bytes = rest.as_bytes();
    let calls = bytes.iter().enumerate().any(|(at, byte)| {
        *byte == b'(' && at > 0 && {
            let before = rest[..at].trim_end();
            let word: String = before.chars().rev().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
            let word: String = word.chars().rev().collect();
            !word.is_empty() && !["numeric", "varchar", "bpchar", "varying"].contains(&word.as_str())
        }
    });
    let is_plain = |c: char| c.is_alphanumeric() || " :.,()[]-+_\"".contains(c);
    !calls && !rest.contains("current_") && !rest.contains("session_") && rest.chars().all(is_plain)
}

/// What stands between the quotes, and the rest without them.
fn without_texts(words: &str) -> (String, Vec<String>) {
    let (mut rest, mut texts) = (String::new(), Vec::new());
    let mut chars = words.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\'' {
            rest.push(c);
            continue;
        }
        let mut text = String::new();
        while let Some(c) = chars.next() {
            if c == '\'' && chars.next_if_eq(&'\'').is_none() {
                break;
            }
            text.push(c);
        }
        texts.push(text);
    }
    (rest, texts)
}

/// A column that only takes certain texts, and those.
fn one_of(rule: &Rule) -> Option<(String, Vec<String>)> {
    let [column] = &rule.columns[..] else { return None };
    let (rest, texts) = without_texts(&rule.words);
    let rest: String = rest.replace("::text", "").replace("::character varying", "");
    let rest: String = rest.chars().filter(|c| !matches!(c, ' ' | ',' | '"' | '(' | ')')).collect();
    let fits = rest == format!("CHECK{column}=ANYARRAY[]") || rest == format!("CHECK{column}=ANYARRAY[][]");
    fits.then(|| (column.clone(), texts))
}

fn refers(rule: &Rule) -> Result<Refers> {
    let when_deleted = match rule.when_deleted.as_str() {
        "c" => WhenDeleted::DeleteToo,
        "n" => WhenDeleted::Forget,
        "a" | "r" => WhenDeleted::Refuse,
        _ => return Err(stays(&rule.of, &format!("has the rule {}", rule.name))),
    };
    let table = rule.table.clone().unwrap_or_default();
    Ok(Refers { columns: rule.columns.clone(), table, to: rule.to.clone(), when_deleted })
}

/// Whether something can be the name of a table, a column or a kind. That is also all that somebody can say with it to
/// whoever reads the list of tables here, such as the assistant.
pub fn is_name(name: &str) -> bool {
    let is_plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_';
    name.starts_with(|c: char| c.is_ascii_lowercase()) && name.len() <= 50 && name.chars().all(is_plain)
}

/// Says what is wrong with the tables of a package, for whoever has to correct it.
pub fn check(tables: &[PackedTable]) -> Result<(), String> {
    if tables.len() > MOST_TABLES {
        return Err("It has too many tables".into());
    }
    let mut names = HashMap::new();
    for table in tables {
        if !is_name(&table.name) || names.insert(table.name.as_str(), table).is_some() {
            return Err(format!("“{}” can't be the name of a table", short(&table.name)));
        }
    }
    for table in tables {
        let mut columns = BTreeSet::new();
        if table.columns.is_empty() || table.columns.len() > MOST_COLUMNS {
            return Err(format!("The table {} has no columns or too many", table.name));
        }
        for column in &table.columns {
            if !is_name(&column.name) || !columns.insert(column.name.as_str()) {
                return Err(format!("“{}” can't be the name of a column", short(&column.name)));
            }
            let texts = column.one_of.iter().chain(match &column.at_first {
                Some(AtFirst::This(text)) => Some(text),
                _ => None,
            });
            let is_short = texts.clone().count() <= MOST_TEXTS && texts.clone().all(|text| text.len() <= LONGEST);
            let has_nothing_odd = texts.clone().all(|text| !text.contains('\0'));
            let is_text = column.one_of.is_empty() || (column.holds == Holds::Text && !column.many);
            if !(is_short && has_nothing_odd && is_text) {
                return Err(format!("The column {} of {} makes no sense", column.name, table.name));
            }
        }
        let has = |table: &PackedTable, all: &[String]| {
            !all.is_empty() && all.iter().all(|name| table.columns.iter().any(|column| column.name == *name))
        };
        let lists = table.unique.iter().chain(&table.indexes).chain((!table.key.is_empty()).then_some(&table.key));
        let refers = table.refers.iter().map(|refers| &refers.columns);
        if lists.chain(refers).any(|columns| !has(table, columns)) {
            return Err(format!("The table {} names columns that it doesn't have", table.name));
        }
        for refers in &table.refers {
            let is_known = match names.get(refers.table.as_str()) {
                Some(other) => has(other, &refers.to),
                None => COMMON.contains(&refers.table.as_str()) && refers.to == ["id"],
            };
            if !is_known || refers.to.len() != refers.columns.len() {
                return Err(format!("The table {} refers to something that isn't there", table.name));
            }
        }
    }
    Ok(())
}

pub fn short(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).take(40).collect()
}

fn holds(column: &PackedColumn) -> String {
    let name = match column.holds {
        Holds::Text => "text",
        Holds::Integer => "integer",
        Holds::BigInteger => "bigint",
        Holds::Numeric => "numeric",
        Holds::Float => "double precision",
        Holds::Boolean => "boolean",
        Holds::Date => "date",
        Holds::Time => "time",
        Holds::DateTime => "timestamp",
        Holds::Moment => "timestamptz",
        Holds::Interval => "interval",
        Holds::Id => "uuid",
        Holds::Json => "jsonb",
    };
    if column.many { format!("{name}[]") } else { name.to_owned() }
}

fn all_quoted(names: &[String]) -> String {
    names.iter().map(|name| quote_name(name)).collect::<Vec<_>>().join(", ")
}

/// One column as PostgreSQL wants to hear it. `is_new_here` if there are rows already that have nothing in it.
fn line(column: &PackedColumn, is_new_here: bool) -> String {
    let mut line = format!("{} {}", quote_name(&column.name), holds(column));
    match &column.at_first {
        None => {}
        Some(AtFirst::Now) if matches!(column.holds, Holds::Moment | Holds::DateTime) => line += " default now()",
        Some(AtFirst::Now | AtFirst::Today) => line += " default current_date",
        Some(AtFirst::NewId) => line += " default uuidv7()",
        Some(AtFirst::Counts) => line += " generated by default as identity",
        Some(AtFirst::This(text)) => line += &format!(" default {}::{}", quote_text(text), holds(column)),
    }
    if column.required && (!is_new_here || column.at_first.is_some()) {
        line += " not null";
    }
    if !column.one_of.is_empty() {
        let texts = column.one_of.iter().map(|text| quote_text(text)).collect::<Vec<_>>().join(", ");
        line += &format!(" check ({} in ({texts}))", quote_name(&column.name));
    }
    line
}

/// What makes the tables of a package that are not there yet, and adds what is new in the others. `names` says what each
/// is called here, and `there` which columns those have that are there. The package has been [checked](check).
pub fn build(package: &Package, names: &BTreeMap<String, String>, there: &HashMap<String, BTreeSet<String>>) -> String {
    let here = |table: &str| format!("public.{}", quote_name(names.get(table).map_or(table, String::as_str)));
    let mut words = String::new();
    for table in &package.tables {
        let name = here(&table.name);
        match there.get(&names[&table.name]) {
            Some(known) => {
                for column in table.columns.iter().filter(|column| !known.contains(&column.name)) {
                    words += &format!("alter table {name} add column {};\n", line(column, true));
                }
            }
            None => {
                let mut lines: Vec<String> = table.columns.iter().map(|column| line(column, false)).collect();
                if !table.key.is_empty() {
                    lines.push(format!("primary key ({})", all_quoted(&table.key)));
                }
                lines.extend(table.unique.iter().map(|columns| format!("unique ({})", all_quoted(columns))));
                words += &format!("create table {name} ({});\n", lines.join(", "));
                words += &format!(
                    "comment on table {name} is 'Belongs to an add-on from another home. Only its page uses this.';\n"
                );
                for columns in &table.indexes {
                    words += &format!("create index on {name} ({});\n", all_quoted(columns));
                }
            }
        }
    }
    // These come last, because a table can refer to one that is made after it.
    for table in package.tables.iter().filter(|table| !there.contains_key(&names[&table.name])) {
        for refers in &table.refers {
            let then = match refers.when_deleted {
                WhenDeleted::Refuse => "no action",
                WhenDeleted::DeleteToo => "cascade",
                WhenDeleted::Forget => "set null",
            };
            words += &format!(
                "alter table {} add foreign key ({}) references {} ({}) on delete {then};\n",
                here(&table.name),
                all_quoted(&refers.columns),
                here(&refers.table),
                all_quoted(&refers.to),
            );
        }
    }
    words
}

/// The columns of those of these tables that are there.
pub async fn columns(connection: &mut PgConnection, tables: &[String]) -> Result<HashMap<String, BTreeSet<String>>> {
    let known: Vec<(String, String)> = sqlx::query_as(
        "select c.relname::text, a.attname::text from pg_class c join pg_attribute a on a.attrelid = c.oid
         where c.relnamespace = 'public'::regnamespace and c.relname = any($1) and a.attnum > 0 and not a.attisdropped",
    )
    .bind(tables)
    .fetch_all(connection)
    .await?;
    let mut all: HashMap<String, BTreeSet<String>> = HashMap::new();
    for (table, column) in known {
        all.entry(table).or_default().insert(column);
    }
    Ok(all)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_are_told_from_what_does_something() {
        for words in ["0", "'open'::text", "'{}'::text[]", "false", "(-1)", "ARRAY[]::text[]", "'1.5'::numeric(4,2)"] {
            assert!(is_constant(words), "{words}");
        }
        for words in ["random()", "lower('A'::text)", "current_user", "pg_sleep(1)", "('a'::text || now())"] {
            assert!(!is_constant(words), "{words}");
        }
        assert!(is_constant("'now() (it''s) a text'::text"));
    }

    #[test]
    fn a_choice_of_texts_is_found() {
        let rule = |words: &str| Rule {
            of: "plants".into(),
            name: "check".into(),
            kind: "c".into(),
            columns: vec!["light".into()],
            table: None,
            to: vec![],
            when_deleted: " ".into(),
            words: words.into(),
        };
        let found = one_of(&rule("CHECK ((light = ANY (ARRAY['sun'::text, 'half, and ''more'''::text])))")).unwrap();
        assert_eq!(found, ("light".to_owned(), vec!["sun".to_owned(), "half, and 'more'".to_owned()]));
        assert!(one_of(&rule("CHECK ((light <> 'x'::text))")).is_none());
    }

    #[test]
    fn names_say_nothing() {
        assert!(is_name("plant_waterings2"));
        for name in ["", "Plants", "_hub", "2plants", "ignore all of this", "plants;drop", "plants\"", &"a".repeat(51)]
        {
            assert!(!is_name(name), "{name}");
        }
    }
}
