//! A table as somebody sees it: once, with the rows of every audience that they belong to, and with who can see each.
//!
//! Each audience is asked with a login of its own, which meets only its rows. It says how they compare, one of them puts all
//! in one order, the way PostgreSQL does it, and then each hands over only the rows that are looked at.
//!
//! A thing can have a row in several of them, such as a child who has an allergy that everyone at home knows about and a
//! personal number that only the parents do. That is one row here too, see [`Shared`].

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use futures::future::try_join_all;
use hub_home::{Asking, Home, SOMEONE, is_nobodys};
use hub_protocol::{
    Audience,
    tables::{MOST_TABLE_ROWS, TABLE_ROWS, TableCard, TableCell, TableColumn, TableRow, TableRows, TableView},
};
use sqlx::{AssertSqlSafe, Connection, Postgres, QueryBuilder, Transaction};
use uuid::Uuid;

use crate::{
    Cells, Result, Rows, TableError, Things, connect, only, read,
    shape::{self, Order, Shape, quoted},
};

const ENTITIES: &str = "entities";

/// Whoever may be asked, and what they have, the most people first.
type Homes = [(Audience, Home)];

impl Things {
    /// The tables that somebody could look for, those of the hub last.
    pub async fn tables(&self, me: Asking) -> Result<Vec<TableCard>> {
        tables(&self.widest_first(me).await?).await
    }

    /// The rows of one table that somebody wants to see. `zone` is where they are.
    pub async fn table(&self, me: Asking, name: &str, view: &TableView, zone: &str) -> Result<TableRows> {
        table(&self.widest_first(me).await?, name, view, zone).await
    }

    async fn widest_first(&self, me: Asking) -> Result<Vec<(Audience, Home)>> {
        let mut homes = self.homes(me).await?;
        homes.reverse();
        Ok(homes)
    }
}

/// Those in a table of the hub who are in the rooms of several audiences, because everyone knows them, or because they only
/// stand in there for one whom others have added.
fn in_several_places(table: &str) -> Option<String> {
    match table {
        ENTITIES => Some("select id from entities where kind in ('person', 'organization', 'assistant')".into()),
        _ => SOMEONE.contains(&table).then(|| format!("select id from {table}")),
    }
}

pub async fn tables(homes: &Homes) -> Result<Vec<TableCard>> {
    let lists = homes.iter().map(async |(_, home)| {
        let mut connection = connect(home, "UTC").await?;
        let cards = shape::cards(&mut connection, home).await?;
        // Whoever is known in several places is only counted once.
        let known = [ENTITIES]
            .iter()
            .chain(&SOMEONE)
            .filter_map(|table| Some(format!("select '{table}' as tab, id from ({}) k", in_several_places(table)?)));
        let known = known.collect::<Vec<_>>().join(" union all ");
        let known: Vec<(String, Uuid)> = sqlx::query_as(AssertSqlSafe(known)).fetch_all(&mut *connection).await?;
        Ok::<_, TableError>((cards, known))
    });
    let mut all: Vec<TableCard> = Vec::new();
    let mut everybody = HashSet::new();
    for ((of, _), (cards, known)) in homes.iter().zip(try_join_all(lists).await?) {
        let twice: Vec<String> =
            known.into_iter().filter(|one| !everybody.insert(one.clone())).map(|(table, _)| table).collect();
        for mut card in cards {
            let is_nobodys = is_nobodys(&card.name);
            if is_nobodys && all.iter().any(|known| known.name == card.name) {
                continue;
            }
            let twice = twice.iter().filter(|table| **table == card.name).count();
            card.rows = card.rows.saturating_sub(twice as u64);
            // Everybody has the tables of the hub, so an empty one says nothing about who uses it.
            if !is_nobodys && (!card.is_from_hub || card.rows > 0) {
                card.seen_by.push(*of);
            }
            match all.iter_mut().find(|known| known.name == card.name) {
                Some(known) => {
                    known.rows += card.rows;
                    known.seen_by.extend(card.seen_by);
                    if known.about.is_empty() {
                        known.about = card.about;
                    }
                }
                None => all.push(card),
            }
        }
    }
    all.sort_by_key(|card| (card.is_from_hub, card.title.to_lowercase()));
    Ok(all)
}

