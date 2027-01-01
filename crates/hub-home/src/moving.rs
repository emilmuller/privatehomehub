//! Moves things from some people to others: whole tables that the AI made, and single things with everything that belongs to
//! them. It happens in the [rooms](crate::rooms) of both, and the hub then keeps it all at once.
//!
//! What belongs to what is in the database already. Whatever would be deleted together with a thing goes along with it,
//! unless it should go [alone](Moving::alone). What only refers to something that stays is empty afterwards, and whoever
//! everyone at home knows is known everywhere. A table that the others don't have yet is made there the way it is here.
//! Either all of it arrives, or nothing changes.
//!
//! What it was before stays with nobody: whoever cannot see something any more doesn't find it among the last changes
//! either, and whoever sees it from now on doesn't learn what it said earlier.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use futures::TryStreamExt;
use hub_protocol::{Audience, activity::ACTIVITY};
use sqlx::{AssertSqlSafe, Connection, FromRow, PgConnection};
use uuid::Uuid;

use crate::{
    Circles, Home, HomeError, Result,
    activity::forget_requests,
    changes::CHANGES,
    reads::{Named, named_in},
    rooms::{Kept, keep_moved, move_alone, unless_overtaken, until_kept},
};

/// What should be with other people.
#[derive(Debug, Default)]
pub struct Moving<'a> {
    /// These go with everything in them, and are gone here afterwards. See [`own_tables`].
    pub tables: BTreeSet<String>,
    /// Rows of tables that both have: the table, one of its columns, and what stands there.
    pub rows: Vec<(&'a str, &'a str, Uuid)>,
    /// Only these rows go, and what belongs to them stays with those who know it, such as what somebody wrote for
    /// themselves about a person whom they now show to others.
    pub alone: bool,
    /// A program that works with it. The views and functions that it names go along.
    pub code: &'a str,
}

/// Whether `me` can let `to` see something instead of `now`. Only whoever added it can take it away from someone.
pub fn may_move(circles: &Circles, added_by: Option<Uuid>, me: Uuid, now: Audience, to: Audience) -> Result<()> {
    match why_stays(added_by, me).filter(|_| circles.takes_away(me, now, to)) {
        Some(why) => Err(stays(why)),
        None => Ok(()),
    }
}

/// Why `me` can't hide something from anyone who sees it now.
pub fn why_stays(added_by: Option<Uuid>, me: Uuid) -> Option<&'static str> {
    (added_by != Some(me)).then_some("Only the person who added this can hide it from others")
}

/// The tables that a program works with and that only exist for that, because the AI made them. Those that they are
/// connected with belong to them. What every database has from the hub is not among them, and neither is what somebody has added to that.
pub async fn own_tables(home: &Home, code: &str) -> Result<BTreeSet<String>> {
    let home = home.room().await?;
    let mut connection = home.connection().await?;
    let mut own = named_in(&mut connection, code).await?.tables;
    let is_own = |table: &String| !home.is_from_hub(table) && home.says_more_about(table).is_none();
    own.retain(is_own);
    let ties = ties(&mut connection).await?;
    loop {
        let before = own.len();
        for Tie { child, parent, .. } in &ties {
            if own.contains(child) || own.contains(parent) {
                own.extend([child, parent].into_iter().filter(|table| is_own(table)).cloned());
            }
        }
        if own.len() == before {
            return Ok(own);
        }
    }
}

/// Something in one table that refers to a row of another one.
#[derive(Debug, Clone, FromRow)]
pub(crate) struct Tie {
    pub(crate) child: String,
    pub(crate) parent: String,
    pub(crate) columns: Vec<String>,
    keys: Vec<String>,
    /// The row is deleted together with what it refers to.
    pub(crate) goes_along: bool,
    /// Both rows are about the same thing.
    pub(crate) is_itself: bool,
    pub(crate) can_be_empty: bool,
}

impl Tie {
    /// That the row `p` is what the row `c` refers to.
    pub(crate) fn on(&self) -> String {
        let pairs = self.columns.iter().zip(&self.keys);
        pairs.map(|(column, key)| format!("c.{} = p.{}", quoted(column), quoted(key))).collect::<Vec<_>>().join(" and ")
    }

    /// What it refers to, as one text.
    fn key(of: &str, columns: &[String]) -> String {
        let columns: Vec<String> = columns.iter().map(|column| format!("{of}.{}", quoted(column))).collect();
        format!("jsonb_build_array({})::text", columns.join(", "))
    }

    pub(crate) fn refers(&self) -> String {
        let columns = self.columns.iter().map(|column| format!("c.{} is not null", quoted(column)));
        columns.collect::<Vec<_>>().join(" and ")
    }
}

