//! What somebody deleted, for as long as they can restore it.
//!
//! A row takes everything along that PostgreSQL deletes with it: whatever refers to it with `on delete cascade`, and so
//! on. So nothing else in the hub has to know that something is only deleted for now, and nothing can show it by mistake,
//! neither a list nor the search nor the assistant. Restoring puts all of it back, also in tables that did not exist when
//! this was written.
//!
//! A feature runs [`TABLES`] in its database, calls [`throw_away`] instead of `delete`, and [`forget`] now and then.

use std::collections::{BTreeMap, HashSet};

use serde_json::Value;
use sqlx::{AssertSqlSafe, FromRow, PgConnection, PgExecutor, types::Json};
use uuid::Uuid;

/// In days.
pub const KEPT: i32 = 30;

/// In seconds. Whoever deletes several things at once does so one after the other, and their app or Windows Explorer needs
/// a moment for each of them.
const AT_ONCE: f64 = 3.;

/// Can run as often as somebody likes.
pub const TABLES: &str = include_str!("trash.sql");

/// Whoever deletes something, and who else sees that they did.
#[derive(Debug, Clone, Copy)]
pub struct By {
    /// Everything that somebody does at once has the same.
    pub deed: Uuid,
    pub person: Uuid,
    /// Whether the assistant does it for them.
    pub by_assistant: bool,
    /// A group, or everyone at home if it is nil. None for what belongs to this person alone, such as their own words.
    pub seen_by: Option<Uuid>,
}

impl By {
    /// Makes this one deed with what they deleted just before, so that many photos are one line in Activity. Call it in
    /// the transaction that deletes it. What the assistant does stays apart, because each step of it has a deed.
    pub async fn at_once(self, db: &mut PgConnection) -> sqlx::Result<Self> {
        if self.by_assistant {
            return Ok(self);
        }
        // Two at the same moment wait for each other, so that the second one finds the first.
        sqlx::query("select pg_advisory_xact_lock(hashtextextended('trash ' || $1::text, 0))")
            .bind(self.person)
            .execute(&mut *db)
            .await?;
        let query = "select deed from trash
            where person = $1 and not by_assistant and restored_at is null
                and at > clock_timestamp() - make_interval(secs => $3)
                -- What somebody deletes once more stays the line that it was.
                and not exists (select from trash where deed = $2)
            order by at desc, id desc limit 1";
        let last = sqlx::query_scalar(query).bind(self.person).bind(self.deed).bind(AT_ONCE).fetch_optional(db).await?;
        Ok(Self { deed: last.unwrap_or(self.deed), ..self })
    }
}

/// Something to delete.
#[derive(Debug, Clone, Copy)]
pub struct Unwanted<'a> {
    /// The table that it is in, which has a column `id`. None if it is not in this database, and only `about` says what
    /// there is to know for restoring it.
    pub table: Option<&'a str>,
    pub id: Uuid,
    /// What it is, as `ChangedThing` has it, such as `post`.
    pub kind: &'a str,
    /// What people know it by.
    pub name: &'a str,
    /// What the feature has to know when somebody restores it, such as who it was shared with.
    pub about: &'a Value,
}

/// Something that is in the trash or was.
#[derive(Debug, Clone, PartialEq, Eq, FromRow)]
pub struct Thrown {
    pub id: Uuid,
    pub deed: Uuid,
    pub person: Uuid,
    pub by_assistant: bool,
    /// The table that it was in.
    pub place: Option<String>,
    pub kind: String,
    pub name: String,
    pub about: Json<Value>,
    pub at: jiff_sqlx::Timestamp,
    pub restored_at: Option<jiff_sqlx::Timestamp>,
    pub restored_by: Option<Uuid>,
    /// Who else sees that it was deleted, as in [`By`].
    pub seen_by: Option<Uuid>,
}

/// A reference from one table to another. With several columns, they belong together in pairs.
#[derive(Debug, Clone, FromRow)]
struct Tie {
    from_table: String,
    from_columns: Vec<String>,
    to_table: String,
    to_columns: Vec<String>,
    /// The row goes when the other one does. Otherwise it only forgets it.
    goes_too: bool,
}

impl Tie {
    /// That row `from` refers to row `to`.
    fn holds(&self, from: &str, to: &str) -> String {
        let pairs = self.from_columns.iter().zip(&self.to_columns);
        pairs.map(|(one, other)| format!("{from}.{one} = {to}.{other}")).collect::<Vec<_>>().join(" and ")
    }

