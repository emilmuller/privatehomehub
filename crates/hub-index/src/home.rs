//! What the family has in the database, and what each person has for themselves.
//!
//! The AI makes tables there that nobody has thought of yet, so this looks at how the tables are connected instead of
//! knowing any of them. An entity is a thing, together with its details in other tables and with what it is linked to. A
//! row with an id of its own is a thing too, such as one item of a packing list, and belongs to what it refers to.
//!
//! A feature keeps out what nobody looks for with `Home::leave_out_of_search`.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    sync::Arc,
};

use futures::future::BoxFuture;
use hub_home::{Home, HomeConnection, PrivateHomes, rooms::AllTables};
use hub_search::{Key, Part, Thing};
use jiff::{Timestamp, civil::DateTime, tz::TimeZone};
use serde_json::Value;
use sqlx::{AssertSqlSafe, PgConnection};
use uuid::Uuid;

use crate::{Across, Audience, Only, Source, version_of};

/// The tables where some people also see what belongs to others: how something is called that they have to do with.
const KNOWN: [&str; 2] = ["entities", "people"];

/// All that some people see, also in the tables that the AI has made for them.
pub(crate) struct Seen {
    pub connection: HomeConnection,
    pub tables: Vec<Table>,
    /// What only stands here because everybody knows it, such as the people at home. It belongs to others.
    others: HashSet<Uuid>,
}

impl Seen {
    pub async fn open(home: &Home) -> anyhow::Result<Self> {
        let mut hub = home.connection().await?;
        let others = "select id from entities where seen_by <> hub.writes()";
        let others: Vec<Uuid> = sqlx::query_scalar(others).fetch_all(&mut *hub).await?;
        let left_out: Vec<(String, String)> =
            sqlx::query_as("select tab, col from hub.unsearched").fetch_all(&mut *hub).await?;
        drop(hub);
        let all = home.all_tables().await?;
        let mut connection = all.home.connection().await?;
        let mut tables = tables(&mut connection, &all).await?;
        for (table, left_out) in left_out {
            let columns = tables.iter_mut().filter(|one| one.name == table).flat_map(|one| &mut one.columns);
            columns
                .filter(|column| left_out == "*" || left_out == column.name)
                .for_each(|column| column.left_out = true);
        }
        Ok(Self { connection, tables, others: others.into_iter().collect() })
    }

    /// Those of these that are theirs.
    pub async fn things(&mut self, ids: &[Uuid], zone: &TimeZone) -> anyhow::Result<Vec<Thing>> {
        let whole = |(thing, says): (Thing, Says)| {
            let mut thing = Thing { parts: vec![Part::from(says.together())], ..thing };
            thing.version = version_of(&thing);
            thing
        };
        Ok(self.read(ids, zone).await?.into_iter().map(whole).collect())
    }

    /// Without what they only know the name of. When they have written something down about a thing of others, such as the
    /// shoe size of a child, it is one of theirs as well.
    async fn theirs(&mut self, mut ids: Vec<Uuid>) -> anyhow::Result<Vec<Uuid>> {
        let of_others: Vec<Uuid> = ids.iter().filter(|id| self.others.contains(id)).copied().collect();
        if of_others.is_empty() {
            return Ok(ids);
        }
        let details = self.tables.iter().filter(|table| table.has_things() && !KNOWN.contains(&&*table.name));
        let details = details.map(|table| format!("select id from {} where id = any($1)", table.from));
        let known: HashSet<Uuid> = self.look(details.collect(), &of_others).await?.into_iter().collect();
        ids.retain(|id| !self.others.contains(id) || known.contains(id));
        Ok(ids)
    }