const TIES: &str = "
    select c.relname::text as child, p.relname::text as parent,
        array(select a.attname::text from unnest(k.conkey) with ordinality n (number, place)
              join pg_attribute a on a.attrelid = k.conrelid and a.attnum = n.number order by n.place) as columns,
        array(select a.attname::text from unnest(k.confkey) with ordinality n (number, place)
              join pg_attribute a on a.attrelid = k.confrelid and a.attnum = n.number order by n.place) as keys,
        k.confdeltype = 'c' as goes_along,
        exists (select from pg_constraint i where i.conrelid = k.conrelid and i.contype = 'p'
                and i.conkey <@ k.conkey and k.conkey <@ i.conkey) as is_itself,
        not exists (select from pg_attribute a
                    where a.attrelid = k.conrelid and a.attnum = any(k.conkey) and a.attnotnull) as can_be_empty
    from pg_constraint k join pg_class c on c.oid = k.conrelid join pg_class p on p.oid = k.confrelid
    where k.contype = 'f' and c.relnamespace = 'public'::regnamespace and p.relnamespace = 'public'::regnamespace
    order by k.oid";

pub(crate) async fn ties(connection: &mut PgConnection) -> Result<Vec<Tie>> {
    Ok(sqlx::query_as(TIES).fetch_all(connection).await?)
}

/// What stands where a row referred to something that stays.
struct Emptied {
    columns: Vec<String>,
    keys: Vec<String>,
}

pub(crate) fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

fn stays(why: impl Into<String>) -> HomeError {
    HomeError::Stays(why.into())
}

const UNUSUAL: &str = "This can't be moved automatically. Ask the assistant to do it";

/// Whatever goes wrong because of how something is made is a no, and everything else a mistake of ours.
pub(crate) fn in_words(error: sqlx::Error) -> HomeError {
    let code = error.as_database_error().and_then(|error| error.code()).unwrap_or_default().into_owned();
    match code.as_str() {
        // It exists already, or other rows have the same key.
        "42P07" | "42710" | "42723" | "23505" => stays(HAS_ONE),
        "2BP01" | "23503" | "23001" => stays("Something else uses the same data, so it can't be moved on its own"),
        _ if code.starts_with("42") || code.starts_with("23") || code.starts_with("0A") => {
            tracing::warn!("Something cannot be moved: {error}");
            stays(UNUSUAL)
        }
        _ => error.into(),
    }
}

const HAS_ONE: &str = "There is already data with the same name there. Ask the assistant to combine them";

pub(crate) async fn run(connection: &mut PgConnection, statement: String) -> Result<u64> {
    let done = sqlx::raw_sql(AssertSqlSafe(statement)).execute(connection).await.map_err(in_words)?;
    Ok(done.rows_affected())
}

/// Moves it from those who see it now to others.
pub async fn move_between(from: &Home, to: &Home, what: &Moving<'_>) -> Result<()> {
    if what.alone {
        return move_alone(from, to, &what.rows).await;
    }
    let (from, to) = (from.room().await?, to.room().await?);
    until_kept(|| async { Ok((unless_overtaken(move_once(&from, &to, what).await)?, ())) }).await
}

pub(crate) const BUSY: &str = "Someone is changing this right now. Try again";

/// Whether PostgreSQL has stopped this only because of what somebody else did at the same time.
pub(crate) fn is_overtaken(error: &sqlx::Error) -> bool {
    error.as_database_error().and_then(|error| error.code()).is_some_and(|code| code == "40001" || code == "40P01")
}

async fn move_once(from: &Home, to: &Home, what: &Moving<'_>) -> Result<Kept> {
    let (mut here, mut there) = (from.connection().await?, to.connection().await?);
    let mut here = here.begin_with("begin isolation level repeatable read").await?;
    let mut there = there.begin().await?;
    let (begun, begins) = (from.begins(&mut here).await?, to.begins(&mut there).await?);
    for side in [&mut *here, &mut *there] {
        // JSON shows times in the zone of the connection.
        run(side, "set local timezone = 'UTC'; set local check_function_bodies = off".into()).await?;
    }

    let ties = ties(&mut here).await?;
    choose(&mut here, what, &ties).await?;
    let emptied = cut_loose(&mut here, &mut there, what, &ties).await?;

    let mut tables: Vec<String> =
        sqlx::query_scalar("select distinct tab from pg_temp.hub_moving").fetch_all(&mut *here).await?;
    tables.extend(what.tables.iter().cloned());
    let tables = in_order(tables.into_iter().collect(), &ties)?;
    let known = tables_of(&mut there).await?;
    if what.tables.iter().any(|table| known.contains(table)) {
        return Err(stays(HAS_ONE));
    }
    let new = lacking(&tables, &known, &ties);
    let plan = plan(&mut here, &new).await?;
    let helpers = named_in(&mut here, what.code).await?.and(named_in(&mut here, &plan.words()).await?);

    let mut statements = definitions(&mut here, &mut there, &plan.types, TYPES).await?;
    statements.extend(definitions(&mut here, &mut there, &helpers.functions, FUNCTIONS).await?);
    for statement in statements.into_iter().chain(plan.tables).chain(plan.rules) {
        run(&mut there, statement).await?;
    }
    for table in tables.iter().filter(|table| !new.contains(*table)) {
        add_columns(&mut here, &mut there, table).await?;
    }
    for table in &tables {
        let says_more = to.says_more_about(table).is_some();
        carry(&mut here, &mut there, table, says_more, emptied.get(table).map_or(&[], Vec::as_slice)).await?;
    }
    let views = definitions(&mut here, &mut there, &helpers.views, VIEWS).await?;
    for statement in views.into_iter().chain(plan.triggers) {
        run(&mut there, statement).await?;
    }
    to.announce_new_tables(&mut there).await?;

    take_away(&mut here, what, &helpers, &tables).await?;
    let gone: Vec<String> = what.tables.iter().cloned().collect();
    let kept = keep_moved((from, &mut here, begun), (to, &mut there, begins), &gone).await?;
    here.rollback().await?;
    there.rollback().await?;
    Ok(kept)
}

