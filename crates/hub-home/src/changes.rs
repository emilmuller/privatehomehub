//! What has changed lately, whatever tables it is in: so that everybody can see who did what and undo it, and so that
//! somebody can go back to an earlier moment, see [`restore`](crate::restore).
//!
//! A trigger on every table writes down each row before and after a change, in the same transaction, for whoever sees that
//! row. So what is private stays private, and nothing can change without being written down. It is forgotten after [`KEPT`]
//! days. What somebody does is a deed, see [`Doer`]. The rest is what the hub does by itself, which nobody has to undo.

use std::{collections::HashMap, time::Duration};

use jiff::Timestamp;
use jiff_sqlx::Timestamp as SqlTimestamp;
use serde_json::{Map, Value};
use sqlx::{Connection, FromRow, PgConnection, PgPool, Postgres, pool::PoolConnection};
use uuid::Uuid;

use crate::{
    Doer, Home, HomeError, Result, restore,
    rooms::{Kept, until_kept},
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
        tx           xid8 not null default pg_current_xact_id(),
        deed         uuid,
        at           timestamptz not null default now(),
        person       uuid,
        by_assistant boolean not null default false,
        home         text,
        tab          text not null,
        was          jsonb,
        became       jsonb,
        undoes       uuid
    );
    create index if not exists changes_deed on hub.changes (deed) where deed is not null;
    create index if not exists changes_at on hub.changes (at);
    create index if not exists changes_tx on hub.changes (tx);
    comment on table hub.changes is
        'Every row that has changed in the last 30 days, before and after. Rows with the same deed were changed together. The person is who did it, or for whom the assistant did it. People see them on the page Activity. The hub writes it.';
    comment on column hub.changes.deed is 'What was done together. Empty for what the hub did by itself.';
    comment on column hub.changes.undoes is 'Set if this only undid that deed, or did it again.';
    comment on column hub.changes.home is 'What their home is called, if it was somebody in another one.';
    create table if not exists hub.undone (
        seen_by uuid not null default hub.writes(),
        deed    uuid not null,
        by_deed uuid not null,
        person  uuid,
        at      timestamptz not null default now(),
        tx      xid8 not null default pg_current_xact_id(),
        primary key (seen_by, deed)
    );
    comment on table hub.undone is 'The deeds in hub.changes that are undone, and the ones that did it.';
    create table if not exists hub.unkept (tab text primary key);
    comment on table hub.unkept is 'Tables whose changes are nobody''s deed.';
    create table if not exists hub.from_elsewhere (
        seen_by uuid not null default hub.writes(),
        tab     text not null,
        kind    text not null default '',
        primary key (seen_by, tab, kind)
    );
    comment on table hub.from_elsewhere is
        'Tables, and kinds of entities, that only follow what something else says, such as a lamp. Going back to a restore point leaves them as they are, and hub.changes only has what somebody does with them.';
    create or replace function hub.is_from_elsewhere(whose uuid, tab text, said jsonb) returns boolean
        language sql stable security definer set search_path = pg_catalog, pg_temp as $$
        select exists (select from hub.from_elsewhere f where case when is_from_elsewhere.tab like 'hub.%'
            then is_from_elsewhere.tab = 'hub.made_rows' and f.seen_by = whose and f.tab = said ->> 'tab'
            else f.seen_by = '00000000-0000-0000-0000-000000000000' and f.tab = is_from_elsewhere.tab
                and f.kind in ('', said ->> 'kind') end)
    $$;
    create or replace function hub.keep_row() returns trigger language plpgsql set timezone = 'UTC' as $$
    declare
        doer text[] := string_to_array(nullif(current_setting('hub.doer', true), ''), ' ');
        was jsonb := case when tg_op <> 'INSERT' then to_jsonb(old) end;
        became jsonb := case when tg_op <> 'DELETE' then to_jsonb(new) end;
        saw uuid := was ->> 'seen_by';
        sees uuid := became ->> 'seen_by';
        called text := case when tg_table_schema = 'hub' then 'hub.' else '' end || tg_table_name;
        whose uuid;
    begin
        if was = became or current_setting('hub.forgets', true) = 'on' then
            return null;
        end if;
        -- What an assistant has made is written down in better words by whoever keeps it.
        if doer is not null and (tg_table_schema = 'hub' or coalesce(current_setting('hub.keeps_all', true), '') <> 'on'
            and exists (select from hub.unkept u where u.tab = tg_table_name))
        then
            doer := null;
        end if;
        -- A sensor says something new all the time.
        if doer is null and called <> 'entities' and hub.is_from_elsewhere(coalesce(sees, saw), called, coalesce(became, was)) then
            return null;
        end if;
        -- For those who don't see it any more it is gone, and the others learn nothing about before.
        foreach whose in array case when saw <> sees then array[saw, sees] else array[coalesce(sees, saw)] end loop
            insert into hub.changes (seen_by, deed, person, by_assistant, home, tab, was, became)
            values (whose, doer[1]::uuid, nullif(doer[2], 'nobody')::uuid, coalesce(doer[3] = 'assistant', false),
                    nullif(array_to_string(doer[4:], ' '), ''),
                    called,
                    case when whose = saw then was - 'seen_by' end, case when whose = sees then became - 'seen_by' end);
            if doer is not null then
                perform hub.say(whose, 'changes');
            end if;
        end loop;
        return null;
    end
    $$;
