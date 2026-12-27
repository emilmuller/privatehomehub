//! Where the rows of a table are known from: who has written them, and what they rest on, such as a letter.
//!
//! [`changes`](crate::changes) has every version of a row, and forgets it after a month. This is what stays: for each time
//! that somebody has written into a row, what stood in it afterwards. As long as one of these values is still there, it is
//! from there. So nobody has to keep this right: whoever changes a value or undoes that changes where it is from.
//!
//! What a row rests on is a source of the wiki that belongs to the same people, by its id. This database only knows that
//! there is one.

use jiff::Timestamp;
use jiff_sqlx::Timestamp as SqlTimestamp;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, value::RawValue};
use sqlx::{AssertSqlSafe, Connection, FromRow, PgConnection, PgPool, types::Json};
use uuid::Uuid;

use crate::{
    Doer, Home, Result,
    rooms::{Kept, until_kept},
    undo::STAMPS,
};

/// Next to the changes, and out of the way of what the AI makes.
pub(crate) const FUNCTIONS: &str = "
    create table if not exists hub.origins (
        id           bigint generated always as identity primary key,
        tab          text not null,
        key          jsonb not null,
        says         jsonb not null,
        source       uuid,
        quote        text not null default '',
        deed         uuid not null,
        person       uuid,
        by_assistant boolean not null,
        at           timestamptz not null default now()
    );
    create index if not exists origins_row on hub.origins (tab, key);
    create index if not exists origins_source on hub.origins (source) where source is not null;
    comment on table hub.origins is 'Who has written what into the rows of the tables, and which source of the wiki says so.';
    comment on column hub.origins.key is 'The columns that name the row.';
    comment on column hub.origins.says is 'What was written into the row. The value is from here for as long as it is still there.';
    create or replace function hub.key_of(tab text, line jsonb) returns jsonb language sql stable as
        $$ select hub.part(line, coalesce(hub.key_columns(tab), hub.made_key(tab))) $$;
    create or replace function hub.as_kept(line anyelement) returns jsonb language plpgsql stable
    set timezone = 'UTC' as $$
    -- A row the way hub.changes has it.
    begin
        return to_jsonb(line) - 'seen_by';
    end
    $$;
    create or replace function hub.same_row(tab text, key text) returns text language sql stable as $$
        -- A condition for the row t of a table that has this key. Null for one without a key.
        select string_agg(format('t.%1$I = (jsonb_populate_record(null::public.%2$I, %3$s)).%1$I', a.attname, tab, key), ' and ')
        from pg_index i join pg_attribute a on a.attrelid = i.indrelid and a.attnum = any(i.indkey)
        where i.indrelid = to_regclass(format('public.%I', tab)) and i.indisprimary and a.attname <> 'seen_by'
    $$;
    create or replace function hub.forget_origins(days int) returns void language plpgsql as $$
    -- Nobody can undo a change any more that is so old.
    declare
        told text;
        same text;
    begin
        for told in select distinct o.tab from hub.origins o where o.at < now() - make_interval(days => days) loop
            same := hub.same_row(told, 'o.key');
            if same is null then
                delete from hub.origins o where o.tab = told and o.at < now() - make_interval(days => days) and not exists (
                    select from hub.made_rows m, jsonb_each(o.says) e
                    where m.seen_by = o.seen_by and m.tab = o.tab and md5(m.key::text) = md5(o.key::text) and m.key = o.key
                        and m.row -> e.key = e.value);
            else
                execute format('delete from hub.origins o where o.tab = %1$L and o.at < now() - make_interval(days => $1) '
                    'and not exists (select from public.%1$I t where t.seen_by = o.seen_by and %2$s and exists ('
                    'select from jsonb_each(o.says) e where hub.as_kept(t) -> e.key = e.value))', told, same) using days;
            end if;
        end loop;
    end
    $$;
    create or replace function hub.only_from(gone uuid, stamps text[]) returns jsonb language plpgsql stable as $$
    -- The rows that rest on a source, with the values that they don't have from anywhere else, and whether these are all.
    -- Rows that were written later come first, because they can refer to earlier ones.
    declare
        one record;
        same text;
        line jsonb;
        names text[];
        resting jsonb := '[]';
    begin
        for one in select o.tab, o.key from hub.origins o where o.seen_by = hub.writes() and o.source = gone
            group by o.tab, o.key order by max(o.id) desc
        loop
            same := hub.same_row(one.tab, '$1');
            line := null;
            if same is null then
                select m.row into line from hub.made_rows m where m.seen_by = hub.writes() and m.tab = one.tab
                    and md5(m.key::text) = md5(one.key::text) and m.key = one.key;
            else
                execute format('select hub.as_kept(t) from public.%I t where %s', one.tab, same) into line using one.key;
            end if;
            continue when line is null;
            select coalesce(array_agg(e.key), '{}') into names from jsonb_each(line) e
            where exists (
                select from hub.origins o where o.seen_by = hub.writes() and o.tab = one.tab and o.key = one.key
                    and o.source = gone and o.says -> e.key = e.value
            ) and not exists (
                select from hub.origins o where o.seen_by = hub.writes() and o.tab = one.tab and o.key = one.key
                    and o.source is distinct from gone and o.says -> e.key = e.value);
            resting := resting || jsonb_build_object('tab', one.tab, 'key', one.key, 'names', names, 'is_made', same is null, 'is_all',
                not exists (select from jsonb_each(line) e
                    where e.value <> 'null' and not one.key ? e.key and e.key <> all(stamps) and e.key <> all(names)));
        end loop;
        return resting;
    end
    $$;
    create or replace function hub.let_go(resting jsonb, made boolean) returns void language plpgsql as $$
    -- Of those values, in the tables that are here.
    declare
        one record;
        same text;
        rest text;
    begin
        for one in select * from jsonb_to_recordset(resting) as f (tab text, key jsonb, names text[], is_made boolean, is_all boolean)
            where f.is_made = made
        loop
            same := hub.same_row(one.tab, '$1');
            continue when same is null;
            if one.is_all then
                execute format('delete from public.%I t where %s', one.tab, same) using one.key;
            else
                select string_agg(format('%I = null', a.attname), ', ') into rest from pg_attribute a
                where a.attrelid = to_regclass(format('public.%I', one.tab)) and a.attname::text = any(one.names)
                    and not a.attnotnull and a.attgenerated = '';
                continue when rest is null;
                execute format('update public.%I t set %s where %s', one.tab, rest, same) using one.key;
            end if;
        end loop;
    end
    $$;
    create or replace function hub.forget_source(gone uuid, resting jsonb) returns void language plpgsql as $$
    declare one record;
    begin
        for one in select * from jsonb_to_recordset(resting) as f (tab text, key jsonb, names text[], is_all boolean) loop
            if one.is_all then
                delete from hub.changes c where c.seen_by = hub.writes() and (
                    c.tab = one.tab and coalesce(c.became, c.was) @> one.key
                    or c.tab = 'hub.made_rows' and coalesce(c.became, c.was) @> jsonb_build_object('tab', one.tab, 'key', one.key));
            else
                perform hub.forget_values(one.tab, one.key, one.names);
            end if;
        end loop;
        delete from hub.origins o where o.seen_by = hub.writes() and o.source = gone;
    end
    $$;