/// Notes the rows that go along.
async fn choose(here: &mut PgConnection, what: &Moving<'_>, ties: &[Tie]) -> Result<()> {
    let list =
        "create temp table hub_moving (tab text not null, at tid not null, primary key (tab, at)) on commit drop";
    run(here, list.into()).await?;
    for table in &what.tables {
        let all = format!("insert into pg_temp.hub_moving select $1, t.ctid from public.{} t", quoted(table));
        sqlx::query(AssertSqlSafe(all)).bind(table).execute(&mut *here).await.map_err(in_words)?;
    }
    for (table, column, value) in &what.rows {
        let some = format!(
            "insert into pg_temp.hub_moving select $1, t.ctid from public.{} t where t.{} = $2 on conflict do nothing",
            quoted(table),
            quoted(column)
        );
        sqlx::query(AssertSqlSafe(some)).bind(table).bind(value).execute(&mut *here).await.map_err(in_words)?;
    }
    loop {
        let mut found = 0;
        for tie in ties {
            let (child, parent, on) = (quoted(&tie.child), quoted(&tie.parent), tie.on());
            if tie.goes_along {
                let query = format!(
                    "insert into pg_temp.hub_moving select $1, c.ctid from public.{child} c join public.{parent} p on {on}
                     join pg_temp.hub_moving m on m.tab = $2 and m.at = p.ctid on conflict do nothing"
                );
                let query = sqlx::query(AssertSqlSafe(query)).bind(&tie.child).bind(&tie.parent);
                found += query.execute(&mut *here).await.map_err(in_words)?.rows_affected();
            }
            // Somebody's shoe size can go somewhere else without them.
            if tie.is_itself && (tie.parent == ENTITIES || !WHO.contains(&tie.parent.as_str())) {
                let but = if tie.parent == ENTITIES { "where p.kind not in ('person', 'organization')" } else { "" };
                let query = format!(
                    "insert into pg_temp.hub_moving select $2, p.ctid from public.{child} c join public.{parent} p on {on}
                     join pg_temp.hub_moving m on m.tab = $1 and m.at = c.ctid {but} on conflict do nothing"
                );
                let query = sqlx::query(AssertSqlSafe(query)).bind(&tie.child).bind(&tie.parent);
                found += query.execute(&mut *here).await.map_err(in_words)?.rows_affected();
            }
        }
        if found == 0 {
            break;
        }
    }
    Ok(())
}

const ENTITIES: &str = "entities";
/// The tables that say who somebody is. Some of them only stand in there, because others have added them.
pub(crate) const WHO: [&str; 3] = [ENTITIES, "people", "organizations"];