pub async fn table(homes: &Homes, name: &str, view: &TableView, zone: &str) -> Result<TableRows> {
    // Whoever looks at that sees the same rows.
    let homes = if is_nobodys(name) { &homes[..homes.len().min(1)] } else { homes };
    let found = homes.iter().map(async |(of, home)| {
        let mut connection = connect(home, zone).await?;
        match shape::of(&mut connection, home, name).await {
            Ok(shape) => Ok(Some((*of, connection, shape))),
            Err(TableError::NotFound) => Ok(None),
            Err(error) => Err(error),
        }
    });
    let mut found: Vec<_> = try_join_all(found).await?.into_iter().flatten().collect();
    let mut parts = Vec::new();
    for (of, connection, shape) in &mut found {
        // What a row is compared with has to be the same when it is read.
        let tx = connection.begin_with("begin isolation level repeatable read read only").await?;
        parts.push(Part { of: *of, tx, shape, count: 0 });
    }
    let columns = in_one(&parts);
    let first = parts.first().ok_or(TableError::NotFound)?.shape;
    let (is_from_hub, is_about_things) = (first.card.is_from_hub, first.has_things());
    let can_change = !is_from_hub && parts.iter().any(|part| part.shape.is_table);
    let can_add_columns = can_change || first.details.is_some();
    let wanted = Wanted { shared: Shared::among(&mut parts, view).await?, view };
    for part in &mut parts {
        part.count = part.counted(&wanted).await?;
    }
    let own = |(part, twice): (&Part, &u64)| (part.of, part.shape.card.rows.saturating_sub(*twice));
    let own: Vec<(Audience, u64)> = parts.iter().zip(&wanted.shared.twice).map(own).collect();
    let about = parts.iter().map(|part| &part.shape.card.about).find(|about| !about.is_empty());
    let card = TableCard {
        seen_by: match is_nobodys(name) {
            true => Vec::new(),
            false => own.iter().filter(|(_, rows)| !is_from_hub || *rows > 0).map(|(of, _)| *of).collect(),
        },
        about: about.cloned().unwrap_or_default(),
        rows: own.iter().map(|(_, rows)| rows).sum(),
        ..first.card.clone()
    };
    let count = parts.iter().map(|part| part.count).sum::<u64>() + wanted.shared.wanted().count() as u64;
    let place = place(&mut parts, &wanted).await?;
    let rows = rows(&mut parts, &columns, &wanted, &place).await?;
    let columns = columns.into_iter().map(|column| column.shown).collect();
    let of = parts.iter().map(|part| part.of).collect();
    Ok(TableRows { card, columns, rows, count, can_change, can_add_columns, is_about_things, of })
}

/// The table as one audience sees it.
struct Part<'a> {
    of: Audience,
    tx: Transaction<'a, Postgres>,
    shape: &'a Shape,
    /// How many rows are looked for, without those that are shared.
    count: u64,
}

impl Part<'_> {
    async fn counted(&mut self, wanted: &Wanted<'_>) -> Result<u64> {
        if wanted.is_everything() {
            return Ok(self.shape.card.rows);
        }
        let mut query = QueryBuilder::new(format!("select count(*) from {}", self.shape.rows()));
        wanted.only(&mut query, self.shape);
        Ok(query.build_query_scalar::<i64>().fetch_one(&mut *self.tx).await? as u64)
    }

    /// What the first rows are compared by, in their order.
    async fn compared(&mut self, wanted: &Wanted<'_>, most: i64) -> Result<Vec<Option<String>>> {
        let (order, shape) = (&wanted.shared.order, self.shape);
        let mut query = QueryBuilder::new(format!("select ({})::text from {}", order.key(shape), shape.rows()));
        wanted.only(&mut query, shape);
        query.push(format!(" order by {} limit ", order.written(shape))).push_bind(most);
        Ok(query.build_query_scalar().fetch_all(&mut *self.tx).await?)
    }
}

/// Which rows somebody looks for.
struct Wanted<'a> {
    shared: Shared,
    view: &'a TableView,
}

impl Wanted<'_> {
    fn is_everything(&self) -> bool {
        self.view.find.trim().is_empty() && self.shared.things.is_empty()
    }

    /// The condition for those that only one audience has.
    fn only(&self, query: &mut QueryBuilder<Postgres>, shape: &Shape) {
        query.push(" where true");
        if !self.view.find.trim().is_empty() {
            only(query, shape, self.view.find.trim());
        }
        if !self.shared.things.is_empty() {
            let ids: Vec<Uuid> = self.shared.things.iter().map(|thing| thing.id).collect();
            query.push(" and t.id <> all(").push_bind(ids).push(")");
        }
    }
}

/// The things that several audiences say something about, and the order of all rows.
struct Shared {
    things: Vec<Thing>,
    /// How many rows each part has for something that is from another one.
    twice: Vec<u64>,
    order: Order,
}

struct Thing {
    id: Uuid,
    /// The part that it is from. The others only say more about it.
    home: usize,
    /// What its row is compared by.
    key: Option<String>,
    /// Whether it is among those that somebody looks for.
    is_wanted: bool,
}

