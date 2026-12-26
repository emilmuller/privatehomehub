//! What a table is made of, straight from the database.

use hub_home::Home;
use hub_protocol::{
    Audience,
    tables::{ColumnKind, TableCard, TableCell, TableColumn, TableView},
};
use sqlx::{FromRow, PgConnection, Postgres, QueryBuilder};

use crate::{Result, TableError, cells, refused};

/// Counting is exact as long as it is quick.
const QUICK: i64 = 20_000_000;

/// The database writes these down for the hub, and people do not look for them.
const NOT_LISTED: [&str; 3] = ["pages", "screens", "customizations"];

/// More than these are not chosen from a list.
const CHOICES: i64 = 200;

/// A name in a statement, whatever it is.
pub fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

pub struct Shape {
    pub card: TableCard,
    /// Not a view, which nobody can change.
    pub is_table: bool,
    pub columns: Vec<Column>,
}

pub struct Column {
    pub shown: TableColumn,
    /// The name of its type for [`cells`], such as `INT4`.
    pub kind: String,
    /// The same as a statement needs it, such as `numeric(10,2)`.
    pub written_kind: String,
    /// It tells the rows apart, alone or with others.
    pub is_key: bool,
}

#[derive(FromRow)]
struct CardRow {
    name: String,
    about: Option<String>,
    is_table: bool,
    size: i64,
    guess: f32,
}

const CARDS: &str = "
    select c.relname::text as name, obj_description(c.oid, 'pg_class') as about, c.relkind in ('r', 'p') as is_table,
        pg_relation_size(c.oid) as size, c.reltuples as guess
    from pg_class c
    where c.relnamespace = 'public'::regnamespace and c.relkind in ('r', 'v', 'm', 'p')
        and ($1::text is null or c.relname = $1)
        and not exists (select from hub.unkept u where u.tab = c.relname)
    order by c.relname";

async fn card(connection: &mut PgConnection, home: &Home, of: Audience, row: CardRow) -> Result<(TableCard, bool)> {
    let rows = match row.size < QUICK {
        true => {
            let mut query = QueryBuilder::<Postgres>::new("select count(*) from ");
            let count = query.push(quoted(&row.name)).build_query_scalar::<i64>();
            count.fetch_one(connection).await?
        }
        false => row.guess as i64,
    };
    let card = TableCard {
        of,
        title: cells::title(&row.name),
        about: row.about.unwrap_or_default(),
        rows: rows.max(0) as u64,
        is_from_hub: home.is_from_hub(&row.name),
        name: row.name,
        page: None,
    };
    Ok((card, row.is_table))
}

pub async fn cards(connection: &mut PgConnection, home: &Home, of: Audience) -> Result<Vec<TableCard>> {
    let rows: Vec<CardRow> = sqlx::query_as(CARDS).bind(None::<&str>).fetch_all(&mut *connection).await?;
    let mut cards = Vec::new();
    for row in rows.into_iter().filter(|row| is_listed(&row.name)) {
        cards.push(card(connection, home, of, row).await?.0);
    }
    Ok(cards)
}

/// What a feature writes down about itself says nothing to people.
fn is_listed(name: &str) -> bool {
    !NOT_LISTED.contains(&name) && !name.starts_with('_') && !name.ends_with("_migrations")
}

pub async fn of(connection: &mut PgConnection, home: &Home, of: Audience, name: &str) -> Result<Shape> {
    let row: Option<CardRow> = sqlx::query_as(CARDS).bind(name).fetch_optional(&mut *connection).await?;
    let row = row.filter(|row| is_listed(&row.name)).ok_or(TableError::NotFound)?;
    let (card, is_table) = card(connection, home, of, row).await?;
    let columns = columns(connection, name).await?;
    Ok(Shape { card, is_table, columns })
}

#[derive(FromRow)]
struct ColumnRow {
    name: String,
    kind: String,
    written_kind: String,
    about: Option<String>,
    is_needed: bool,
    has_default: bool,
    is_fixed: bool,
    is_key: bool,
    leads_to: Option<String>,
    choices: Option<Vec<String>>,
    /// What it checks, as the database writes it.
    check: Option<String>,
}