";

pub(crate) const TRIGGERS: &str = "
    do $$
    declare silent regclass;
    begin
        for silent in
            select c.oid from pg_class c
            where (c.relnamespace = 'public'::regnamespace or c.oid in (to_regclass('hub.made'), to_regclass('hub.made_rows')))
              and c.relkind = 'r' and c.relrowsecurity and pg_has_role(c.relowner, 'usage')
              and not exists (select from pg_trigger t where t.tgrelid = c.oid and t.tgname = 'hub_rows_kept')
        loop
            execute format('create trigger hub_rows_kept after insert or update or delete on %s for each row '
                'execute function hub.keep_row()', silent);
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
        from hub.changes where deed is not null and undoes is null and ($3::uuid[] is null or deed = any($3))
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
             left join (select person, by_assistant, at from hub.changes
                        where deed is not null and was is null and became ->> 'id' = $1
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
                    where deed is not null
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
        let mut guard = self.in_hub().connection().await?;
        let mut guard = guard.begin().await?;
        // Two at once would undo it twice.
        sqlx::query("select pg_advisory_xact_lock(hashtextextended($1::text, 0))")
            .bind(id)
            .execute(&mut *guard)
            .await?;
        let by: Option<Uuid> = sqlx::query_scalar("select by_deed from hub.undone where deed = $1")
            .bind(id)
            .fetch_optional(&mut *guard)
            .await?;
        let what = match (again, by) {
            (false, None) => id,
            (true, Some(by)) => by,
            _ => return Ok(None),
        };
        const ROWS_OF: &str =
            "select tab, was::text, became::text from hub.changes where deed = $1 order by id limit $2";
        let mut rows: Vec<Change> =
            sqlx::query_as(ROWS_OF).bind(what).bind(MOST_ROWS as i64 + 1).fetch_all(&mut *guard).await?;
        // Somebody went back to a restore point, which undid more than this.
        let is_from_before = again && rows.is_empty();
        if is_from_before {
            rows = sqlx::query_as(ROWS_OF).bind(id).bind(MOST_ROWS as i64 + 1).fetch_all(&mut *guard).await?;
        }
        if rows.is_empty() || rows.len() > MOST_ROWS {
            return Ok(None);
        }
        let mut recorded = Recorded { rows: rows.into_iter().map(without_stamps).collect(), ..Recorded::default() };
        if is_from_before {
            recorded = recorded.turned_around();
        }
        let home = self.with_all(&recorded.rows).await?;
        let turned: Result<usize> = doer
            .does(until_kept(|| async {
                let mut connection = home.connection().await?;
                let mut tx = connection.begin().await?;
                let begun = home.begins(&mut tx).await?;
                keep_all(&mut tx).await?;
                let stayed = undo::undo(&mut tx, &recorded).await?;
                if stayed == recorded.rows.len() {
                    // Nothing happened, so there is nothing to do again either.
                    return Ok((Kept::Yes, stayed));
                }
                let mut hub = match home.into_hub(tx, begun).await? {
                    Ok(hub) => hub,
                    Err(kept) => return Ok((kept, stayed)),
                };
                let turns = sqlx::query("update hub.changes set undoes = $1 where deed = $2").bind(id).bind(doer.deed);
                turns.execute(&mut *hub).await?;
                let mark = match again {
                    true => sqlx::query("delete from hub.undone where deed = $1").bind(id),
                    false => sqlx::query("insert into hub.undone (deed, by_deed, person) values ($1, $2, $3)")
                        .bind(id)
                        .bind(doer.deed)
                        .bind(doer.person),
                };
                mark.execute(&mut *hub).await?;
                Ok((Kept::by(hub).await?, stayed))
            }))
            .await;
        turned.map(Some)
    }

    /// Undoes what was recorded here. Returns how many changes had to stay, because somebody has changed the same things
    /// since.
    pub async fn put_back(&self, recorded: &Recorded) -> Result<usize> {
        let has_new = !(recorded.tables.is_empty() && recorded.columns.is_empty());
        let home = if has_new { self.room().await? } else { self.with_all(&recorded.rows).await? };
        until_kept(|| async {
            let mut connection = home.connection().await?;
            let mut tx = connection.begin().await?;
            let begun = home.begins(&mut tx).await?;
            let stayed = undo::undo(&mut tx, recorded).await?;
            Ok((home.keeps(tx, begun).await?, stayed))
        })
        .await
    }

    /// Does not write down who changes these tables: what nobody would undo, and what changes by itself all the time.
    pub async fn leave_out_of_changes(&self, tables: &[&str]) -> Result<()> {
        self.unkept.write().extend(tables.iter().map(|table| (*table).to_owned()));
        if self.is_owner() {
            sqlx::query("insert into hub.unkept (tab) select unnest($1::text[]) on conflict do nothing")
                .bind(tables)
                .execute(&mut *self.connection().await?)
                .await?;
        }
        Ok(())
    }

    /// Says that these tables and kinds of entities only follow what something else says, such as a lamp or the books of the
    /// files. Going back to a restore point leaves them as they are, and only what somebody does with them is written down.
    pub async fn follows_elsewhere(&self, tables: &[&str], kinds: &[&str]) -> Result<()> {
        sqlx::query(
            "insert into hub.from_elsewhere (tab, kind)
             select tab, '' from unnest($1::text[]) tab union all select 'entities', kind from unnest($2::text[]) kind
             on conflict do nothing",
        )
        .bind(tables)
        .bind(kinds)
        .execute(&mut *self.connection().await?)
        .await?;
        Ok(())
    }

    /// The opposite, once nothing fills these tables any more.
    pub async fn follows_no_longer(&self, tables: &[&str]) -> Result<()> {
        let query = sqlx::query("delete from hub.from_elsewhere where seen_by = hub.writes() and tab = any($1)");
        query.bind(tables).execute(&mut *self.connection().await?).await?;
        Ok(())
    }

    /// Whether a feature has said that nobody has to undo what changes in this table.
    pub fn is_left_out_of_changes(&self, table: &str) -> bool {
        self.unkept.read().contains(table)
    }
}