    /// That row `from` refers to nothing, or to something that is there.
    fn is_fulfilled(&self, from: &str) -> String {
        let empty = self.from_columns.iter().map(|column| format!("{from}.{column} is null"));
        let empty = empty.collect::<Vec<_>>().join(" or ");
        format!("({empty} or exists (select from {} parent where {}))", self.to_table, self.holds(from, "parent"))
    }
}

/// Every name is quoted already.
async fn ties(db: &mut PgConnection) -> sqlx::Result<Vec<Tie>> {
    let columns = |table: &str, numbers: &str| {
        format!(
            "array(select quote_ident(a.attname) from unnest({numbers}) with ordinality n (number, place)
                 join pg_attribute a on a.attrelid = {table} and a.attnum = n.number order by n.place)"
        )
    };
    let query = format!(
        "select conrelid::regclass::text as from_table, {} as from_columns, confrelid::regclass::text as to_table,
             {} as to_columns, confdeltype = 'c' as goes_too
         from pg_constraint where contype = 'f' and confdeltype in ('c', 'n') and conparentid = 0 order by oid",
        columns("conrelid", "conkey"),
        columns("confrelid", "confkey"),
    );
    sqlx::query_as(AssertSqlSafe(query)).fetch_all(db).await
}

/// The columns by which a table knows its rows.
async fn key_of(db: &mut PgConnection, table: &str) -> sqlx::Result<Vec<String>> {
    let query = "select quote_ident(a.attname) from pg_index i
        join pg_attribute a on a.attrelid = i.indrelid and a.attnum = any(i.indkey)
        where i.indisprimary and i.indrelid = $1::regclass order by a.attnum";
    sqlx::query_scalar(query).bind(table).fetch_all(db).await
}

/// Deletes something with all that belongs to it, and keeps it for [`KEPT`] days. False if it is not there. This takes
/// several steps, so call it in a transaction.
pub async fn throw_away(db: &mut PgConnection, by: By, what: Unwanted<'_>) -> sqlx::Result<bool> {
    let table: Option<String> =
        sqlx::query_scalar("select $1::regclass::text").bind(what.table).fetch_one(&mut *db).await?;
    // Something that was restored and is deleted once more is the same thing in the trash.
    let known = "insert into trash (id, deed, person, by_assistant, place, kind, name, about, seen_by)
        values ($1, $2, $3, $4, $5, $6, $7, $8, $9)
        on conflict (id) do update set deed = excluded.deed, person = excluded.person, place = excluded.place,
            by_assistant = excluded.by_assistant, kind = excluded.kind, name = excluded.name, about = excluded.about,
            seen_by = excluded.seen_by, at = now(), restored_at = null, restored_by = null";
    sqlx::query(known)
        .bind(what.id)
        .bind(by.deed)
        .bind(by.person)
        .bind(by.by_assistant)
        .bind(&table)
        .bind(what.kind)
        .bind(what.name)
        .bind(Json(what.about))
        .bind(by.seen_by)
        .execute(&mut *db)
        .await?;
    let Some(table) = table else { return Ok(true) };
    // Whoever wants to add something to it now waits, and then finds it gone.
    if keep(db, what.id, &table, "one.id = $1").await? == 0 {
        sqlx::query("delete from trash where id = $1").bind(what.id).execute(db).await?;
        return Ok(false);
    }
    let ties = ties(db).await?;
    // Most tables of a feature have nothing to do with what is deleted.
    let mut places = HashSet::from([table.clone()]);
    loop {
        let mut more = 0;
        for tie in ties.iter().filter(|tie| tie.goes_too) {
            if places.contains(&tie.to_table) {
                let new = keep(db, what.id, &tie.from_table, &refers_to_the_kept(tie)).await?;
                if new > 0 {
                    places.insert(tie.from_table.clone());
                }
                more += new;
            }
        }
        if more == 0 {
            break;
        }
    }
    for tie in ties.iter().filter(|tie| !tie.goes_too && places.contains(&tie.to_table)) {
        // Those stay and forget it, so somebody has to remember what they referred to.
        let mut columns = key_of(db, &tie.from_table).await?;
        if columns.is_empty() {
            continue;
        }
        columns.extend(tie.from_columns.iter().cloned());
        let columns: Vec<String> = columns.iter().map(|column| format!("one.{column}")).collect();
        let query = format!(
            "insert into trash_ties (thing, place, row)
             select $1, '{table}', (select to_json(few) from (select {}) few) from {table} one
             where {} and not exists (select from trash_rows r
                 where r.thing = $1 and r.place = '{table}' and r.spot = one.ctid::text)",
            columns.join(", "),
            refers_to_the_kept(tie),
            table = tie.from_table,
        );
        sqlx::query(AssertSqlSafe(query)).bind(what.id).execute(&mut *db).await?;
    }
    sqlx::query(AssertSqlSafe(format!("delete from {table} where id = $1"))).bind(what.id).execute(db).await?;
    Ok(true)
}