    /// The same without their parts, and what the database says about each.
    async fn read(&mut self, ids: &[Uuid], zone: &TimeZone) -> anyhow::Result<Vec<(Thing, Says)>> {
        let ids = self.theirs(ids.to_vec()).await?;
        let mut found: BTreeMap<Uuid, Vec<(&Table, Row)>> = BTreeMap::new();
        for (table, id, mut row) in rows(&mut self.connection, &self.tables, &ids).await? {
            if self.others.contains(&id) && KNOWN.contains(&&*table.name) {
                row.retain(|column, _| ["id", "kind", "name"].contains(&column.as_str()));
            }
            found.entry(id).or_default().push((table, row));
        }
        let links = links(&mut self.connection, &ids).await?;
        let mentioned: HashSet<Uuid> =
            found.values().flatten().flat_map(|(table, row)| refers_to(table, row)).collect();
        let mentioned: Vec<Uuid> = mentioned.into_iter().collect();
        let names = names(&mut self.connection, &self.tables, &mentioned).await?;
        let one = |(id, rows): (Uuid, Vec<_>)| thing(id, &rows, links.get(&id), &names, zone);
        Ok(found.into_iter().filter_map(one).collect())
    }

    /// Looks through several tables at once, with the ids as `$1`.
    async fn look(&mut self, queries: Vec<String>, ids: &[Uuid]) -> anyhow::Result<Vec<Uuid>> {
        if queries.is_empty() {
            return Ok(Vec::new());
        }
        let query = sqlx::query_scalar(AssertSqlSafe(queries.join(" union "))).bind(ids);
        Ok(query.fetch_all(&mut *self.connection).await?)
    }
}

/// See the module above.
pub struct HomeSource {
    home: Home,
    private_homes: PrivateHomes,
    across: Arc<dyn Across>,
    /// Kinds of entities that other sources tell about.
    told: Vec<&'static str>,
}

/// Columns that say when something was put into the computer. It says little about the thing itself.
pub(crate) const PAPERWORK: [&str; 7] =
    ["created_at", "updated_at", "added_by", "added_at", "changed_at", "version", "attributes"];

/// What columns with a name in them are usually called.
const NAMES: [&str; 8] = ["name", "title", "label", "what", "item", "task", "subject", "text"];

/// What columns are usually called that say when something is, the best first.
const TIMES: [&str; 8] = ["starts", "at", "due", "day", "date", "written", "when", "until"];

/// How many things are read in one go.
const AT_ONCE: usize = 500;

pub(crate) struct Table {
    pub name: String,
    /// What to read it from, for SQL.
    pub from: String,
    pub columns: Vec<Column>,
}

pub(crate) struct Column {
    pub name: String,
    pub kind: String,
    /// The table whose id is in it.
    refers_to: Option<String>,
    pub left_out: bool,
}

impl Column {
    /// Whether it says to which other thing a row belongs.
    fn names_another(&self) -> bool {
        self.refers_to.is_some() && self.name != "id" && self.kind == "uuid" && !self.left_out
    }

    /// The other thing that a row has in this column.
    fn other(&self, row: &Row) -> Option<Uuid> {
        self.names_another().then(|| row.get(&self.name)?.as_str()?.parse().ok()).flatten()
    }
}

impl Table {
    fn column(&self, name: &str) -> Option<&Column> {
        self.columns.iter().find(|column| column.name == name)
    }

    /// Whether a row says more about the entity with the same id.
    fn has_details(&self) -> bool {
        self.column("id").is_some_and(|id| id.refers_to.as_deref() == Some("entities"))
    }

    /// Whether every row has an id, and not only a place in a list that some program keeps for itself.
    pub fn has_things(&self) -> bool {
        self.column("id").is_some_and(|id| id.kind == "uuid") && !self.columns.iter().all(|column| column.left_out)
    }

    /// Whether a row is no thing and only says that others belong together, such as a project and a file.
    fn connects(&self) -> bool {
        self.column("id").is_none() && self.ids().count() > 1
    }

    /// The columns with ids in them.
    fn ids(&self) -> impl Iterator<Item = &Column> + Clone {
        self.columns.iter().filter(|column| column.kind == "uuid" && !column.left_out)
    }
}