async fn columns(connection: &mut PgConnection, table: &str) -> Result<Vec<Column>> {
    const COLUMNS: &str = "
        select a.attname::text as name, upper(t.typname::text) as kind,
            format_type(a.atttypid, a.atttypmod) as written_kind, col_description(c.oid, a.attnum) as about,
            a.attnotnull as is_needed, a.atthasdef or a.attidentity <> '' as has_default,
            a.attgenerated <> '' or a.attidentity = 'a' as is_fixed,
            exists (select from pg_constraint r where r.conrelid = c.oid and r.contype = 'p'
                and a.attnum = any(r.conkey)) as is_key,
            (select f.relname::text from pg_constraint r join pg_class f on f.oid = r.confrelid
                where r.conrelid = c.oid and r.contype = 'f' and r.conkey = array[a.attnum] limit 1) as leads_to,
            (select array_agg(e.enumlabel::text order by e.enumsortorder) from pg_enum e where e.enumtypid = t.oid)
                as choices,
            (select pg_get_constraintdef(r.oid) from pg_constraint r where r.conrelid = c.oid and r.contype = 'c'
                and r.conkey = array[a.attnum] and pg_get_constraintdef(r.oid) like '%= ANY (ARRAY[%' limit 1)
                as check
        from pg_class c join pg_attribute a on a.attrelid = c.oid and a.attnum > 0 and not a.attisdropped
            join pg_type t on t.oid = a.atttypid
        where c.relnamespace = 'public'::regnamespace and c.relname = $1
        order by a.attnum";
    let rows: Vec<ColumnRow> = sqlx::query_as(COLUMNS).bind(table).fetch_all(&mut *connection).await?;
    let column = |row: ColumnRow| {
        // Every list has a type of its own, which PostgreSQL calls `_int4`.
        let kind = row.kind.strip_prefix('_').map_or(row.kind.clone(), |inside| format!("{inside}[]"));
        let is_thing = matches!(row.leads_to.as_deref(), Some("entities" | "people"));
        let choices = row.choices.or_else(|| row.check.as_deref().and_then(chosen_from)).unwrap_or_default();
        Column {
            shown: TableColumn {
                title: cells::title(&row.name),
                about: row.about.unwrap_or_default(),
                kind: kind_of(&kind, is_thing, !choices.is_empty()),
                is_required: row.is_needed && !row.has_default,
                // Nobody numbers the rows by hand.
                is_fixed: row.is_fixed || row.is_key && row.has_default,
                has_default: row.has_default,
                choices: choices.into_iter().map(|is| TableCell { is: Some(is), ..TableCell::default() }).collect(),
                name: row.name,
            },
            kind,
            written_kind: row.written_kind,
            is_key: row.is_key,
        }
    };
    let mut columns: Vec<Column> = rows.into_iter().map(column).collect();
    for column in columns.iter_mut().filter(|column| column.shown.kind == ColumnKind::Thing) {
        column.shown.choices = things(connection, table, &column.shown.name).await?;
    }
    Ok(columns)
}

/// What stands in `CHECK ((state = ANY (ARRAY['planned'::text, 'done'::text])))`, which is what the database makes of
/// `state in ('planned', 'done')`.
fn chosen_from(check: &str) -> Option<Vec<String>> {
    let (_, list) = check.split_once("= ANY (ARRAY[")?;
    let (mut all, mut rest) = (Vec::new(), list);
    while let Some(text) = rest.strip_prefix('\'') {
        let mut end = 0;
        // Two of them are one in the text.
        while !text[end..].starts_with('\'') || text[end + 1..].starts_with('\'') {
            end += if text[end..].starts_with("''") { 2 } else { text[end..].chars().next()?.len_utf8() };
        }
        all.push(text[..end].replace("''", "'"));
        rest = text[end..].split_once(", ").map_or("", |(_, rest)| rest);
    }
    (!all.is_empty()).then_some(all)
}

/// Everything that a column which leads to a person or a thing can lead to: more of the kind that is there already, and
/// people as long as nothing is.
async fn things(connection: &mut PgConnection, table: &str, column: &str) -> Result<Vec<TableCell>> {
    let mut query = QueryBuilder::<Postgres>::new(format!(
        "with used as (
            select distinct e.kind from entities e where e.id in (select t.{} from {} t))
        select e.id::text, e.name from entities e
        where e.name <> '' and (e.kind in (select kind from used) or not exists (select from used) and e.kind = 'person')
        order by lower(e.name), e.id limit ",
        quoted(column),
        quoted(table)
    ));
    let found: Vec<(String, String)> = query.push_bind(CHOICES).build_query_as().fetch_all(connection).await?;
    Ok(found.into_iter().map(|(is, reads)| TableCell { is: Some(is), reads: Some(reads), is_cut: false }).collect())
}

