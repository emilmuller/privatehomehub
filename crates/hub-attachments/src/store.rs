//! What is in the database. Nothing here knows who may see it.

use hub_home::Doer;
use hub_index::Key;
use hub_protocol::{attachments::Attachable, search::Named};
use jiff_sqlx::Timestamp;
use sqlx::{FromRow, PgConnection, PgPool};
use uuid::Uuid;

/// How long people can undo something, in days. Whatever is in the trash is kept for as long.
pub const KEPT: i32 = 30;

/// Something that is attached to something.
#[derive(Debug, Clone, FromRow)]
pub struct Row {
    to_source: String,
    to_id: Uuid,
    source: Option<String>,
    thing: Option<Uuid>,
    address: Option<String>,
    title: String,
    pub added_by: Option<Uuid>,
    pub by_assistant: bool,
    pub added_at: Timestamp,
}

const ROW: &str = "to_source, to_id, source, thing, address, title, added_by, by_assistant, added_at";

impl Row {
    fn new(to: &Key, what: &Attachable, by: Option<&Doer>) -> Self {
        let (source, thing, address, title) = match what {
            Attachable::Thing(Named { source, id }) => (Some(source.clone()), Some(*id), None, String::new()),
            Attachable::Web { address, title } => (None, None, Some(address.clone()), title.clone()),
        };
        Self {
            to_source: to.source.to_string(),
            to_id: to.id,
            source,
            thing,
            address,
            title,
            added_by: by.and_then(|doer| doer.person),
            by_assistant: by.is_some_and(|doer| doer.is_assistant),
            added_at: Timestamp::from(jiff::Timestamp::now()),
        }
    }

    pub fn to(&self) -> Key {
        Key::new(self.to_source.clone(), self.to_id)
    }

    /// Nothing for a page on the web.
    pub fn thing(&self) -> Option<Key> {
        Some(Key::new(self.source.clone()?, self.thing?))
    }

    pub fn what(&self) -> Attachable {
        match (&self.source, self.thing) {
            (Some(source), Some(id)) => Attachable::Thing(Named { source: source.clone(), id }),
            _ => Attachable::Web { address: self.address.clone().unwrap_or_default(), title: self.title.clone() },
        }
    }
}

/// One thing that somebody attached or removed.
#[derive(Debug, Clone, FromRow)]
pub struct Changed {
    pub deed: Uuid,
    pub at: Timestamp,
    pub done_by: Option<Uuid>,
    pub done_by_assistant: bool,
    pub was_added: bool,
    #[sqlx(flatten)]
    pub row: Row,
    pub undone_at: Option<Timestamp>,
    pub undone_by: Option<Uuid>,
}

/// Which changes somebody asks for.
pub enum Which<'a> {
    Before(Option<jiff::Timestamp>, usize),
    Deeds(&'a [Uuid]),
}

#[derive(Clone)]
pub struct Store(PgPool);

type Result<T> = sqlx::Result<T>;

/// The same thing attached to the same thing, with the columns of a [`Row`] as `$1` to `$5`.
const SAME: &str = "to_source = $1 and to_id = $2 and source is not distinct from $3 and thing is not distinct from $4
    and address is not distinct from $5";

impl Store {
    pub async fn open(pool: PgPool) -> anyhow::Result<Self> {
        hub_migrations::update(sqlx::migrate!(), &pool).await?;
        Ok(Self(pool))
    }