/// One row of a table, by column.
type Row = serde_json::Map<String, Value>;

/// Quotes a name for SQL. The AI may call a table anything.
pub(crate) fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

pub(crate) fn as_text(name: &str) -> String {
    format!("'{}'", name.replace('\'', "''"))
}

impl HomeSource {
    pub const NAME: &str = "home";

    pub fn new(home: Home, private_homes: PrivateHomes, across: Arc<dyn Across>, told: Vec<&'static str>) -> Self {
        Self { home, private_homes, across, told }
    }

    /// `None` for somebody who keeps nothing yet.
    async fn open(&self, audience: Audience) -> anyhow::Result<Option<Seen>> {
        let home = match audience {
            Audience::Home => self.home.clone(),
            Audience::Own(id) => match self.private_homes.open_if_there(id).await? {
                Some(private) => private.home,
                None => return Ok(None),
            },
        };
        Seen::open(&home).await.map(Some)
    }

    async fn zone(&self) -> anyhow::Result<TimeZone> {
        let zone = self.home.time_zone().await?;
        Ok(zone.and_then(|zone| TimeZone::get(&zone).ok()).unwrap_or(TimeZone::UTC))
    }

    async fn all(&self, audience: Audience) -> anyhow::Result<Vec<(Uuid, u64)>> {
        let zone = self.zone().await?;
        let Some(mut seen) = self.open(audience).await? else { return Ok(Vec::new()) };
        let ids: Vec<String> = seen
            .tables
            .iter()
            .filter(|table| table.has_things() && !table.has_details())
            .map(|table| format!("select id from {}", table.from))
            .collect();
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        // The ids of this hub count up with time.
        let query =
            format!("select id from ({}) all_of_them (id) where id is not null order by id desc", ids.join(" union "));
        let ids: Vec<Uuid> = sqlx::query_scalar(AssertSqlSafe(query)).fetch_all(&mut *seen.connection).await?;
        let mut all = Vec::with_capacity(ids.len());
        for some in ids.chunks(AT_ONCE) {
            let things = self.things(&mut seen, some, &zone).await?;
            all.extend(things.iter().map(|thing| (thing.key.id, thing.version)));
        }
        Ok(all)
    }

    /// Without what other sources tell about.
    async fn things(&self, seen: &mut Seen, ids: &[Uuid], zone: &TimeZone) -> anyhow::Result<Vec<Thing>> {
        let mut things = seen.things(ids, zone).await?;
        things.retain(|thing| !self.told.contains(&&*thing.kind));
        Ok(things)
    }
}

