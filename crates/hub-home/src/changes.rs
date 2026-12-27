//! What people and the assistant have changed lately, whatever tables it is in, so that everybody can see who did what and
//! undo it.
//!
//! A trigger on every table writes down each row before and after a change, in the same transaction and in the same
//! database. So what is private stays in the private database, and nothing can change without being written down. Only
//! what somebody does counts, see [`Doer`], and it is forgotten after [`KEPT`] days.

use std::{collections::HashMap, time::Duration};

use jiff::Timestamp;
use jiff_sqlx::Timestamp as SqlTimestamp;
use serde_json::{Map, Value};
use sqlx::{Connection, FromRow, PgConnection, PgPool};
use uuid::Uuid;

use crate::{
    Doer, Home, Result,
    restore::Gate,
    undo::{self, Change, Recorded, STAMPS},
};

/// For how many days they are kept.
pub const KEPT: u32 = 30;

/// More than that at once is not undone row by row. That would take as long as a restore point.
pub const MOST_ROWS: usize = 10_000;

/// What the topic is called on which apps hear of new ones.
pub const CHANGES: &str = "changes";

/// All of this has its own schema, to stay out of the way of what the AI makes.
pub(crate) const FUNCTIONS: &str = "
    create table if not exists hub.changes (
        id           bigint generated always as identity primary key,
        deed         uuid not null,
        at           timestamptz not null default now(),
        person       uuid,
        by_assistant boolean not null,
        tab          text not null,
        was          jsonb,
        became       jsonb,
        undoes       uuid
    );
    alter table hub.changes add column if not exists home text;
    create index if not exists changes_deed on hub.changes (deed);
    create index if not exists changes_at on hub.changes (at);
    comment on column hub.changes.undoes is 'Set if this only undid that deed, or did it again.';
    comment on column hub.changes.home is 'What their home is called, if it was somebody in another one.';
    create table if not exists hub.undone (
        deed    uuid primary key,
        by_deed uuid not null,
        person  uuid,
        at      timestamptz not null default now()
    );
    comment on table hub.undone is 'The deeds in hub.changes that are undone, and the ones that did it.';
    create table if not exists hub.unkept (tab text primary key);
    comment on table hub.unkept is 'Tables whose changes are not written down in hub.changes.';
    create or replace function hub.keep_row() returns trigger language plpgsql set timezone = 'UTC' as $$
    declare
        doer text[] := string_to_array(current_setting('hub.doer', true), ' ');
        was jsonb := case when tg_op <> 'INSERT' then to_jsonb(old) end;
        became jsonb := case when tg_op <> 'DELETE' then to_jsonb(new) end;
    begin
        if was = became or coalesce(current_setting('hub.keeps_all', true), '') <> 'on'
            and exists (select from hub.unkept u where u.tab = tg_table_name)
        then
            return null;
        end if;
        insert into hub.changes (deed, person, by_assistant, home, tab, was, became)
        values (doer[1]::uuid, nullif(doer[2], 'nobody')::uuid, doer[3] = 'assistant',
                nullif(array_to_string(doer[4:], ' '), ''), tg_table_name, was, became);
        perform pg_notify('hub', 'changes');
        return null;
    end
    $$;
";