    pub async fn begin(&self) -> Result<sqlx::Transaction<'static, sqlx::Postgres>> {
        self.0.begin().await
    }

    /// What is attached to these, in the order in which it was added.
    pub async fn attached_to(&self, things: &[Key]) -> Result<Vec<Row>> {
        let (sources, ids) = columns(things);
        let query = format!(
            "select {ROW} from attachments where (to_source, to_id) in (select * from unnest($1::text[], $2::uuid[]))
                 order by added_at, thing"
        );
        sqlx::query_as(sqlx::AssertSqlSafe(query)).bind(sources).bind(ids).fetch_all(&self.0).await
    }

    /// Everything that these are attached to.
    pub async fn with(&self, things: &[Key]) -> Result<Vec<Row>> {
        let (sources, ids) = columns(things);
        let query = format!(
            "select {ROW} from attachments where (source, thing) in (select * from unnest($1::text[], $2::uuid[]))
                 order by added_at, to_id"
        );
        sqlx::query_as(sqlx::AssertSqlSafe(query)).bind(sources).bind(ids).fetch_all(&self.0).await
    }

    /// The ids of everything that is attached to this, or that this is attached to, whatever part of the hub keeps it.
    pub async fn around(&self, id: Uuid) -> Result<Vec<Uuid>> {
        let query = "select thing from attachments where to_id = $1 and thing is not null
            union select to_id from attachments where thing = $1";
        sqlx::query_scalar(query).bind(id).fetch_all(&self.0).await
    }

    /// Whatever is attached to `from` is attached to `to` as well, also what whoever does this cannot see.
    pub async fn copy(&self, from: &Key, to: &Key) -> Result<()> {
        let query = "insert into attachments
                 (to_source, to_id, source, thing, address, title, added_by, by_assistant, added_at)
             select $3, $4, source, thing, address, title, added_by, by_assistant, added_at
             from attachments where to_source = $1 and to_id = $2 on conflict do nothing";
        let query = sqlx::query(query).bind(&*from.source).bind(from.id).bind(&*to.source).bind(to.id);
        query.execute(&self.0).await?;
        Ok(())
    }

    /// Whatever has to do with `gone` has to do with `stays` as well from now on. What is there about `gone` itself stays as
    /// it is: nobody sees it while that is in the trash, and it goes with it.
    pub async fn became(&self, gone: &Key, stays: &Key) -> Result<()> {
        let mut tx = self.0.begin().await?;
        for query in [
            "insert into attachments (to_source, to_id, source, thing, address, title, added_by, by_assistant, added_at,
                                      instead_of)
             select to_source, to_id, $3, $4, address, title, added_by, by_assistant, added_at, $2
             from attachments where (source, thing) = ($1, $2) and (to_source, to_id) <> ($3, $4)
             on conflict do nothing",
            "insert into attachments (to_source, to_id, source, thing, address, title, added_by, by_assistant, added_at,
                                      instead_of)
             select $3, $4, source, thing, address, title, added_by, by_assistant, added_at, $2
             from attachments where (to_source, to_id) = ($1, $2) and (source, thing) is distinct from ($3, $4)
             on conflict do nothing",
            // Activity shows what is there now.
            "update changes c set source = $3, thing = $4, instead_of = $2
             where (source, thing) = ($1, $2) and (to_source, to_id) <> ($3, $4) and not exists (
                 select from changes o where o.deed = c.deed and (o.to_source, o.to_id) = (c.to_source, c.to_id)
                     and (o.source, o.thing) = ($3, $4))",
            "update changes c set to_source = $3, to_id = $4, instead_of = $2
             where (to_source, to_id) = ($1, $2) and (source, thing) is distinct from ($3, $4) and not exists (
                 select from changes o where o.deed = c.deed and (o.to_source, o.to_id) = ($3, $4)
                     and (o.source, o.thing, o.address) is not distinct from (c.source, c.thing, c.address))",
        ] {
            let query = sqlx::query(query).bind(&*gone.source).bind(gone.id).bind(&*stays.source).bind(stays.id);
            query.execute(&mut *tx).await?;
        }
        tx.commit().await
    }

    /// Undoes [`became`](Self::became), and leaves what had to do with `stays` before that.
    pub async fn apart(&self, back: &Key, stays: &Key) -> Result<()> {
        let mut tx = self.0.begin().await?;
        for query in [
            "delete from attachments
             where instead_of = $2 and ((source, thing) = ($3, $4) or (to_source, to_id) = ($3, $4))",
            "update changes set source = $1, thing = $2, instead_of = null
             where instead_of = $2 and (source, thing) = ($3, $4)",
            "update changes set to_source = $1, to_id = $2, instead_of = null
             where instead_of = $2 and (to_source, to_id) = ($3, $4)",
        ] {
            let query = sqlx::query(query).bind(&*back.source).bind(back.id).bind(&*stays.source).bind(stays.id);
            query.execute(&mut *tx).await?;
        }
        tx.commit().await
    }

    /// Changes with the newest first. Those of one deed come one after the other.
    pub async fn changes(&self, which: Which<'_>) -> Result<Vec<Changed>> {
        let (before, most, deeds) = match which {
            Which::Before(before, most) => (before, Some(most as i64), None),
            Which::Deeds(deeds) => (None, None, Some(deeds)),
        };
        let query = "with asked as (
                 select deed, max(at) as last from changes
                 where ($3::uuid[] is null or deed = any($3)) group by deed
                 having $1::timestamptz is null or max(at) < $1 order by last desc, deed desc limit $2)
             select c.* from changes c join asked using (deed) order by asked.last desc, c.deed desc, c.added_at, c.thing";
        sqlx::query_as(query)
            .bind(before.map(jiff_sqlx::ToSqlx::to_sqlx))
            .bind(most)
            .bind(deeds)
            .fetch_all(&self.0)
            .await
    }

    /// Everything that is attached to something, or that something is attached to.
    pub async fn all(&self) -> Result<Vec<Row>> {
        let query = format!("select {ROW} from attachments order by added_at, thing");
        sqlx::query_as(sqlx::AssertSqlSafe(query)).fetch_all(&self.0).await
    }

    /// Nobody can see these any more, and nobody can bring them back.
    pub async fn forget(&self, things: &[Key]) -> Result<()> {
        let (sources, ids) = columns(things);
        for table in ["attachments", "changes"] {
            let query = format!(
                "delete from {table} using unnest($1::text[], $2::uuid[]) gone (gone_source, gone_id)
                 where (to_source, to_id) = (gone_source, gone_id) or (source, thing) = (gone_source, gone_id)"
            );
            sqlx::query(sqlx::AssertSqlSafe(query)).bind(&sources).bind(&ids).execute(&self.0).await?;
        }
        Ok(())
    }

    /// Notes that these are nowhere to be found, and that all others are. Those that have been missing for longer than
    /// anything stays in the trash are forgotten, and so are old changes.
    pub async fn tidy(&self, missing: &[Key]) -> Result<()> {
        let (sources, ids) = columns(missing);
        let is_missing = "exists (select from unnest($1::text[], $2::uuid[]) gone (gone_source, gone_id)
            where (to_source, to_id) = (gone_source, gone_id) or (source, thing) = (gone_source, gone_id))";
        let mut tx = self.0.begin().await?;
        let noted = format!(
            "update attachments set missing_since = case when {is_missing} then now() end
             where (missing_since is null) = {is_missing}"
        );
        sqlx::query(sqlx::AssertSqlSafe(noted)).bind(&sources).bind(&ids).execute(&mut *tx).await?;
        for old in [
            // A day more, because the trash is not emptied at the very moment.
            "delete from attachments where missing_since < now() - make_interval(days => $1 + 1)",
            "delete from changes where at < now() - make_interval(days => $1)",
        ] {
            sqlx::query(old).bind(KEPT).execute(&mut *tx).await?;
        }
        tx.commit().await
    }
}