/// Looks at everything that refers to something that stays. Everybody knows whom everyone at home knows. What can be empty
/// will be. What only connects two things ends here, as if one of them were deleted. And everything else has to stay.
async fn cut_loose(
    here: &mut PgConnection,
    there: &mut PgConnection,
    what: &Moving<'_>,
    ties: &[Tie],
) -> Result<HashMap<String, Vec<Emptied>>> {
    let known = tables_of(there).await?;
    let mut emptied: HashMap<String, Vec<Emptied>> = HashMap::new();
    loop {
        let mut has_dropped = false;
        emptied.clear();
        for tie in ties {
            let (child, parent) = (quoted(&tie.child), quoted(&tie.parent));
            let left = format!(
                "select distinct {key} from public.{child} c join pg_temp.hub_moving m on m.tab = $1 and m.at = c.ctid
                 where {refers} and not exists (select from public.{parent} p
                     join pg_temp.hub_moving o on o.tab = $2 and o.at = p.ctid where {on})",
                key = Tie::key("c", &tie.columns),
                refers = tie.refers(),
                on = tie.on(),
            );
            let mut left: Vec<String> = sqlx::query_scalar(AssertSqlSafe(left))
                .bind(&tie.child)
                .bind(&tie.parent)
                .fetch_all(&mut *here)
                .await?;
            if left.is_empty() {
                continue;
            }
            if known.contains(&tie.parent) {
                let missing = format!(
                    "select k.key from unnest($1::text[]) k (key)
                     where not exists (select from public.{parent} p where {} = k.key)",
                    Tie::key("p", &tie.keys)
                );
                left = sqlx::query_scalar(AssertSqlSafe(missing)).bind(&left).fetch_all(&mut *there).await?;
            }
            if left.is_empty() {
                continue;
            }
            if tie.can_be_empty {
                let one = Emptied { columns: tie.columns.clone(), keys: left };
                emptied.entry(tie.child.clone()).or_default().push(one);
                continue;
            }
            let is_a_thing = ties.iter().any(|other| other.child == tie.child && other.is_itself);
            if is_a_thing || what.tables.contains(&tie.child) || what.rows.iter().any(|(table, ..)| *table == tie.child)
            {
                return Err(stays("Some of this belongs to something that stays where it is"));
            }
            let end = format!(
                "delete from pg_temp.hub_moving m using public.{child} c where m.tab = $1 and m.at = c.ctid and {} = any($2)",
                Tie::key("c", &tie.columns)
            );
            sqlx::query(AssertSqlSafe(end)).bind(&tie.child).bind(&left).execute(&mut *here).await?;
            has_dropped = true;
        }
        if !has_dropped {
            return Ok(emptied);
        }
    }
}

pub(crate) async fn tables_of(connection: &mut PgConnection) -> Result<BTreeSet<String>> {
    let names = "select relname::text from pg_class where relnamespace = 'public'::regnamespace
        and relkind in ('r', 'p', 'v', 'm', 'f')";
    Ok(sqlx::query_scalar(names).fetch_all(connection).await?.into_iter().collect())
}

/// What others refer to comes first.
fn in_order(mut left: BTreeSet<String>, ties: &[Tie]) -> Result<Vec<String>> {
    let mut order = Vec::new();
    while !left.is_empty() {
        let waits = |table: &&String| {
            ties.iter().any(|tie| tie.child == **table && tie.parent != tie.child && left.contains(&tie.parent))
        };
        let next: Vec<String> = left.iter().filter(|table| !waits(table)).cloned().collect();
        if next.is_empty() {
            return Err(stays(UNUSUAL));
        }
        left.retain(|table| !next.contains(table));
        order.extend(next);
    }
    Ok(order)
}

/// The tables that have to be made, also those that these refer to without anything of them going along.
fn lacking(tables: &[String], known: &BTreeSet<String>, ties: &[Tie]) -> BTreeSet<String> {
    let mut new: BTreeSet<String> = tables.iter().filter(|table| !known.contains(*table)).cloned().collect();
    loop {
        let parents = ties.iter().filter(|tie| new.contains(&tie.child) && !known.contains(&tie.parent));
        let more: Vec<String> = parents.map(|tie| tie.parent.clone()).filter(|parent| !new.contains(parent)).collect();
        if more.is_empty() {
            return new;
        }
        new.extend(more);
    }
}

/// How the tables are made.
#[derive(Default)]
struct Plan {
    /// The names of the lists of words that a column can have one of.
    types: BTreeSet<String>,
    tables: Vec<String>,
    /// Keys, checks, indexes and descriptions, with what refers to other tables at the end.
    rules: Vec<String>,
    triggers: Vec<String>,
}

impl Plan {
    fn words(&self) -> String {
        [&self.tables, &self.rules, &self.triggers]
            .into_iter()
            .flatten()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// What a column is, in the words of PostgreSQL. A number that counts up by itself does so there too.
const COLUMN: &str = "format('%I %s%s%s%s', a.attname, format_type(a.atttypid, a.atttypmod),
    case when a.attcollation <> t.typcollation then format(' collate %s', a.attcollation::regcollation) else '' end,
    case
        when a.attgenerated = 's' then format(' generated always as (%s) stored', pg_get_expr(d.adbin, d.adrelid))
        when a.attgenerated = 'v' then format(' generated always as (%s) virtual', pg_get_expr(d.adbin, d.adrelid))
        when a.attidentity = 'a' then ' generated always as identity'
        when pg_get_serial_sequence(format('public.%I', c.relname), a.attname) is not null
            then ' generated by default as identity'
        when d.adbin is not null then format(' default %s', pg_get_expr(d.adbin, d.adrelid))
        else ''
    end,
    case when a.attnotnull then ' not null' else '' end)";

const COLUMNS: &str = "pg_class c join pg_attribute a on a.attrelid = c.oid and a.attnum > 0 and not a.attisdropped
    join pg_type t on t.oid = a.atttypid left join pg_attrdef d on d.adrelid = c.oid and d.adnum = a.attnum";

const THESE: &str = "c.relnamespace = 'public'::regnamespace and c.relname = any($1)";

pub(crate) fn create<'a>(table: &str, columns: impl Iterator<Item = &'a str>) -> String {
    format!("create table public.{} ({})", quoted(table), columns.collect::<Vec<_>>().join(", "))
}

