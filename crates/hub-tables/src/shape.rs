//! What a table is made of, straight from the database.

use hub_home::{Home, SOMEONE, columns::details_of};
use hub_protocol::tables::{ColumnKind, TableCard, TableCell, TableColumn, TableView};
use sqlx::{FromRow, PgConnection, Postgres, QueryBuilder};
use uuid::Uuid;

use crate::{Result, TableError, cells, refused};

/// Counting is exact as long as it is quick.
const QUICK: i64 = 20_000_000;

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
    /// The table with what people and the AI have added, if this is one of the hub that has things in it. It may not be there
    /// yet.
    pub details: Option<Details>,
    /// Those of the details come last.
    pub columns: Vec<Column>,
}

pub struct Details {
    pub table: String,
    pub is_there: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Of {
    /// Called `t` in every statement.
    Table,
    /// Called `d` in every statement.
    Details,
}

pub struct Column {
    pub of: Of,
    pub shown: TableColumn,
    /// The name of its type for [`cells`], such as `INT4`.
    pub kind: String,
    /// The same as a statement needs it, such as `numeric(10,2)`.
    pub written_kind: String,
    /// It tells the rows apart, alone or with others.
    pub is_key: bool,
    /// In this column is the id of a thing, which the row is about.
    is_itself: bool,
}

#[derive(FromRow)]
struct CardRow {
    name: String,
    about: Option<String>,
    is_table: bool,
    size: i64,
    guess: f32,
    /// Whether a feature has said that nobody has to undo what changes in it.
    is_unkept: bool,
}

const CARDS: &str = "
    select c.relname::text as name, obj_description(c.oid, 'pg_class') as about, c.relkind in ('r', 'p') as is_table,
        pg_relation_size(c.oid) as size, c.reltuples as guess,
        exists (select from hub.unkept u where u.tab = c.relname) as is_unkept
    from pg_class c
    where c.relnamespace = 'public'::regnamespace and c.relkind in ('r', 'v', 'm', 'p')
        and ($1::text is null or c.relname = $1)
    order by c.relname";

async fn card(connection: &mut PgConnection, home: &Home, row: CardRow) -> Result<(TableCard, bool)> {
    let rows = match row.size < QUICK {
        true => {
            let mut query = QueryBuilder::<Postgres>::new("select count(*) from ");
            let count = query.push(quoted(&row.name)).build_query_scalar::<i64>();
            count.fetch_one(connection).await?
        }
        false => row.guess as i64,
    };
    let for_people = home.for_people(&row.name);
    let card = TableCard {
        seen_by: Vec::new(),
        title: for_people.map_or_else(|| cells::title(&row.name), |shown| shown.title.into()),
        about: for_people.map_or_else(|| row.about.unwrap_or_default(), |shown| shown.about.into()),
        rows: rows.max(0) as u64,
        // The rest is where a feature keeps track of itself.
        is_from_hub: home.is_from_hub(&row.name) || row.is_unkept || row.name.ends_with("_migrations"),
        kind: for_people.map(|shown| shown.kind.into()),
        name: row.name,
    };
    Ok((card, row.is_table))
}

pub async fn cards(connection: &mut PgConnection, home: &Home) -> Result<Vec<TableCard>> {
    let rows: Vec<CardRow> = sqlx::query_as(CARDS).bind(None::<&str>).fetch_all(&mut *connection).await?;
    let mut cards = Vec::new();
    // What was added to a table of the hub is shown with that.
    for row in rows.into_iter().filter(|row| home.says_more_about(&row.name).is_none()) {
        cards.push(card(connection, home, row).await?.0);
    }
    Ok(cards)
}

/// A table with everything that was added to it.
pub async fn of(connection: &mut PgConnection, home: &Home, name: &str) -> Result<Shape> {
    let mut shape = alone(connection, home, name).await?;
    if !(shape.is_table && shape.card.is_from_hub && shape.has_things()) {
        return Ok(shape);
    }
    let table = details_of(name);
    let mut added = columns(connection, &table).await?;
    shape.details = Some(Details { is_there: !added.is_empty(), table });
    added.retain(|column| !column.is_key);
    shape.columns.extend(added.into_iter().map(|column| Column { of: Of::Details, ..own(column) }));
    // People have less use for what only a program would write.
    shape.columns.sort_by_key(|column| column.shown.kind == ColumnKind::Other && !column.shown.is_own);
    Ok(shape)
}

/// Only what is in this table itself.
pub async fn alone(connection: &mut PgConnection, home: &Home, name: &str) -> Result<Shape> {
    let row: Option<CardRow> = sqlx::query_as(CARDS).bind(name).fetch_optional(&mut *connection).await?;
    let row = row.ok_or(TableError::NotFound)?;
    let (card, is_table) = card(connection, home, row).await?;
    let mut columns = columns(connection, name).await?;
    if is_table && !card.is_from_hub {
        columns = columns.into_iter().map(own).collect();
    }
    if SOMEONE.contains(&name) {
        // Only programs have to know whether a row stands in for somebody.
        columns.retain(|column| column.shown.name != "stands_in");
    }
    Ok(Shape { card, is_table, details: None, columns })
}

fn own(mut column: Column) -> Column {
    column.shown.is_own = !column.is_key;
    column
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
    /// To something in `entities`, also by way of the table that says more about it.
    leads_to_thing: bool,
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
            exists (select from pg_constraint r where r.conrelid = c.oid and r.contype = 'f'
                and r.conkey = array[a.attnum] and (r.confrelid = 'entities'::regclass or exists (
                    select from pg_constraint i join pg_attribute id on id.attrelid = i.conrelid and id.attname = 'id'
                    where i.conrelid = r.confrelid and i.contype = 'f' and i.conkey = array[id.attnum]
                        and i.confrelid in ('entities'::regclass, 'people'::regclass)))) as leads_to_thing,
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
        let is_thing = row.leads_to_thing;
        // The row is about that thing, and people read what it is called.
        let is_itself = is_thing && row.is_key && row.name == "id";
        let choices = row.choices.or_else(|| row.check.as_deref().and_then(chosen_from)).unwrap_or_default();
        Column {
            of: Of::Table,
            is_itself,
            shown: TableColumn {
                title: match &*row.name {
                    _ if is_itself => "Name".into(),
                    name if is_thing => cells::title(name.strip_suffix("_id").unwrap_or(name)),
                    name => cells::title(name),
                },
                about: row.about.unwrap_or_default(),
                kind: kind_of(&kind, is_thing, !choices.is_empty()),
                is_required: row.is_needed && !row.has_default,
                // Nobody numbers the rows by hand.
                is_fixed: row.is_fixed || row.is_key && row.has_default,
                has_default: row.has_default,
                is_own: false,
                only: Vec::new(),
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
    Ok(found
        .into_iter()
        .map(|(is, reads)| TableCell { is: Some(is), reads: Some(reads), ..TableCell::default() })
        .collect())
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

    /// The name of it in a statement about the rows of a [`Shape::rows`].
    pub fn called(&self) -> String {
        let table = match self.of {
            Of::Table => "t",
            Of::Details => "d",
        };
        format!("{table}.{}", quoted(&self.shown.name))
    }
}

/// What a thing is called.
pub fn name_of(id: &str) -> String {
    format!("(select e.name from entities e where e.id = {id})")
}

/// The order that somebody wants to see rows in. It is the same for every database that has some.
pub struct Order {
    /// Nothing if one row is as good as another.
    column: Option<String>,
    descending: bool,
}

impl Order {
    /// The newest come first unless somebody has chosen something else. Things are in the order of their names if they can be
    /// without a day, such as people without a birthday.
    pub fn of(shapes: &[&Shape], view: &TableView) -> Self {
        let known = |name: &&String| shapes.iter().any(|shape| shape.column(name).is_ok());
        if let Some(chosen) = view.sort.as_ref().filter(known) {
            return Self { column: Some(chosen.clone()), descending: view.descending };
        }
        let newest = shapes.iter().find_map(|shape| {
            let can_be_without = shape.has_things();
            let is_day = |column: &&Column| {
                let is_day = matches!(column.shown.kind, ColumnKind::Date | ColumnKind::Moment);
                is_day && (column.shown.is_required || !can_be_without)
            };
            let days: Vec<&Column> = shape.columns.iter().filter(is_day).collect();
            // When something was written down says less than the day that it is about.
            let is_stamp = |column: &Column| column.shown.name.ends_with("_at") || column.shown.name == "added";
            days.iter().find(|column| !is_stamp(column)).or(days.first()).copied()
        });
        let itself = || shapes.iter().find_map(|shape| shape.columns.iter().find(|column| column.is_itself));
        let column = newest.or_else(itself).map(|column| column.shown.name.clone());
        Self { column, descending: newest.is_some() }
    }

    fn column<'a>(&self, shape: &'a Shape) -> Option<&'a Column> {
        shape.column(self.column.as_deref()?).ok()
    }

    /// What a row is compared by.
    pub fn key(&self, shape: &Shape) -> String {
        match self.column(shape) {
            Some(column) if column.shown.kind == ColumnKind::Thing => format!("lower({})", name_of(&column.called())),
            Some(column) => column.called(),
            None => "null::text".into(),
        }
    }

    /// The type of that, if the table has the column.
    pub fn kind<'a>(&self, shape: &'a Shape) -> Option<&'a str> {
        let column = self.column(shape)?;
        Some(if column.shown.kind == ColumnKind::Thing { "text" } else { &column.written_kind })
    }

    pub fn way(&self) -> &'static str {
        if self.descending { "desc nulls last" } else { "asc nulls last" }
    }

    /// The rest of an `order by`, which never leaves open which of two rows comes first.
    pub fn written(&self, shape: &Shape) -> String {
        let keys = shape.columns.iter().filter(|column| column.is_key).map(Column::called);
        [format!("{} {}", self.key(shape), self.way())].into_iter().chain(keys).collect::<Vec<_>>().join(", ")
    }
}