/// Attaches these to `to`. Returns those that were not there yet.
pub async fn add(tx: &mut PgConnection, to: &Key, all: &[Attachable], by: Option<&Doer>) -> Result<Vec<Row>> {
    let mut added = Vec::new();
    for what in all {
        added.extend(put(tx, Row::new(to, what, by)).await?);
    }
    Ok(added)
}

pub async fn count(tx: &mut PgConnection, to: &Key) -> Result<i64> {
    let count = sqlx::query_scalar("select count(*) from attachments where to_source = $1 and to_id = $2");
    count.bind(&*to.source).bind(to.id).fetch_one(tx).await
}

/// Returns it unless it is there already.
pub async fn put(tx: &mut PgConnection, row: Row) -> Result<Option<Row>> {
    let query = format!(
        "insert into attachments ({ROW}) values ($1, $2, $3, $4, $5, $6, $7, $8, $9)
         on conflict do nothing returning {ROW}"
    );
    sqlx::query_as(sqlx::AssertSqlSafe(query))
        .bind(row.to_source)
        .bind(row.to_id)
        .bind(row.source)
        .bind(row.thing)
        .bind(row.address)
        .bind(row.title)
        .bind(row.added_by)
        .bind(row.by_assistant)
        .bind(row.added_at)
        .fetch_optional(tx)
        .await
}