/// The columns of some tables in their order, each with how it is made.
pub(crate) async fn columns_of(
    connection: &mut PgConnection,
    tables: &[String],
) -> Result<BTreeMap<String, Vec<(String, String)>>> {
    let query =
        format!("select c.relname::text, a.attname::text, {COLUMN} from {COLUMNS} where {THESE} order by a.attnum");
    let all: Vec<(String, String, String)> =
        sqlx::query_as(AssertSqlSafe(query)).bind(tables).fetch_all(connection).await?;
    let mut columns: BTreeMap<_, Vec<_>> = BTreeMap::new();
    for (table, name, made) in all {
        columns.entry(table).or_default().push((name, made));
    }
    Ok(columns)
}

/// What has to be true of the rows of some tables, how they are found fast, and what they are for. Each comes with the name
/// of its table. What refers to another table comes after what that has to have.
pub(crate) async fn rules_of(connection: &mut PgConnection, tables: &[String]) -> Result<Vec<(String, String)>> {
    let rules = format!(
        "select c.relname::text, format('alter table public.%I add constraint %I %s', c.relname, k.conname, pg_get_constraintdef(k.oid))
         from pg_constraint k join pg_class c on c.oid = k.conrelid
         where {THESE} and k.contype in ('p', 'u', 'c', 'x', 'f') order by k.contype = 'f', k.oid"
    );
    let mut rules: Vec<(String, String)> =
        sqlx::query_as(AssertSqlSafe(rules)).bind(tables).fetch_all(&mut *connection).await?;
    let looks = format!(
        "select c.relname::text, pg_get_indexdef(i.indexrelid) from pg_index i join pg_class c on c.oid = i.indrelid
         where {THESE} and not exists (
             select from pg_constraint k where k.conindid = i.indexrelid and k.conrelid = c.oid and k.contype <> 'f')
         union all
         select c.relname::text, case when d.objsubid = 0 then format('comment on table public.%I is %L', c.relname, d.description)
             else format('comment on column public.%I.%I is %L', c.relname, a.attname, d.description) end
         from pg_description d join pg_class c on c.oid = d.objoid and d.classoid = 'pg_class'::regclass
         left join pg_attribute a on a.attrelid = c.oid and a.attnum = d.objsubid where {THESE}"
    );
    let looks: Vec<(String, String)> = sqlx::query_as(AssertSqlSafe(looks)).bind(tables).fetch_all(connection).await?;
    rules.extend(looks);
    Ok(rules)
}

pub(crate) async fn triggers_of(connection: &mut PgConnection, tables: &[String]) -> Result<Vec<String>> {
    let triggers = format!(
        "select pg_get_triggerdef(g.oid) from pg_trigger g join pg_class c on c.oid = g.tgrelid
         where {THESE} and not g.tgisinternal and g.tgname not like 'hub\\_%' order by g.oid"
    );
    Ok(sqlx::query_scalar(AssertSqlSafe(triggers)).bind(tables).fetch_all(connection).await?)
}

async fn plan(here: &mut PgConnection, new: &BTreeSet<String>) -> Result<Plan> {
    if new.is_empty() {
        return Ok(Plan::default());
    }
    let new: Vec<String> = new.iter().cloned().collect();
    let mut ask = async |query: String| -> Result<Vec<String>> {
        Ok(sqlx::query_scalar(AssertSqlSafe(query)).bind(&new).fetch_all(&mut *here).await?)
    };
    let types = ask(format!(
        "select e.typname::text from pg_type e where e.typtype = 'e' and e.typnamespace = 'public'::regnamespace and e.oid in (
             select unnest(array[t.oid, t.typelem]) from {COLUMNS} where {THESE})"
    ));
    let types = types.await?.into_iter().collect();
    // A view or a table in parts is made in another way, and this would lose that.
    let odd =
        ask(format!("select c.relname::text from pg_class c where {THESE} and (c.relkind <> 'r' or c.relispartition)"));
    if !odd.await?.is_empty() {
        return Err(stays(UNUSUAL));
    }
    let columns = columns_of(here, &new).await?;
    let tables = columns.iter().map(|(table, columns)| create(table, columns.iter().map(|(_, made)| made.as_str())));
    let rules = rules_of(here, &new).await?.into_iter().map(|(_, rule)| rule).collect();
    let triggers = triggers_of(here, &new).await?;
    Ok(Plan { types, tables: tables.collect(), rules, triggers })
}