fn kind_of(kind: &str, is_thing: bool, has_choices: bool) -> ColumnKind {
    match kind {
        "UUID" if is_thing => ColumnKind::Thing,
        _ if has_choices => ColumnKind::Text,
        "TEXT" | "VARCHAR" | "BPCHAR" | "NAME" | "CITEXT" => ColumnKind::Text,
        "INT2" | "INT4" | "INT8" | "FLOAT4" | "FLOAT8" | "NUMERIC" | "MONEY" => ColumnKind::Number,
        "BOOL" => ColumnKind::YesOrNo,
        "DATE" => ColumnKind::Date,
        "TIME" | "TIMETZ" => ColumnKind::Time,
        "TIMESTAMP" | "TIMESTAMPTZ" => ColumnKind::Moment,
        _ => ColumnKind::Other,
    }
}

impl Column {
    /// An id says nothing to people, unless it is the one of a thing that has a name.
    pub fn is_shown(&self) -> bool {
        !matches!(self.kind.as_str(), "UUID" | "UUID[]") || self.shown.kind == ColumnKind::Thing
    }
}

impl Shape {
    /// The rest of an `order by`, which never leaves open which of two rows comes first.
    pub fn order(&self, view: &TableView) -> String {
        let chosen = view.sort.as_deref().and_then(|name| self.columns.iter().find(|one| one.shown.name == name));
        let is_day = |column: &&Column| matches!(column.shown.kind, ColumnKind::Date | ColumnKind::Moment);
        // When something was written down says less than the day that it is about.
        let newest = || {
            let days: Vec<&Column> = self.columns.iter().filter(is_day).collect();
            let is_stamp = |column: &Column| column.shown.name.ends_with("_at") || column.shown.name == "added";
            days.iter().find(|column| !is_stamp(column)).or(days.first()).copied()
        };
        let mut order = match (chosen, newest()) {
            (Some(column), _) => {
                let way = if view.descending { "desc nulls last" } else { "asc nulls last" };
                vec![format!("t.{} {way}", quoted(&column.shown.name))]
            }
            (None, Some(column)) => vec![format!("t.{} desc nulls last", quoted(&column.shown.name))],
            (None, None) => Vec::new(),
        };
        let keys = self.columns.iter().filter(|column| column.is_key);
        order.extend(keys.map(|column| format!("t.{}", quoted(&column.shown.name))));
        if order.is_empty() { "1".into() } else { order.join(", ") }
    }

    pub fn changeable(&self, name: &str) -> Result<&Column> {
        let column = self.columns.iter().find(|one| one.shown.name == name).ok_or(TableError::NotFound)?;
        match column.shown.is_fixed {
            true => Err(refused(format!("“{}” is filled in automatically", column.shown.title))),
            false => Ok(column),
        }
    }

    /// The end of a statement that is only about the row with this key.
    pub fn this_row(&self, query: &mut QueryBuilder<Postgres>, key: &[String]) -> Result<()> {
        let keys: Vec<&Column> = self.columns.iter().filter(|column| column.is_key).collect();
        if keys.is_empty() || keys.len() != key.len() {
            return Err(refused(
                "This table has nothing that tells its rows apart, so only the assistant can change them",
            ));
        }
        for (at, (column, key)) in keys.into_iter().zip(key).enumerate() {
            query.push(if at == 0 { " where " } else { " and " });
            query.push(format!("t.{} = ", quoted(&column.shown.name))).push_bind(key.clone());
            query.push(format!("::text::{}", column.written_kind));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::chosen_from;

    #[test]
    fn a_check_says_what_can_be_chosen() {
        let check = "CHECK ((state = ANY (ARRAY['planned'::text, 'isn''t, yet'::text, 'gjort å'::text])))";
        assert_eq!(chosen_from(check).unwrap(), ["planned", "isn't, yet", "gjort å"]);
        assert_eq!(chosen_from("CHECK ((n = ANY (ARRAY[1, 2])))"), None);
        assert_eq!(chosen_from("CHECK ((cost >= 0))"), None);
    }
}