/// Writes down what happens to every table for the rest of a transaction, also to those that are left out. For something
/// that somebody deletes with all that belongs to it, and may want back.
pub async fn keep_all(tx: &mut PgConnection) -> sqlx::Result<()> {
    sqlx::query("select set_config('hub.keeps_all', 'on', true)").execute(tx).await.map(drop)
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
pub(crate) async fn tell_who(connection: &mut PoolConnection<Postgres>, doer: Option<Doer>) -> sqlx::Result<()> {
    let doer = doer.map_or_else(String::new, Doer::written);
    // Most often, nobody is behind it, as with one that is new.
    if connection.note().unwrap_or_default() == doer {
        return Ok(());
    }
    // Nobody knows what it has heard if this ends early.
    connection.set_note(Some("?".into()));
    sqlx::query("select set_config('hub.doer', $1, false)").bind(&doer).execute(&mut **connection).await?;
    connection.set_note(Some(doer.into()));
    Ok(())
}

/// Tells a transaction whose it is, and only that.
pub(crate) async fn tell_whose(transaction: &mut PgConnection, doer: Option<Doer>) -> sqlx::Result<()> {
    let doer = doer.map_or_else(String::new, Doer::written);
    sqlx::query("select set_config('hub.doer', $1, true)").bind(doer).execute(transaction).await.map(drop)
}

/// Forgets the old ones, for as long as somebody uses the database.
pub(crate) async fn forget(pool: PgPool) {
    const EVERY: Duration = Duration::from_secs(6 * 60 * 60);
    loop {
        match forget_now(&pool).await {
            Err(HomeError::Database(sqlx::Error::PoolClosed)) => return,
            Err(error) => tracing::warn!("Old changes cannot be forgotten yet: {error}"),
            Ok(()) => {}
        }
        tokio::time::sleep(EVERY).await;
    }
}

async fn forget_now(pool: &PgPool) -> Result<()> {
    let mut connection = pool.acquire().await?;
    restore::forget(&mut connection).await?;
    for (table, days) in [("hub.undone", KEPT), ("hub.activity", KEPT), ("hub.forgotten", KEPT)] {
        let forget = format!("delete from {table} where at < now() - interval '{days} days'");
        sqlx::query(sqlx::AssertSqlSafe(forget)).execute(&mut *connection).await?;
    }
    sqlx::query("select hub.forget_origins($1)").bind(KEPT as i32).execute(&mut *connection).await?;
    Ok(())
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