/// Costs next to nothing while nobody does anything.
pub(crate) const TRIGGERS: &str = "
    do $$
    declare silent regclass;
    begin
        for silent in
            select c.oid from pg_class c
            where c.relnamespace = 'public'::regnamespace and c.relkind in ('r', 'p') and not c.relispartition
              and pg_has_role(c.relowner, 'usage')
              and not exists (select from pg_trigger t where t.tgrelid = c.oid and t.tgname = 'hub_rows_kept')
        loop
            execute format('create trigger hub_rows_kept after insert or update or delete on %s for each row '
                'when (current_setting(''hub.doer'', true) <> '''') execute function hub.keep_row()', silent);
        end loop;
    end
    $$;
";

/// Everything that somebody did at once.
#[derive(Debug, Clone)]
pub struct Deed {
    pub id: Uuid,
    pub at: Timestamp,
    /// Who did it, or for whom the assistant did it.
    pub person: Option<Uuid>,
    pub by_assistant: bool,
    /// What their home was called, for somebody in another one.
    pub home: Option<String>,
    /// In the order in which it happened. Not all of them if there are more than were asked for.
    pub rows: Vec<Change>,
    pub how_many: usize,
    pub undone: Option<Undone>,
}

/// What belongs to one part of the hub.
#[derive(Debug, Clone, Copy)]
pub struct PartOf {
    /// In `entities`.
    pub kinds: &'static [&'static str],
    /// Others that have rows of it.
    pub tables: &'static [&'static str],
    /// How the keys of its [entries](crate::Entry) begin.
    pub keys: &'static [&'static str],
}

/// Who has added something, or for whom the assistant did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Added {
    pub person: Option<Uuid>,
    pub by_assistant: bool,
    pub at: Timestamp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Undone {
    pub by: Option<Uuid>,
    pub at: Timestamp,
}

#[derive(FromRow)]
struct DeedRow {
    deed: Uuid,
    at: SqlTimestamp,
    person: Option<Uuid>,
    by_assistant: bool,
    home: Option<String>,
    how_many: i64,
    undone_by: Option<Uuid>,
    undone_at: Option<SqlTimestamp>,
}

#[derive(FromRow)]
struct KeptRow {
    deed: Uuid,
    #[sqlx(flatten)]
    change: Change,
}

const DEEDS: &str = "select c.*, u.person as undone_by, u.at as undone_at from (
        select deed, max(at) as at, (array_agg(person order by id))[1] as person, bool_or(by_assistant) as by_assistant,
            max(home) as home, count(*) as how_many
        from hub.changes where undoes is null and ($3::uuid[] is null or deed = any($3))
        group by deed having ($1::timestamptz is null or max(at) < $1) and ($4::boolean is null or bool_or(by_assistant) = $4)
            and ($5::text[] is null
                or bool_or(tab = any($5) or tab = 'entities' and coalesce(became, was) ->> 'kind' = any($6)))
    ) c left join hub.undone u using (deed) order by c.at desc, c.deed desc limit $2";

const ROWS: &str = "select deed, tab, was::text, became::text from (
        select *, row_number() over (partition by deed order by id) as number from hub.changes where deed = any($1)
    ) r where number <= $2 order by id";

impl Home {
    /// The newest things that people did, or those before `before`, each with up to `rows` rows. Only those of people or of
    /// the assistant if `by_assistant` says so, and only those that changed something of a part of the hub.
    pub async fn deeds(
        &self,
        before: Option<Timestamp>,
        by_assistant: Option<bool>,
        part: Option<&PartOf>,
        most: usize,
        rows: usize,
    ) -> Result<Vec<Deed>> {
        self.find_deeds(before, by_assistant, part, most, None, rows).await
    }

    /// Those of these that happened in this database.
    pub async fn deeds_among(&self, ids: &[Uuid], rows: usize) -> Result<Vec<Deed>> {
        self.find_deeds(None, None, None, ids.len(), Some(ids), rows).await
    }

    /// One of them, with all of its rows.
    pub async fn deed(&self, id: Uuid) -> Result<Option<Deed>> {
        Ok(self.deeds_among(&[id], MOST_ROWS + 1).await?.pop())
    }

    async fn find_deeds(
        &self,
        before: Option<Timestamp>,
        by_assistant: Option<bool>,
        part: Option<&PartOf>,
        most: usize,
        only: Option<&[Uuid]>,
        rows: usize,
    ) -> Result<Vec<Deed>> {
        use jiff_sqlx::ToSqlx;
        let mut connection = self.connection().await?;
        let deeds: Vec<DeedRow> = sqlx::query_as(DEEDS)
            .bind(before.map(|at| at.to_sqlx()))
            .bind(most as i64)
            .bind(only)
            .bind(by_assistant)
            .bind(part.map(|part| part.tables))
            .bind(part.map(|part| part.kinds))
            .fetch_all(&mut *connection)
            .await?;
        let ids: Vec<Uuid> = deeds.iter().map(|deed| deed.deed).collect();
        let kept: Vec<KeptRow> = sqlx::query_as(ROWS).bind(&ids).bind(rows as i64).fetch_all(&mut *connection).await?;
        let mut of = HashMap::<Uuid, Vec<Change>>::new();
        for row in kept {
            of.entry(row.deed).or_default().push(row.change);
        }
        let deeds = deeds.into_iter().map(|deed| Deed {
            id: deed.deed,
            at: deed.at.to_jiff(),
            person: deed.person,
            by_assistant: deed.by_assistant,
            home: deed.home,
            rows: of.remove(&deed.deed).unwrap_or_default(),
            how_many: deed.how_many as usize,
            undone: deed.undone_at.map(|at| Undone { by: deed.undone_by, at: at.to_jiff() }),
        });
        Ok(deeds.collect())
    }

    /// What these things were called when they were deleted, for those that are not there any more.
    pub async fn names_of_deleted(&self, ids: &[Uuid]) -> Result<Vec<(Uuid, String, String)>> {
        let names = "select distinct on (id) id, kind, name from (
                select (was ->> 'id')::uuid as id, was ->> 'kind' as kind, was ->> 'name' as name, id as number
                from hub.changes where tab = 'entities' and became is null and was ->> 'id' = any($1)
            ) gone order by id, number desc";
        let ids: Vec<String> = ids.iter().map(Uuid::to_string).collect();
        Ok(sqlx::query_as(names).bind(ids).fetch_all(&mut *self.connection().await?).await?)
    }

    /// Who has added something, and when. What a table of the assistant holds is only known for [`KEPT`] days.
    pub async fn added(&self, id: Uuid) -> Result<Option<Added>> {
        let added = "select coalesce(thing.added_by, change.person), coalesce(change.by_assistant, false),
                    coalesce(thing.created_at, change.at)
             from (select 1) one
             left join (select added_by, created_at from entities where id = $1::uuid) thing on true
             left join (select person, by_assistant, at from hub.changes where was is null and became ->> 'id' = $1
                        order by id limit 1) change on true
             where coalesce(thing.created_at, change.at) is not null";
        let added: Option<(Option<Uuid>, bool, SqlTimestamp)> =
            sqlx::query_as(added).bind(id.to_string()).fetch_optional(&mut *self.connection().await?).await?;
        Ok(added.map(|(person, by_assistant, at)| Added { person, by_assistant, at: at.to_jiff() }))
    }

    /// Those of these things that the assistant changed last, and for nobody in particular.
    pub async fn changed_by_assistant(&self, ids: &[Uuid]) -> Result<Vec<Uuid>> {
        let last = "select thing::uuid from (
                select distinct on (thing) thing, by_assistant and person is null as alone from (
                    select coalesce(became, was) ->> 'id' as thing, by_assistant, person, id from hub.changes
                ) changed where thing = any($1) order by thing, id desc
            ) last where alone";
        let ids: Vec<String> = ids.iter().map(Uuid::to_string).collect();
        Ok(sqlx::query_scalar(last).bind(ids).fetch_all(&mut *self.connection().await?).await?)
    }

    /// Undoes everything that somebody did at once, or does it again. It is the current [`Doer`] who does that. Returns how
    /// many rows had to stay, because somebody has changed them since. `None` if there is nothing to undo, or too much.
    pub async fn undo_deed(&self, id: Uuid) -> Result<Option<usize>> {
        self.turn_back(id, false).await
    }

    pub async fn redo_deed(&self, id: Uuid) -> Result<Option<usize>> {
        self.turn_back(id, true).await
    }

    async fn turn_back(&self, id: Uuid, again: bool) -> Result<Option<usize>> {
        // It is a deed of its own, also if somebody does more than this.
        let Some(doer) = Doer::now().map(|doer| Doer { deed: Uuid::now_v7(), ..doer }) else { return Ok(None) };
        let mut connection = self.connection().await?;
        let mut tx = connection.begin().await?;
        tell_who(&mut tx, Some(doer.clone())).await?;
        keep_all(&mut tx).await?;
        // Two at once would undo it twice.
        sqlx::query("select pg_advisory_xact_lock(hashtextextended($1::text, 0))").bind(id).execute(&mut *tx).await?;
        let by: Option<Uuid> = sqlx::query_scalar("select by_deed from hub.undone where deed = $1")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
        let what = match (again, by) {
            (false, None) => id,
            (true, Some(by)) => by,
            _ => return Ok(None),
        };
        let rows = "select tab, was::text, became::text from hub.changes where deed = $1 order by id limit $2";
        let rows: Vec<Change> = sqlx::query_as(rows).bind(what).bind(MOST_ROWS as i64 + 1).fetch_all(&mut *tx).await?;
        if rows.is_empty() || rows.len() > MOST_ROWS {
            return Ok(None);
        }
        let rows = rows.into_iter().map(without_stamps).collect();
        let recorded = Recorded { rows, ..Recorded::default() };
        let stayed = undo::undo(&mut tx, &recorded).await?;
        if stayed == recorded.rows.len() {
            // Nothing happened, so there is nothing to do again either.
            return Ok(Some(stayed));
        }
        sqlx::query("update hub.changes set undoes = $1 where deed = $2")
            .bind(id)
            .bind(doer.deed)
            .execute(&mut *tx)
            .await?;
        if again {
            sqlx::query("delete from hub.undone where deed = $1").bind(id).execute(&mut *tx).await?;
        } else {
            sqlx::query("insert into hub.undone (deed, by_deed, person) values ($1, $2, $3)")
                .bind(id)
                .bind(doer.deed)
                .bind(doer.person)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(Some(stayed))
    }

    /// Does not write down who changes these tables: what nobody would undo, and what changes by itself all the time.
    pub async fn leave_out_of_changes(&self, tables: &[&str]) -> Result<()> {
        leave_out(&mut *self.connection().await?, tables).await
    }
}

/// Writes down what happens to every table for the rest of a transaction, also to those that are left out. For something
/// that somebody deletes with all that belongs to it, and may want back.
pub async fn keep_all(tx: &mut PgConnection) -> sqlx::Result<()> {
    sqlx::query("select set_config('hub.keeps_all', 'on', true)").execute(tx).await.map(drop)
}

pub(crate) async fn leave_out(connection: &mut PgConnection, tables: &[&str]) -> Result<()> {
    sqlx::query("insert into hub.unkept (tab) select unnest($1::text[]) on conflict do nothing")
        .bind(tables)
        .execute(connection)
        .await?;
    Ok(())
}

/// When a row was changed, and how often, says nothing about what somebody wanted. Without this, nobody could undo the new
/// name of something after its color has changed.
pub(crate) fn without_stamps(change: Change) -> Change {
    let row = |text: &Option<String>| serde_json::from_str::<Map<String, Value>>(text.as_deref()?).ok();
    let (Some(mut was), Some(mut became)) = (row(&change.was), row(&change.became)) else { return change };
    let count = |row: &Map<String, Value>| row.get("version").and_then(Value::as_i64);
    let is_count = count(&was).zip(count(&became)).is_some_and(|(was, became)| became == was + 1);
    for row in [&mut was, &mut became] {
        row.retain(|column, _| !STAMPS.contains(&column.as_str()) && !(is_count && column == "version"));
    }
    let text = |row: Map<String, Value>| Some(Value::Object(row).to_string());
    Change { table: change.table, was: text(was), became: text(became) }
}

/// Tells a connection who uses it now. It may have belonged to somebody else before.
pub(crate) async fn tell_who(connection: &mut PgConnection, doer: Option<Doer>) -> sqlx::Result<()> {
    let doer = doer.map_or_else(String::new, Doer::written);
    sqlx::query("select set_config('hub.doer', $1, false)").bind(doer).execute(connection).await.map(drop)
}

/// Forgets the old ones, for as long as somebody uses the database.
pub(crate) async fn forget(pool: PgPool, in_use: Gate) {
    const EVERY: Duration = Duration::from_secs(6 * 60 * 60);
    loop {
        let using = in_use.clone().read_owned().await;
        for (table, days) in [("hub.changes", KEPT), ("hub.undone", KEPT), ("hub.activity", KEPT), ("hub.forgotten", 1)]
        {
            let forget = format!("delete from {table} where at < now() - interval '{days} days'");
            match sqlx::query(sqlx::AssertSqlSafe(forget)).execute(&pool).await {
                Err(sqlx::Error::PoolClosed) => return,
                Err(error) => tracing::warn!("Old changes cannot be forgotten yet: {error}"),
                Ok(_) => {}
            }
        }
        let origins = sqlx::query("select hub.forget_origins($1)").bind(KEPT as i32).execute(&pool).await;
        if let Err(error) = origins.as_ref().map_err(|error| error.to_string()) {
            tracing::warn!("Where old rows were from cannot be forgotten yet: {error}");
        }
        drop(using);
        tokio::time::sleep(EVERY).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_count_of_changes_is_no_change() {
        let change = |was: &str, became: &str| Change {
            table: "events".into(),
            was: Some(was.into()),
            became: Some(became.into()),
        };
        let counted = change(
            r#"{"id": 1, "notes": "a", "updated_at": "1", "version": 4}"#,
            r#"{"id": 1, "notes": "b", "updated_at": "2", "version": 5}"#,
        );
        assert_eq!(without_stamps(counted), change(r#"{"id":1,"notes":"a"}"#, r#"{"id":1,"notes":"b"}"#));
        // Somebody wrote this one.
        let written = change(r#"{"id":1,"version":4}"#, r#"{"id":1,"version":7}"#);
        assert_eq!(without_stamps(written.clone()), written);
    }
}