/// Finds a type, a function or a view by its name, and says how it is made.
pub(crate) const TYPES: &str = "select e.typname::text, format('create type public.%I as enum (%s)', e.typname,
        (select string_agg(quote_literal(l.enumlabel), ', ' order by l.enumsortorder) from pg_enum l where l.enumtypid = e.oid))
    from pg_type e where e.typtype = 'e' and e.typnamespace = 'public'::regnamespace and e.typname = any($1)";
pub(crate) const FUNCTIONS: &str = "select p.oid::regprocedure::text, pg_get_functiondef(p.oid) from pg_proc p
    where p.pronamespace = 'public'::regnamespace and p.prokind in ('f', 'p') and p.proname = any($1) order by p.oid";
pub(crate) const VIEWS: &str =
    "select c.relname::text, format('create view public.%I as %s', c.relname, pg_get_viewdef(c.oid)) from pg_class c
    where c.relnamespace = 'public'::regnamespace and c.relkind = 'v' and c.relname = any($1) order by c.oid";

/// The statements that make those that the others don't have yet.
async fn definitions(
    here: &mut PgConnection,
    there: &mut PgConnection,
    names: &BTreeSet<String>,
    query: &'static str,
) -> Result<Vec<String>> {
    let names: Vec<String> = names.iter().cloned().collect();
    let ours: Vec<(String, String)> = sqlx::query_as(query).bind(&names).fetch_all(here).await?;
    let theirs: BTreeMap<String, String> =
        sqlx::query_as(query).bind(&names).fetch_all(there).await?.into_iter().collect();
    let mut new = Vec::new();
    for (name, made) in ours {
        match theirs.get(&name) {
            Some(same) if *same == made => {}
            Some(_) => return Err(stays(HAS_ONE)),
            None => new.push(made),
        }
    }
    Ok(new)
}

/// Adds the columns to a table there that only the one here has.
async fn add_columns(here: &mut PgConnection, there: &mut PgConnection, table: &str) -> Result<()> {
    let known = columns(there, table).await?;
    let made = format!(
        "select a.attname::text, {COLUMN} from {COLUMNS} where c.oid = to_regclass(format('public.%I', $1::text)) order by a.attnum"
    );
    let ours: Vec<(String, String)> = sqlx::query_as(AssertSqlSafe(made)).bind(table).fetch_all(here).await?;
    for (_, made) in ours.iter().filter(|(name, _)| !known.contains(name)) {
        run(there, format!("alter table public.{} add column {made}", quoted(table))).await?;
    }
    Ok(())
}

async fn columns(connection: &mut PgConnection, table: &str) -> Result<Vec<String>> {
    let names = "select attname::text from pg_attribute where attrelid = to_regclass(format('public.%I', $1::text))
        and attnum > 0 and not attisdropped order by attnum";
    Ok(sqlx::query_scalar(names).bind(table).fetch_all(connection).await?)
}