/// That row `one` refers to a row that is in the trash by now, and is still in its table.
fn refers_to_the_kept(tie: &Tie) -> String {
    format!(
        "exists (select from {to} parent join trash_rows k on k.spot = parent.ctid::text
             where k.thing = $1 and k.place = '{to}' and {})",
        tie.holds("one", "parent"),
        to = tie.to_table,
    )
}

/// Writes down these rows of a table, unless they are already. Returns how many are new.
async fn keep(db: &mut PgConnection, thing: Uuid, table: &str, which: &str) -> sqlx::Result<u64> {
    let query = format!(
        "with found as (select one.ctid::text as spot, row_to_json(one) as row from {table} one where {which} for update)
         insert into trash_rows (thing, place, spot, row) select $1, '{table}', spot, row from found
         on conflict (thing, place, spot) do nothing"
    );
    Ok(sqlx::query(AssertSqlSafe(query)).bind(thing).execute(db).await?.rows_affected())
}

/// Puts back what [`throw_away`] took, and returns what it was. None if it is not in the trash, and an error if it belonged
/// to something that is gone by now. What else belonged to something like that stays away. Call it in a transaction.
pub async fn restore(db: &mut PgConnection, thing: Uuid, by: Uuid) -> sqlx::Result<Option<Thrown>> {
    let marked = "update trash set restored_at = now(), restored_by = $2 where id = $1 and restored_at is null
        returning *";
    let restored: Option<Thrown> = sqlx::query_as(marked).bind(thing).bind(by).fetch_optional(&mut *db).await?;
    let Some(restored) = restored else { return Ok(None) };
    let Some(place) = &restored.place else { return Ok(Some(restored)) };
    // A table that is not there any more has no place for its rows.
    let places = "select place, array(select quote_ident(name) from json_object_keys((array_agg(row))[1]) name)
        from trash_rows where thing = $1 and to_regclass(place) is not null group by place";
    let places: Vec<(String, Vec<String>)> = sqlx::query_as(places).bind(thing).fetch_all(&mut *db).await?;
    let mut places: BTreeMap<String, Vec<String>> = places.into_iter().collect();
    let ties = ties(db).await?;
    while !places.is_empty() {
        let waits = |place: &str| {
            let belongs = |tie: &&Tie| tie.goes_too && tie.from_table == place && tie.to_table != place;
            ties.iter().filter(belongs).any(|tie| places.contains_key(&tie.to_table))
        };
        // Tables that wait for each other cannot be put back in any order, so one of them has to begin.
        let next = places.keys().find(|place| !waits(place)).or_else(|| places.keys().next()).cloned();
        let Some((place, known)) = next.and_then(|next| places.remove_entry(&next)) else { break };
        put_back(db, thing, &place, &known, &ties).await?;
    }
    for tie in ties.iter().filter(|tie| !tie.goes_too) {
        // They can refer to each other in a circle, so this comes when all of them are there.
        let key = key_of(db, &tie.from_table).await?;
        if key.is_empty() {
            continue;
        }
        let same = key.iter().map(|column| format!("t.{column} = it.{column}")).collect::<Vec<_>>().join(" and ");
        let set =
            tie.from_columns.iter().map(|column| format!("{column} = it.{column}")).collect::<Vec<_>>().join(", ");
        let empty =
            tie.from_columns.iter().map(|column| format!("t.{column} is null")).collect::<Vec<_>>().join(" and ");
        for source in ["trash_rows", "trash_ties"] {
            let query = format!(
                "update {place} t set {set} from {source} k, json_populate_record(null::{place}, k.row) it
                 where k.thing = $1 and k.place = '{place}' and {same} and {empty}
                     and exists (select from {} parent where {})",
                tie.to_table,
                tie.holds("it", "parent"),
                place = tie.from_table,
            );
            sqlx::query(AssertSqlSafe(query)).bind(thing).execute(&mut *db).await?;
        }
    }
    let root = format!("select exists (select from {place} where id = $1)");
    if !sqlx::query_scalar::<_, bool>(AssertSqlSafe(root)).bind(thing).fetch_one(&mut *db).await? {
        return Err(sqlx::Error::RowNotFound);
    }
    for rows in ["delete from trash_rows where thing = $1", "delete from trash_ties where thing = $1"] {
        sqlx::query(rows).bind(thing).execute(&mut *db).await?;
    }
    Ok(Some(restored))
}