";

/// What something rests on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rests {
    /// In the wiki of the same people.
    pub source: Uuid,
    /// The words there that say it.
    pub quote: String,
}

/// One time that somebody has written into a row, as far as that still stands there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Origin {
    pub rests_on: Option<Rests>,
    /// The columns with what was written then.
    pub columns: Vec<String>,
    /// Who did it, or for whom the assistant did it.
    pub person: Option<Uuid>,
    pub by_assistant: bool,
    pub at: Timestamp,
}

#[derive(FromRow)]
struct OriginRow {
    source: Option<Uuid>,
    quote: String,
    columns: Vec<String>,
    person: Option<Uuid>,
    by_assistant: bool,
    at: SqlTimestamp,
}

/// A row that rests on a source that goes.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Found {
    tab: String,
    key: Box<RawValue>,
    names: Vec<String>,
    /// Its table is one that the assistant has made.
    is_made: bool,
    is_all: bool,
}

/// All rows that this transaction has written, with what is in them now. Only somebody who does something writes a row,
/// see [`Doer`].
const WRITTEN: &str = "select c.tab, hub.key_of(c.tab, c.became) as key, c.became, c.was, c.id,
        row_number() over (partition by c.tab, hub.key_of(c.tab, c.became) order by c.id desc) as last
    from hub.changes c where c.deed = $1 and c.at = now() and c.became is not null";