impl Shape {
    /// All rows, for the `from` of a statement.
    pub fn rows(&self) -> String {
        let table = quoted(&self.card.name);
        match self.details.as_ref().filter(|details| details.is_there) {
            Some(details) => format!("{table} t left join {} d on d.id = t.id", quoted(&details.table)),
            None => format!("{table} t"),
        }
    }

    /// The same for these things alone, also for those that are only in the table beside it. It ends with a condition.
    pub fn rows_about(&self, query: &mut QueryBuilder<Postgres>, things: &[Uuid]) {
        query.push("unnest(").push_bind(things.to_vec()).push(") s(id) left join ");
        query.push(quoted(&self.card.name)).push(" t on t.id = s.id");
        let details = self.details.as_ref().filter(|details| details.is_there);
        if let Some(details) = details {
            query.push(format!(" left join {} d on d.id = s.id", quoted(&details.table)));
        }
        query.push(" where (t.id is not null");
        query.push(if details.is_some() { " or d.id is not null)" } else { ")" });
    }

    /// Whether each row is about a thing, such as a person or a car.
    pub fn has_things(&self) -> bool {
        self.columns.iter().any(|column| column.is_itself)
    }

    /// All that a row says, for looking for something in it, also what the things are called that it names.
    pub fn whole(&self) -> String {
        let mut all = vec!["t::text".to_owned()];
        if self.details.as_ref().is_some_and(|details| details.is_there) {
            all.push("d::text".into());
        }
        let things = self.columns.iter().filter(|column| column.shown.kind == ColumnKind::Thing);
        all.extend(things.map(|column| name_of(&column.called())));
        format!("concat_ws(' ', {})", all.join(", "))
    }

    pub fn column(&self, name: &str) -> Result<&Column> {
        self.columns.iter().find(|one| one.shown.name == name).ok_or(TableError::NotFound)
    }

    /// One that people and the AI have added, and may do with what they want.
    pub fn own_column(&self, name: &str) -> Result<&Column> {
        let column = self.column(name)?;
        match column.shown.is_own {
            true => Ok(column),
            false => Err(refused(format!("The hub needs “{}”, so it stays", column.shown.title))),
        }
    }

    pub fn changeable(&self, name: &str) -> Result<&Column> {
        let column = self.column(name)?;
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
            query.push(format!("{} = ", column.called())).push_bind(key.clone());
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