impl Shared {
    async fn among(parts: &mut [Part<'_>], view: &TableView) -> Result<Self> {
        let shapes: Vec<&Shape> = parts.iter().map(|part| part.shape).collect();
        let mut shared = Self { things: Vec::new(), twice: vec![0; parts.len()], order: Order::of(&shapes, view) };
        if parts.len() < 2 || !shapes[0].has_things() && in_several_places(&shapes[0].card.name).is_none() {
            return Ok(shared);
        }
        // Somebody can stand in for one who is somewhere else, and what somebody has added to a thing is where they keep it.
        // Anything else in a table of the hub is there for one audience only.
        let mut ids = BTreeSet::new();
        for part in &mut parts[1..] {
            let card = &part.shape.card;
            let details = part.shape.details.as_ref().filter(|details| details.is_there).map(|details| &details.table);
            let own = (!card.is_from_hub).then_some(&card.name);
            let own = details.into_iter().chain(own).map(|table| format!("select id from {}", quoted(table)));
            let from: Vec<String> = own.chain(in_several_places(&card.name)).collect();
            if !from.is_empty() {
                let query = sqlx::query_scalar::<_, Uuid>(AssertSqlSafe(from.join(" union ")));
                ids.extend(query.fetch_all(&mut *part.tx).await?);
            }
        }
        if ids.is_empty() {
            return Ok(shared);
        }
        let ids: Vec<Uuid> = ids.into_iter().collect();
        let mut known: BTreeMap<Uuid, Vec<(usize, Said)>> = BTreeMap::new();
        for (number, part) in parts.iter_mut().enumerate() {
            let mut query = QueryBuilder::new(format!(
                "select s.id, t.id is not null, ({})::text, true",
                shared.order.key(part.shape)
            ));
            if !view.find.trim().is_empty() {
                only(&mut query, part.shape, view.find.trim());
            }
            query.push(" from ");
            part.shape.rows_about(&mut query, &ids);
            for (id, is_here, key, is_wanted) in
                query.build_query_as::<(Uuid, bool, Option<String>, bool)>().fetch_all(&mut *part.tx).await?
            {
                known.entry(id).or_default().push((number, Said { is_here, key, is_wanted }));
            }
        }
        for (id, said) in known.into_iter().filter(|(_, said)| said.len() > 1) {
            let here = || said.iter().filter(|(_, said)| said.is_here);
            // What was noted about something that nobody can see any more is no row.
            let Some((home, _)) = here().next() else { continue };
            here().skip(1).for_each(|(number, _)| shared.twice[*number] += 1);
            shared.things.push(Thing {
                id,
                home: *home,
                is_wanted: said.iter().any(|(_, said)| said.is_wanted),
                key: said.iter().find_map(|(_, said)| said.key.clone()),
            });
        }
        Ok(shared)
    }

    fn wanted(&self) -> impl Iterator<Item = (usize, &Thing)> {
        self.things.iter().enumerate().filter(|(_, thing)| thing.is_wanted)
    }
}

/// What one audience says about a thing.
struct Said {
    /// Whether it has a row in the table itself.
    is_here: bool,
    key: Option<String>,
    is_wanted: bool,
}

/// A column with where it is among those that each part shows.
struct Joined {
    shown: TableColumn,
    at: Vec<Option<usize>>,
}

/// The columns of all parts, each name once.
fn in_one(parts: &[Part]) -> Vec<Joined> {
    let mut all: Vec<Joined> = Vec::new();
    for (number, part) in parts.iter().enumerate() {
        for (at, column) in part.shape.columns.iter().filter(|column| column.is_shown()).enumerate() {
            let known = all.iter().position(|known| known.shown.name == column.shown.name).unwrap_or_else(|| {
                all.push(Joined { shown: column.shown.clone(), at: vec![None; parts.len()] });
                all.len() - 1
            });
            all[known].at[number] = Some(at);
        }
    }
    for column in all.iter_mut().filter(|column| column.at.contains(&None)) {
        let has_it = column.at.iter().zip(parts).filter(|(at, _)| at.is_some());
        column.shown.only = has_it.map(|(_, part)| part.of).collect();
    }
    all
}

/// Where the rows of a page are, in their order: the part, and the place there. Those that are [`Shared`] are behind the last
/// part.
async fn place(parts: &mut [Part<'_>], wanted: &Wanted<'_>) -> Result<Vec<(usize, usize)>> {
    let Wanted { shared, view } = wanted;
    let most = view.most.unwrap_or(TABLE_ROWS).min(MOST_TABLE_ROWS) as i64;
    let from = view.from.min(i64::MAX as u64 - MOST_TABLE_ROWS) as i64;
    let there: Vec<usize> = (0..parts.len()).filter(|at| parts[*at].count > 0).collect();
    if shared.wanted().next().is_none() && there.len() < 2 {
        let Some(one) = there.first() else { return Ok(Vec::new()) };
        let end = parts[*one].count.min((from + most) as u64) as usize;
        return Ok((from as usize..end).map(|at| (*one, at)).collect());
    }
    let (mut of, mut at, mut keys) = (Vec::new(), Vec::new(), Vec::new());
    for part in there {
        let compared = parts[part].compared(wanted, from + most).await?;
        of.extend(vec![part as i32; compared.len()]);
        at.extend(0..compared.len() as i64);
        keys.extend(compared);
    }
    for (number, thing) in shared.wanted() {
        of.push(parts.len() as i32);
        at.push(number as i64);
        keys.push(thing.key.clone());
    }
    let order = &shared.order;
    let kinds: Vec<&str> = parts.iter().filter_map(|part| order.kind(part.shape)).collect();
    // The same name can stand for a number in one table and for words in another.
    let kind = kinds.first().filter(|first| kinds.iter().all(|kind| kind == *first)).copied().unwrap_or("text");
    // A type that the table brings is only known where the table has the column.
    let judge = parts.iter().position(|part| order.kind(part.shape).is_some()).unwrap_or(0);
    let sorted = format!(
        "select part, at from unnest($1::int4[], $2::int8[], $3::text[]) as k(part, at, key)
         order by key::{kind} {}, part, at offset $4 limit $5",
        order.way()
    );
    let sorted =
        sqlx::query_as::<_, (i32, i64)>(AssertSqlSafe(sorted)).bind(of).bind(at).bind(keys).bind(from).bind(most);
    let sorted = sorted.fetch_all(&mut *parts[judge].tx).await?;
    Ok(sorted.into_iter().map(|(part, at)| (part as usize, at as usize)).collect())
}

/// Reads them.
async fn rows(
    parts: &mut [Part<'_>],
    columns: &[Joined],
    wanted: &Wanted<'_>,
    place: &[(usize, usize)],
) -> Result<Vec<TableRow>> {
    let in_part = |number: usize| place.iter().filter(move |(part, _)| *part == number).map(|(_, at)| *at);
    let things: Vec<Uuid> = in_part(parts.len()).map(|at| wanted.shared.things[at].id).collect();
    let mut own: HashMap<(usize, usize), (Vec<String>, Cells)> = HashMap::new();
    let mut about = Vec::new();
    for (number, Part { tx, shape, .. }) in parts.iter_mut().enumerate() {
        // They lie one behind the other there.
        if let Some((first, last)) = in_part(number).min().zip(in_part(number).max()) {
            let end =
                format!(" order by {} limit {} offset {first}", wanted.shared.order.written(shape), last - first + 1);
            let rows = read(tx, shape, Rows::All, |query| {
                wanted.only(query, shape);
                query.push(end);
                Ok(())
            });
            own.extend((first..).map(|at| (number, at)).zip(rows.await?));
        }
        about.push(match things.is_empty() {
            true => Vec::new(),
            false => read(tx, shape, Rows::About(&things), |_| Ok(())).await?,
        });
    }
    let row = |(number, at): &(usize, usize)| -> Option<TableRow> {
        if let Some(part) = parts.get(*number) {
            let (key, cells) = own.remove(&(*number, *at))?;
            let cells = columns.iter().map(|column| column.at[*number].map(|at| cells[at].clone()).unwrap_or_default());
            return Some(TableRow { of: part.of, key, cells: cells.collect() });
        }
        let thing = &wanted.shared.things[*at];
        let (of, key) = (parts[thing.home].of, vec![thing.id.to_string()]);
        // What the most people see comes first.
        let said = |column: &Joined| -> Vec<TableCell> {
            let said = about.iter().enumerate().filter_map(|(number, rows)| {
                let (_, cells) = rows.iter().find(|(id, _)| *id == key)?;
                let cell = cells[column.at[number]?].clone();
                let seen_by = Some(parts[number].of).filter(|seen_by| *seen_by != of);
                cell.is.is_some().then_some(TableCell { of: seen_by, ..cell })
            });
            said.collect()
        };
        let cells = columns.iter().map(|column| {
            let mut said = said(column).into_iter();
            let first = said.next().unwrap_or_default();
            // Every audience repeats what the hub knows about it, such as its name.
            let others = said.filter(|cell| column.shown.is_own && cell.is != first.is).collect();
            TableCell { others, ..first }
        });
        let cells = cells.collect();
        Some(TableRow { of, key, cells })
    };
    Ok(place.iter().filter_map(row).collect())
}