impl Source for HomeSource {
    fn name(&self) -> &'static str {
        Self::NAME
    }

    fn list(&self, audience: Audience) -> BoxFuture<'_, anyhow::Result<Vec<(Uuid, u64)>>> {
        Box::pin(self.all(audience))
    }

    fn read<'a>(&'a self, audience: Audience, ids: &'a [Uuid]) -> BoxFuture<'a, anyhow::Result<Vec<Thing>>> {
        Box::pin(async move {
            let zone = self.zone().await?;
            let Some(mut seen) = self.open(audience).await? else { return Ok(Vec::new()) };
            self.things(&mut seen, ids, &zone).await
        })
    }

    fn read_out(&self, audience: Audience, id: Uuid) -> BoxFuture<'_, anyhow::Result<Option<Thing>>> {
        Box::pin(async move {
            let zone = self.zone().await?;
            let Some(mut seen) = self.open(audience).await? else { return Ok(None) };
            let mut read = seen.read(&[id], &zone).await?;
            read.retain(|(thing, _)| !self.told.contains(&&*thing.kind));
            let read = read.pop();
            Ok(read.map(|(thing, says)| Thing { parts: says.into_parts(), ..thing }))
        })
    }

    fn still_there<'a>(&'a self, audience: Audience, ids: &'a [Uuid]) -> BoxFuture<'a, anyhow::Result<Vec<Uuid>>> {
        Box::pin(async move {
            let Some(mut seen) = self.open(audience).await? else { return Ok(Vec::new()) };
            let there = seen.tables.iter().filter(|table| table.has_things() && !table.has_details());
            // What another source tells about is not here, even if it has an entity to be linked with.
            let there = there.map(|table| {
                let kind = if table.name == "entities" { "kind".into() } else { as_text(&table.name) };
                format!("select id from {} where id = any($1) and {kind} <> all($2)", table.from)
            });
            let there: Vec<String> = there.collect();
            if there.is_empty() {
                return Ok(Vec::new());
            }
            let there = sqlx::query_scalar(AssertSqlSafe(there.join(" union "))).bind(ids).bind(&self.told);
            let there: Vec<Uuid> = there.fetch_all(&mut *seen.connection).await?;
            seen.theirs(there).await
        })
    }

    fn send_mark(&self, audience: Audience, mark: Uuid) -> BoxFuture<'_, anyhow::Result<bool>> {
        Box::pin(async move {
            let home = match audience {
                Audience::Home => Some(self.home.clone()),
                Audience::Own(id) => self.private_homes.if_open(id).map(|private| private.home),
            };
            let Some(home) = home else { return Ok(false) };
            home.send_mark(mark).await?;
            Ok(true)
        })
    }

    fn mention<'a>(&'a self, audience: Audience, ids: &'a [Uuid]) -> BoxFuture<'a, anyhow::Result<Vec<Uuid>>> {
        Box::pin(async move {
            let Some(mut seen) = self.open(audience).await? else { return Ok(Vec::new()) };
            let mut mention = Vec::new();
            for table in seen.tables.iter().filter(|table| table.has_things()) {
                for column in table.columns.iter().filter(|column| column.names_another()) {
                    let (table, column) = (&table.from, quoted(&column.name));
                    mention.push(format!("select id from {table} where {column} = any($1)"));
                }
            }
            if has_links(&mut seen.connection).await? {
                mention.push("select from_id from links where to_id = any($1)".into());
                mention.push("select to_id from links where from_id = any($1)".into());
            }
            seen.look(mention, ids).await
        })
    }

    fn connected(&self, audience: Audience, id: Uuid) -> BoxFuture<'_, anyhow::Result<Vec<Uuid>>> {
        Box::pin(async move {
            let Some(mut seen) = self.open(audience).await? else { return Ok(Vec::new()) };
            let mut connected = Vec::new();
            for table in seen.tables.iter().filter(|table| table.connects()) {
                for (from, to) in table.ids().flat_map(|from| table.ids().map(move |to| (from, to))) {
                    if from.name != to.name {
                        let (table, from, to) = (&table.from, quoted(&from.name), quoted(&to.name));
                        connected.push(format!("select {to} from {table} where {from} = any($1) and {to} is not null"));
                    }
                }
            }
            if has_links(&mut seen.connection).await? {
                connected.push("select from_id from links where to_id = any($1)".into());
                connected.push("select to_id from links where from_id = any($1)".into());
            }
            seen.look(connected, &[id]).await
        })
    }

    fn inside<'a>(&'a self, audience: Audience, ids: &'a [Uuid]) -> BoxFuture<'a, anyhow::Result<Vec<Uuid>>> {
        self.across.belong_to(audience, ids)
    }

    fn look_for<'a>(
        &'a self,
        audience: Audience,
        text: &'a str,
        only: &'a Only,
    ) -> BoxFuture<'a, anyhow::Result<Vec<(Uuid, f32)>>> {
        Box::pin(async move {
            let named = self.across.named(&only.reach, text).await?;
            if named.is_empty() {
                return Ok(Vec::new());
            }
            // They fit as well as anything that has the name in it.
            Ok(self.still_there(audience, &named).await?.into_iter().map(|id| (id, 1.0)).collect())
        })
    }
}