/// Brings the rows of one table over.
async fn carry(
    here: &mut PgConnection,
    there: &mut PgConnection,
    table: &str,
    says_more: bool,
    emptied: &[Emptied],
) -> Result<()> {
    const AT_ONCE: usize = 500;
    let written = "select attname::text from pg_attribute where attrelid = to_regclass(format('public.%I', $1::text))
        and attnum > 0 and not attisdropped and attgenerated = '' order by attnum";
    let written: Vec<String> = sqlx::query_scalar(written).bind(table).fetch_all(&mut *here).await?;
    let name = quoted(table);
    let mut row = "to_jsonb(c)".to_owned();
    for (number, Emptied { columns, .. }) in emptied.iter().enumerate() {
        let nothing: Vec<String> =
            columns.iter().map(|column| format!("'{}', null", column.replace('\'', "''"))).collect();
        let key = Tie::key("c", columns);
        row += &format!(
            " || case when {key} = any(${}) then jsonb_build_object({}) else '{{}}' end",
            number + 2,
            nothing.join(", ")
        );
    }
    run(there, "create temp table if not exists hub_arriving (it jsonb not null) on commit drop".into()).await?;
    let rows =
        format!("select ({row})::text from public.{name} c join pg_temp.hub_moving m on m.tab = $1 and m.at = c.ctid");
    let mut rows = sqlx::query_scalar::<_, String>(AssertSqlSafe(rows)).bind(table);
    for Emptied { keys, .. } in emptied {
        rows = rows.bind(keys);
    }
    let mut rows = std::pin::pin!(rows.fetch(&mut *here).try_chunks(AT_ONCE));
    while let Some(some) = rows.try_next().await.map_err(|error| error.1)? {
        let note = "insert into pg_temp.hub_arriving select it::jsonb from unnest($1::text[]) n (it)";
        sqlx::query(note).bind(some).execute(&mut *there).await?;
    }
    let written = written.iter().map(|column| quoted(column)).collect::<Vec<_>>();
    // Until now, somebody may have stood in there for whoever comes.
    let takes_over = if WHO.contains(&table) {
        let same: Vec<String> = written.iter().map(|column| format!("{column} = excluded.{column}")).collect();
        let stands_in = if table == ENTITIES {
            "exists (select from public.people p where p.id = entities.id and p.stands_in)
             or exists (select from public.organizations o where o.id = entities.id and o.stands_in)"
                .to_owned()
        } else {
            format!("{name}.stands_in")
        };
        format!("on conflict (id) do update set {} where {stands_in}", same.join(", "))
    } else if says_more {
        // They can have noted something about the same thing before they had it. Both stay, unless they say different things.
        let (both, fit): (Vec<String>, Vec<String>) = written
            .iter()
            .map(|column| {
                let (theirs, new) = (format!("{name}.{column}"), format!("excluded.{column}"));
                let fits = format!("coalesce(to_jsonb({theirs}) = to_jsonb({new}), true)");
                (format!("{column} = coalesce({theirs}, {new})"), fits)
            })
            .unzip();
        format!("on conflict (id) do update set {} where {}", both.join(", "), fit.join(" and "))
    } else {
        String::new()
    };
    let written = written.join(", ");
    let coming: i64 = sqlx::query_scalar("select count(*) from pg_temp.hub_arriving").fetch_one(&mut *there).await?;
    // All at once, because they can refer to each other.
    let arrived = run(
        there,
        format!(
            "insert into public.{name} ({written}) overriding system value
             select {written} from pg_temp.hub_arriving a, jsonb_populate_record(null::public.{name}, a.it) {takes_over}"
        ),
    )
    .await?;
    if arrived != u64::try_from(coming).unwrap_or_default() {
        return Err(stays(HAS_ONE));
    }
    run(there, "truncate pg_temp.hub_arriving".into()).await?;
    count_on(there, table).await
}

/// Numbers that count up by themselves go on behind those that are there.
pub(crate) async fn count_on(there: &mut PgConnection, table: &str) -> Result<()> {
    let counting =
        "select a.attname::text from pg_attribute a where a.attrelid = to_regclass(format('public.%I', $1::text))
        and a.attnum > 0 and not a.attisdropped
        and pg_get_serial_sequence(format('public.%I', $1::text), a.attname) is not null";
    let counting: Vec<String> = sqlx::query_scalar(counting).bind(table).fetch_all(&mut *there).await?;
    for column in counting {
        let next = format!(
            "select setval(pg_get_serial_sequence(format('public.%I', $1::text), $2),
                 (select coalesce(max({}), 0) + 1 from public.{}), false)",
            quoted(&column),
            quoted(table)
        );
        sqlx::query(AssertSqlSafe(next)).bind(table).bind(&column).execute(&mut *there).await?;
    }
    Ok(())
}

/// The same for rows that went [alone](Moving::alone). What was changed about them can still be undone by whoever has that.
pub(crate) async fn forget_moved(here: &mut PgConnection, moved: &BTreeMap<&str, Vec<Uuid>>) -> Result<()> {
    for (table, ids) in moved {
        let names: Vec<String> = ids.iter().map(Uuid::to_string).collect();
        for query in [
            "delete from hub.changes where seen_by = hub.writes() and tab = $1 and coalesce(became, was) ->> 'id' = any($2)",
            "delete from hub.origins where seen_by = hub.writes() and tab = $1 and key ->> 'id' = any($2)",
        ] {
            sqlx::query(query).bind(table).bind(&names).execute(&mut *here).await?;
        }
    }
    let ids: Vec<Uuid> = moved.values().flatten().copied().collect();
    forget_mentions(here, &ids).await
}

/// Leaves nothing about these among the last changes, in Activity or among what values are from, for whoever takes
/// something away in their own way. What models were asked meanwhile goes as well, see [`forget_requests`].
/// This belongs into the transaction that does so, at the end of it. Otherwise it would be a change itself.
pub async fn forget_about(here: &mut PgConnection, ids: &[Uuid]) -> Result<()> {
    let names: Vec<String> = ids.iter().map(Uuid::to_string).collect();
    sqlx::query(
        "delete from hub.changes c
         where c.seen_by = hub.writes() and exists (
             select from jsonb_each_text(coalesce(c.became, c.was)) field where field.value = any($1)
             union all
             select from jsonb_each_text(case c.tab when 'hub.made_rows' then coalesce(c.became, c.was) -> 'row' end) field
             where field.value = any($1))",
    )
    .bind(&names)
    .execute(&mut *here)
    .await?;
    sqlx::query(
        "delete from hub.origins o
         where o.seen_by = hub.writes() and exists (select from jsonb_each_text(o.key || o.says) field where field.value = any($1))",
    )
    .bind(&names)
    .execute(&mut *here)
    .await?;
    forget_mentions(here, ids).await
}