/// Removes these from `to`. Returns those that were there.
pub async fn remove(tx: &mut PgConnection, to: &Key, all: &[Attachable]) -> Result<Vec<Row>> {
    let mut removed = Vec::new();
    for what in all {
        removed.extend(take(tx, &Row::new(to, what, None)).await?);
    }
    Ok(removed)
}

/// Returns it as it was, if it was there.
pub async fn take(tx: &mut PgConnection, row: &Row) -> Result<Option<Row>> {
    let query = format!("delete from attachments where {SAME} returning {ROW}");
    sqlx::query_as(sqlx::AssertSqlSafe(query))
        .bind(&row.to_source)
        .bind(row.to_id)
        .bind(&row.source)
        .bind(row.thing)
        .bind(&row.address)
        .fetch_optional(tx)
        .await
}

/// Writes down what somebody did. What the hub does by itself is not written down.
pub async fn note(tx: &mut PgConnection, rows: &[Row], was_added: bool) -> Result<()> {
    let Some(doer) = Doer::now() else { return Ok(()) };
    for row in rows {
        // Whoever adds something and removes it in one go has done nothing.
        let opposite = format!("delete from changes where {SAME} and deed = $6 and was_added <> $7");
        let opposite = sqlx::query(sqlx::AssertSqlSafe(opposite))
            .bind(&row.to_source)
            .bind(row.to_id)
            .bind(&row.source)
            .bind(row.thing)
            .bind(&row.address)
            .bind(doer.deed)
            .bind(was_added);
        if opposite.execute(&mut *tx).await?.rows_affected() > 0 {
            continue;
        }
        let query = format!(
            "insert into changes ({ROW}, deed, done_by, done_by_assistant, was_added)
             values ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13) on conflict do nothing"
        );
        sqlx::query(sqlx::AssertSqlSafe(query))
            .bind(&row.to_source)
            .bind(row.to_id)
            .bind(&row.source)
            .bind(row.thing)
            .bind(&row.address)
            .bind(&row.title)
            .bind(row.added_by)
            .bind(row.by_assistant)
            .bind(row.added_at)
            .bind(doer.deed)
            .bind(doer.person)
            .bind(doer.is_assistant)
            .bind(was_added)
            .execute(&mut *tx)
            .await?;
    }
    Ok(())
}

/// Says that somebody undid this part of a deed, or did it again.
pub async fn turned(tx: &mut PgConnection, deed: Uuid, row: &Row, by: Uuid, is_undone: bool) -> Result<()> {
    let query = format!(
        "update changes set undone_at = case when $7 then now() end, undone_by = case when $7 then $8 end
         where {SAME} and deed = $6"
    );
    sqlx::query(sqlx::AssertSqlSafe(query))
        .bind(&row.to_source)
        .bind(row.to_id)
        .bind(&row.source)
        .bind(row.thing)
        .bind(&row.address)
        .bind(deed)
        .bind(is_undone)
        .bind(by)
        .execute(tx)
        .await?;
    Ok(())
}

fn columns(things: &[Key]) -> (Vec<String>, Vec<Uuid>) {
    things.iter().map(|key| (key.source.to_string(), key.id)).unzip()
}