fn thing(
    id: Uuid,
    rows: &[(&Table, Row)],
    links: Option<&Links>,
    names: &HashMap<Uuid, String>,
    zone: &TimeZone,
) -> Option<(Thing, Says)> {
    let entity = rows.iter().find(|(table, _)| table.name == "entities");
    let details = rows.iter().filter(|(table, _)| table.name != "entities");
    let (kind, title) = match entity {
        Some((_, row)) => (text(row, "kind"), text(row, "name")),
        None => {
            // Details without an entity are what is left of something.
            let (table, row) = rows.iter().find(|(table, _)| !table.has_details())?;
            (table.name.clone(), title(table, row)?)
        }
    };
    let mut within: Vec<String> = Vec::new();
    let mut says = Says::default();
    let mut at = None;
    for (table, row) in details {
        for name in refers_to(table, row).filter_map(|id| names.get(&id)) {
            if !within.contains(name) && *name != title {
                within.push(name.clone());
            }
        }
        if !table.has_details() {
            within.push(table.name.replace('_', " "));
        }
        at = at.or_else(|| when(row, zone));
        for column in table.columns.iter().filter(|column| !column.name.ends_with("time_zone")) {
            let value = row.get(&column.name);
            let is_title = entity.is_none() && value.and_then(Value::as_str) == Some(&title);
            if PAPERWORK.contains(&column.name.as_str()) || is_title {
                continue;
            }
            match column.other(row).and_then(|id| names.get(&id)) {
                // Who won, and not only that somebody has to do with it.
                Some(name) => says.name(&column.name, name),
                None => says.write(&column.name, value),
            }
        }
    }
    if let Some((_, row)) = entity {
        says.write("", row.get("attributes"));
    }
    let mut with: BTreeSet<Uuid> = rows.iter().flat_map(|(table, row)| refers_to(table, row)).collect();
    if let Some(links) = links {
        says.0.extend(links.lines.iter().map(|link| (String::new(), link.clone())));
        with.extend(&links.others);
    }
    let thing = Thing {
        key: Key::new(HomeSource::NAME, id),
        version: 0,
        kind: kind.into(),
        title,
        within: within.join(", "),
        parts: Vec::new(),
        at,
        labels: Vec::new(),
        with: with.into_iter().collect(),
    };
    Some((thing, says))
}

/// Whether there is the table that connects any two entities.
async fn has_links(connection: &mut PgConnection) -> sqlx::Result<bool> {
    sqlx::query_scalar(
        "select count(*) = 3 from pg_attribute where attrelid = to_regclass('public.links')
             and attname in ('from_id', 'to_id', 'relation') and not attisdropped",
    )
    .fetch_one(connection)
    .await
}

/// How the database looks right now. The AI can change it at any time.
async fn tables(connection: &mut PgConnection, all: &AllTables) -> sqlx::Result<Vec<Table>> {
    let columns: Vec<(String, String, String, Option<String>)> = sqlx::query_as(
        "select c.relname::text, a.attname::text, format_type(a.atttypid, null),
                (select k.confrelid::regclass::text from pg_constraint k
                 where k.conrelid = c.oid and k.contype = 'f' and k.conkey = array[a.attnum] limit 1)
         from pg_class c join pg_attribute a on a.attrelid = c.oid
         where c.relnamespace = 'public'::regnamespace and c.relkind in ('r', 'p') and not c.relispartition
             and a.attnum > 0 and not a.attisdropped and has_table_privilege(c.oid, 'select')
         order by c.relname <> 'entities', c.relname, a.attnum",
    )
    .fetch_all(connection)
    .await?;
    let mut tables: Vec<Table> = Vec::new();
    for (table, name, kind, refers_to) in columns {
        let refers_to = refers_to.map(|name| name.trim_matches('"').to_owned());
        let column = Column { left_out: all.is_for_the_hub(&name), name, kind, refers_to };
        match tables.last_mut() {
            Some(last) if last.name == table => last.columns.push(column),
            _ => tables.push(Table { from: all.from(&table), name: table, columns: vec![column] }),
        }
    }
    // Links have ids too, but what they say belongs to the things at their ends.
    tables.retain(|table| table.name != "links" || table.column("from_id").is_none());
    Ok(tables)
}