/// What the assistant has noted about something in its own tables goes a moment after that, see
/// [`let_go`](crate::rooms). It leaves nothing either, if these people should not see that thing any more. This belongs into
/// the same transaction.
pub(crate) async fn forget_notes(there: &mut PgConnection) -> Result<()> {
    sqlx::query(
        "delete from hub.changes c
         where c.seen_by = hub.writes() and c.tx = pg_current_xact_id() and c.tab = 'hub.made_rows' and exists (
             select from jsonb_each_text(c.was -> 'row') field
             join hub.forgotten f on f.seen_by = hub.writes() and f.thing::text = field.value)",
    )
    .execute(there)
    .await?;
    Ok(())
}

impl Home {
    /// Which of these things were not only deleted, but are something that these people should not see any more, see
    /// [`forget_about`].
    pub async fn forgotten(&self, ids: &[Uuid]) -> Result<Vec<Uuid>> {
        let forgotten = "select thing from hub.forgotten where seen_by = hub.writes() and thing = any($1)";
        Ok(sqlx::query_scalar(forgotten).bind(ids).fetch_all(&mut *self.connection().await?).await?)
    }
}

async fn forget_mentions(here: &mut PgConnection, ids: &[Uuid]) -> Result<()> {
    let names: Vec<String> = ids.iter().map(Uuid::to_string).collect();
    let forgotten = "insert into hub.forgotten (thing) select distinct unnest($1::uuid[])
        on conflict (seen_by, thing) do update set at = now()";
    sqlx::query(forgotten).bind(ids).execute(&mut *here).await?;
    // An entry says in its key what it is about.
    sqlx::query(
        "delete from hub.activity a
         where a.seen_by = hub.writes() and exists (select from regexp_matches(a.key, '[0-9a-f-]{36}', 'g') found where found[1] = any($1))",
    )
    .bind(&names)
    .execute(&mut *here)
    .await?;
    forget_requests(here, ids).await?;
    for topic in [CHANGES, ACTIVITY] {
        sqlx::query("select hub.say(hub.writes(), $1)").bind(topic).execute(&mut *here).await?;
    }
    Ok(())
}

/// Removes all of it where it was.
async fn take_away(here: &mut PgConnection, what: &Moving<'_>, helpers: &Named, tables: &[String]) -> Result<()> {
    if !what.tables.is_empty() {
        // What is made of them has no use without them. Anything else that needs them keeps them from being removed.
        let (views, functions) = (
            made_of(here, &helpers.views, VIEWS, &what.tables).await?,
            made_of(here, &helpers.functions, FUNCTIONS, &what.tables).await?,
        );
        let tables = what.tables.iter().map(|table| format!("public.{}", quoted(table)));
        let views = views.iter().map(|view| format!("public.{}", quoted(view)));
        // A function can be behind a trigger, which goes together with its table.
        for (kind, names) in [("view", views.collect()), ("table", tables.collect()), ("function", functions)] {
            let names: Vec<String> = names;
            if !names.is_empty() {
                run(here, format!("drop {kind} {}", names.join(", "))).await?;
            }
        }
    }
    // Those that refer to others first. Otherwise they would only be emptied, and stay.
    for table in tables.iter().rev().filter(|table| !what.tables.contains(*table)) {
        let rows = format!(
            "delete from public.{} t using pg_temp.hub_moving m where m.tab = $1 and m.at = t.ctid",
            quoted(table)
        );
        sqlx::query(AssertSqlSafe(rows)).bind(table).execute(&mut *here).await.map_err(in_words)?;
    }
    Ok(())
}

/// Which of these views or functions name one of the tables.
async fn made_of(
    here: &mut PgConnection,
    names: &BTreeSet<String>,
    query: &'static str,
    tables: &BTreeSet<String>,
) -> Result<Vec<String>> {
    let names: Vec<String> = names.iter().cloned().collect();
    let all: Vec<(String, String)> = sqlx::query_as(query).bind(names).fetch_all(&mut *here).await?;
    let mut found = Vec::new();
    for (name, made) in all {
        if !named_in(here, &made).await?.tables.is_disjoint(tables) {
            found.push(name);
        }
    }
    Ok(found)
}