fn in_columns(rests_on: &[Rests]) -> (Vec<Option<Uuid>>, Vec<&str>) {
    match rests_on {
        [] => (vec![None], vec![""]),
        all => all.iter().map(|one| (Some(one.source), one.quote.as_str())).unzip(),
    }
}

/// Brings over where the rows are from that came along from a database of before the first public version. This can go once
/// no such hub is left.
pub(crate) async fn bring_former(home: &Home, former: &PgPool) -> Result<()> {
    let mut former = former.acquire().await?;
    let is_there = "select to_regclass('hub.origins') is not null";
    if !sqlx::query_scalar(is_there).fetch_one(&mut *former).await? {
        return Ok(());
    }
    let all: Vec<String> =
        sqlx::query_scalar("select to_jsonb(o)::text from hub.origins o order by id").fetch_all(&mut *former).await?;
    sqlx::query(
        "insert into hub.origins (tab, key, says, source, quote, deed, person, by_assistant, at)
         select n.tab, n.key, n.says, n.source, n.quote, n.deed, n.person, n.by_assistant, n.at
         from unnest($1::text[]) f (it), jsonb_populate_record(null::hub.origins, f.it::jsonb) n
         where not exists (select from hub.origins o where o.seen_by = hub.writes() and o.deed = n.deed)",
    )
    .bind(all)
    .execute(&mut *home.in_hub().connection().await?)
    .await?;
    Ok(())
}