/// Puts the rows of one table back, all at once, because they can refer to each other.
async fn put_back(db: &mut PgConnection, thing: Uuid, place: &str, known: &[String], ties: &[Tie]) -> sqlx::Result<()> {
    let written = "select quote_ident(attname) from pg_attribute
        where attrelid = $1::regclass and attnum > 0 and not attisdropped and attgenerated = ''";
    let written: HashSet<String> =
        sqlx::query_scalar(written).bind(place).fetch_all(&mut *db).await?.into_iter().collect();
    let columns: Vec<&String> = known.iter().filter(|column| written.contains(*column)).collect();
    if columns.is_empty() {
        return Ok(());
    }
    let own: Vec<&Tie> = ties.iter().filter(|tie| tie.from_table == place).collect();
    let is_later =
        |column: &str| own.iter().any(|tie| !tie.goes_too && tie.from_columns.iter().any(|one| one == column));
    let values: Vec<String> =
        columns.iter().map(|column| if is_later(column) { "null".into() } else { format!("it.{column}") }).collect();
    let belongs = own.iter().filter(|tie| tie.goes_too).map(|tie| match tie.to_table == place {
        false => tie.is_fulfilled("it"),
        true => format!(
            "({} or exists (select from trash_rows o, json_populate_record(null::{place}, o.row) parent
                where o.thing = $1 and o.place = '{place}' and {}))",
            tie.is_fulfilled("it"),
            tie.holds("it", "parent"),
        ),
    });
    let mut wanted: Vec<String> = belongs.collect();
    wanted.push("k.thing = $1".into());
    let query = format!(
        "insert into {place} ({}) overriding system value select {}
         from trash_rows k, json_populate_record(null::{place}, k.row) it
         where k.place = '{place}' and {} order by k.number on conflict do nothing",
        columns.iter().map(|column| column.as_str()).collect::<Vec<_>>().join(", "),
        values.join(", "),
        wanted.join(" and "),
    );
    sqlx::query(AssertSqlSafe(query)).bind(thing).execute(db).await?;
    Ok(())
}

/// Which of the things somebody wants to see.
#[derive(Debug, Clone, Copy)]
pub enum Which<'a> {
    /// Those of the newest deeds, or of the newest before a time, and of at most so many.
    Newest { before: Option<jiff::Timestamp>, most: usize },
    /// All of these deeds.
    Deeds(&'a [Uuid]),
}

/// What this person deleted, or somebody else for these groups to see, the newest deed first, also if it was restored. A
/// deed always comes with everything in it that this person may see.
pub async fn thrown(
    db: impl PgExecutor<'_>,
    person: Uuid,
    groups: &[Uuid],
    which: Which<'_>,
) -> sqlx::Result<Vec<Thrown>> {
    let (deeds, before, most) = match which {
        Which::Newest { before, most } => (None, before, Some(most as i64)),
        Which::Deeds(deeds) => (Some(deeds), None, None),
    };
    let query = "select t.* from trash t join (
            select deed, max(at) as last from trash
            where (person = $1 or seen_by = any($5)) and ($2::uuid[] is null or deed = any($2))
            group by deed having $3::timestamptz is null or max(at) < $3 order by last desc, deed desc limit $4
        ) d on d.deed = t.deed
        where t.person = $1 or t.seen_by = any($5) order by d.last desc, t.deed desc, t.at desc, t.id desc";
    sqlx::query_as(query)
        .bind(person)
        .bind(deeds)
        .bind(before.map(jiff_sqlx::ToSqlx::to_sqlx))
        .bind(most)
        .bind(groups)
        .fetch_all(db)
        .await
}

/// The deed that something is in the trash for. None if it is not there.
pub async fn deed_of(db: impl PgExecutor<'_>, thing: Uuid) -> sqlx::Result<Option<Uuid>> {
    let query = "select deed from trash where id = $1 and restored_at is null";
    sqlx::query_scalar(query).bind(thing).fetch_optional(db).await
}

/// Leaves out what was deleted for good before its time, so that nobody can try to restore it.
pub async fn lose(db: impl PgExecutor<'_>, things: &[Uuid]) -> sqlx::Result<()> {
    sqlx::query("delete from trash where id = any($1)").bind(things).execute(db).await?;
    Ok(())
}

/// Deletes for good what was in the trash for too long. Returns what that was, without the things that somebody restored.
pub async fn forget(db: impl PgExecutor<'_>) -> sqlx::Result<Vec<Thrown>> {
    let query = "with gone as (delete from trash where at < now() - make_interval(days => $1) returning *)
        select * from gone where restored_at is null";
    sqlx::query_as(query).bind(KEPT).fetch_all(db).await
}