async fn rows<'a>(
    connection: &mut PgConnection,
    tables: &'a [Table],
    ids: &[Uuid],
) -> sqlx::Result<Vec<(&'a Table, Uuid, Row)>> {
    let parts: Vec<String> = tables
        .iter()
        .enumerate()
        .filter(|(_, table)| table.has_things())
        .map(|(n, table)| {
            let left_out: Vec<String> =
                table.columns.iter().filter(|column| column.left_out).map(|column| as_text(&column.name)).collect();
            format!(
                "select {n}, t.id, to_jsonb(t) - array[{}]::text[] from {} t where t.id = any($1)",
                left_out.join(", "),
                table.from
            )
        })
        .collect();
    if parts.is_empty() || ids.is_empty() {
        return Ok(Vec::new());
    }
    let found: Vec<(i32, Uuid, sqlx::types::Json<Row>)> =
        sqlx::query_as(AssertSqlSafe(parts.join(" union all "))).bind(ids).fetch_all(connection).await?;
    Ok(found.into_iter().map(|(n, id, row)| (&tables[n as usize], id, row.0)).collect())
}

/// What stands in the table of links about something, in words, and what is at the other ends.
#[derive(Default)]
struct Links {
    lines: Vec<String>,
    others: Vec<Uuid>,
}

async fn links(connection: &mut PgConnection, ids: &[Uuid]) -> sqlx::Result<HashMap<Uuid, Links>> {
    if !has_links(connection).await? {
        return Ok(HashMap::new());
    }
    let found: Vec<(Uuid, Uuid, String, String, String)> = sqlx::query_as(
        "select l.from_id, l.to_id, f.name, l.relation, t.name
         from links l join entities f on f.id = l.from_id join entities t on t.id = l.to_id
         where l.from_id = any($1) or l.to_id = any($1) order by l.relation, f.name, t.name",
    )
    .bind(ids)
    .fetch_all(connection)
    .await?;
    let mut links: HashMap<Uuid, Links> = HashMap::new();
    for (from, to, from_name, relation, to_name) in found {
        // A thing that everything is about would otherwise be found with every word.
        const MOST: usize = 30;
        // Whoever has to do with more than this is found from the other end.
        const MOST_OTHERS: usize = 500;
        for (id, other, line) in [
            (from, to, format!("{} {to_name}", relation.replace('_', " "))),
            (to, from, format!("{from_name} {} {to_name}", relation.replace('_', " "))),
        ] {
            let links = links.entry(id).or_default();
            if links.lines.len() < MOST {
                links.lines.push(line);
            }
            if links.others.len() < MOST_OTHERS {
                links.others.push(other);
            }
        }
    }
    Ok(links)
}

/// The ids of other things that a row has in its columns.
fn refers_to<'a>(table: &'a Table, row: &'a Row) -> impl Iterator<Item = Uuid> + 'a {
    table.columns.iter().filter_map(|column| column.other(row))
}

async fn names(connection: &mut PgConnection, tables: &[Table], ids: &[Uuid]) -> sqlx::Result<HashMap<Uuid, String>> {
    let found = rows(connection, tables, ids).await?;
    let named = found.into_iter().filter_map(|(table, id, row)| {
        let name = if table.name == "entities" { text(&row, "name") } else { title(table, &row)? };
        (!name.is_empty()).then_some((id, name, table.name == "entities"))
    });
    let mut names = HashMap::new();
    for (id, name, is_entity) in named {
        // Details may have a name of their own, but the entity has the one that people see.
        if is_entity || !names.contains_key(&id) {
            names.insert(id, name);
        }
    }
    Ok(names)
}