impl Home {
    /// Notes where everything is from that this transaction of the hub's database has written so far, at its end. After
    /// something was done in a room, that is [`into_hub`](Self::into_hub). What an app of the hub keeps says itself who added
    /// it, so that is only noted if it rests on something.
    pub async fn note_origins(&self, tx: &mut PgConnection, rests_on: &[Rests]) -> Result<()> {
        let Some(doer) = Doer::now() else { return Ok(()) };
        let mut tables: Vec<String> = sqlx::query_scalar(
            "select distinct tab from hub.changes where deed = $1 and at = now() and became is not null",
        )
        .bind(doer.deed)
        .fetch_all(&mut *tx)
        .await?;
        tables.retain(|table| !rests_on.is_empty() || !self.is_from_hub(table));
        if tables.is_empty() {
            return Ok(());
        }
        let (sources, quotes) = in_columns(rests_on);
        // Of a row that was there already, only what is different now is from here.
        let note = format!(
            "with written as ({WRITTEN}), last as (
                 select tab, key, became, (select w.was from written w where w.tab = l.tab and w.key = l.key order by w.id limit 1) as was
                 from written l where last = 1 and key is not null and tab = any($2)
             ), said as (
                 select tab, key, (
                     select jsonb_object_agg(name, value) from jsonb_each(became) as e(name, value)
                     where value <> 'null' and not key ? name and name <> all($3) and was -> name is distinct from value
                 ) as says from last
             )
             insert into hub.origins (tab, key, says, source, quote, deed, person, by_assistant)
             select tab, key, says, source, quote, $1, $6, $7 from said, unnest($4::uuid[], $5::text[]) as s(source, quote)
             where says is not null"
        );
        sqlx::query(AssertSqlSafe(note))
            .bind(doer.deed)
            .bind(&tables)
            .bind(STAMPS)
            .bind(&sources)
            .bind(&quotes)
            .bind(doer.person)
            .bind(doer.is_assistant)
            .execute(tx)
            .await?;
        Ok(())
    }

    /// If this transaction has just noted several sources, each row only keeps those that `fits` picks for what was written
    /// into it.
    pub async fn sift_origins(
        &self,
        tx: &mut PgConnection,
        fits: impl Fn(&Map<String, Value>) -> Vec<Rests>,
    ) -> Result<()> {
        let Some(doer) = Doer::now() else { return Ok(()) };
        type Noted = (Vec<i64>, Vec<Uuid>, Vec<String>, Json<Map<String, Value>>);
        let noted: Vec<Noted> = sqlx::query_as(
            "select array_agg(id), array_agg(source), array_agg(quote), says from hub.origins
             where deed = $1 and at = now() and source is not null group by tab, key, says having count(*) > 1",
        )
        .bind(doer.deed)
        .fetch_all(&mut *tx)
        .await?;
        let mut others = Vec::new();
        for (ids, sources, quotes, Json(says)) in noted {
            let fit = fits(&says);
            for (id, (source, quote)) in ids.into_iter().zip(sources.into_iter().zip(quotes)) {
                if !fit.contains(&Rests { source, quote }) {
                    others.push(id);
                }
            }
        }
        sqlx::query("delete from hub.origins where id = any($1)").bind(others).execute(tx).await?;
        Ok(())
    }

    /// Where the values of a row are from, the latest first. `row` is all of it, the way `hub.as_kept` writes it.
    pub async fn origins(&self, table: &str, row: &str) -> Result<Vec<Origin>> {
        let origins = "select * from (
                select o.source, o.quote, o.person, o.by_assistant, o.at, o.id, array(
                    select name from jsonb_each(o.says) as e(name, value) where $2::jsonb -> name = value order by name
                ) as columns
                from hub.origins o where o.tab = $1 and o.key = hub.key_of($1, $2::jsonb)
            ) o where columns <> '{}' order by id desc";
        let rows: Vec<OriginRow> =
            sqlx::query_as(origins).bind(table).bind(row).fetch_all(&mut *self.in_hub().connection().await?).await?;
        let origin = |row: OriginRow| Origin {
            rests_on: row.source.map(|source| Rests { source, quote: row.quote }),
            columns: row.columns,
            person: row.person,
            by_assistant: row.by_assistant,
            at: row.at.to_jiff(),
        };
        Ok(rows.into_iter().map(origin).collect())
    }

    /// The tables with something that rests on these sources, by the source.
    pub async fn tables_resting_on(&self, sources: &[Uuid]) -> Result<Vec<(Uuid, String)>> {
        let tables = "select distinct source, tab from hub.origins where source = any($1) order by source, tab";
        Ok(sqlx::query_as(tables).bind(sources).fetch_all(&mut *self.in_hub().connection().await?).await?)
    }

    /// Somebody has taken back what they said, or a letter is gone. What is only known from there goes too, also from the
    /// last changes.
    pub async fn let_go_of(&self, source: Uuid) -> Result<()> {
        Doer::nobody(self.without(source, true)).await
    }

    /// Somebody deletes a source, and may still want it back. So this is one of the changes that they can undo, and then it
    /// is from there again.
    pub async fn delete_known_from(&self, source: Uuid) -> Result<()> {
        self.without(source, false).await
    }

    async fn without(&self, source: Uuid, for_good: bool) -> Result<()> {
        until_kept(|| async {
            let hub = self.in_hub();
            let mut connection = hub.connection().await?;
            let found: Json<Vec<Found>> = sqlx::query_scalar("select hub.only_from($1, $2)")
                .bind(source)
                .bind(STAMPS)
                .fetch_one(&mut *connection)
                .await?;
            let here = if found.iter().any(|one| one.is_made) { self.room().await? } else { hub.clone() };
            drop(connection);
            let mut connection = here.connection().await?;
            let mut tx = connection.begin().await?;
            let begun = here.begins(&mut tx).await?;
            // First what the assistant has made, because that can refer to the rest and not the other way round.
            if for_good {
                sqlx::query("select set_config('hub.forgets', 'on', true)").execute(&mut *tx).await?;
            }
            sqlx::query("select hub.let_go($1, true)").bind(&found).execute(&mut *tx).await?;
            let hub = match for_good {
                true => here.quietly_into_hub(tx, begun).await?,
                false => here.into_hub(tx, begun).await?,
            };
            let mut hub = match hub {
                Ok(hub) => hub,
                Err(kept) => return Ok((kept, ())),
            };
            sqlx::query("select hub.let_go($1, false)").bind(&found).execute(&mut *hub).await?;
            if for_good {
                let forget = sqlx::query("select hub.forget_source($1, $2)").bind(source).bind(&found);
                forget.execute(&mut *hub).await?;
            }
            Ok((Kept::by(hub).await?, ()))
        })
        .await
    }
}