fn text(row: &Row, column: &str) -> String {
    row.get(column).and_then(Value::as_str).unwrap_or_default().trim().to_owned()
}

/// What people would call a row that is no entity.
fn title(table: &Table, row: &Row) -> Option<String> {
    let usual = NAMES.iter().map(|name| text(row, name));
    let is_text = |column: &&Column| column.kind == "text" || column.kind == "character varying";
    let any = table.columns.iter().filter(is_text).map(|column| text(row, &column.name));
    let title = usual.chain(any).find(|name| !name.is_empty())?;
    // The first line of something long is enough.
    let line = title.lines().next().unwrap_or_default();
    Some(line[..line.floor_char_boundary(200)].to_owned())
}

/// When something is that a row is about.
fn when(row: &Row, home: &TimeZone) -> Option<Timestamp> {
    let zone = row.get("time_zone").and_then(Value::as_str).and_then(|zone| TimeZone::get(zone).ok());
    let time = TIMES.iter().find_map(|name| row.get(*name)?.as_str());
    let time = time?;
    if let Ok(at) = time.parse() {
        return Some(at);
    }
    let time: DateTime = time.parse().ok()?;
    Some(time.to_zoned_datetime(zone.unwrap_or_else(|| home.clone())).ok()?.timestamp())
}

/// What the database says about something: what each piece is called, if it has a name, and what it says.
#[derive(Default)]
struct Says(Vec<(String, String)>);

impl Says {
    /// Writes down what another thing has to do with this one, such as who won a game.
    fn name(&mut self, column: &str, other: &str) {
        self.0.push((column.trim_end_matches("_id").replace('_', " "), other.to_owned()));
    }

    /// Writes down what is in a column, if it says anything to people.
    fn write(&mut self, name: &str, value: Option<&Value>) {
        let name = name.replace('_', " ");
        let mut say = |value: &str| self.0.push((name.clone(), value.to_owned()));
        match value {
            Some(Value::String(text)) if text.trim().is_empty() || text.parse::<Uuid>().is_ok() => {}
            Some(Value::String(text)) => match text.parse::<DateTime>() {
                Ok(time) if text.contains('T') => say(&time.strftime("%Y-%m-%d %H:%M").to_string()),
                _ => say(text.trim()),
            },
            Some(Value::Number(number)) => say(&number.to_string()),
            Some(Value::Bool(is_so)) => say(if *is_so { "yes" } else { "no" }),
            Some(Value::Array(all)) => all.iter().for_each(|value| self.write(&name, Some(value))),
            // One of several, such as the phone number at work.
            Some(Value::Object(one)) if one.len() == 2 && one.contains_key("label") && one.contains_key("value") => {
                let label = one["label"].as_str().filter(|label| !label.trim().is_empty());
                self.write(label.unwrap_or(&name), one.get("value"));
            }
            Some(Value::Object(all)) => all.iter().for_each(|(name, value)| self.write(name, Some(value))),
            Some(Value::Null) | None => {}
        }
    }

    /// All of it in one text, for the search and the AI.
    fn together(&self) -> String {
        let line = |(name, value): &(String, String)| match name.as_str() {
            "" => value.clone(),
            name if value.len() > 80 => format!("{name}:\n{value}"),
            name => format!("{name}: {value}"),
        };
        self.0.iter().map(line).collect::<Vec<_>>().join("\n").trim().to_owned()
    }

    fn into_parts(self) -> Vec<Part> {
        let part =
            |(name, text): (String, String)| Part { name: (!name.is_empty()).then_some(name), ..Part::from(text) };
        self.0.into_iter().map(part).collect()
    }
}
