//! Lets the database say itself when something in it changes, whoever changed it: a feature, the AI, or a program that
//! is connected to it. It also covers tables that the AI makes later.

use std::time::Duration;

use hub_live::{Live, Rows, To};
use hub_protocol::contacts::CONTACTS;
use sqlx::{PgConnection, PgPool, postgres::PgListener};
use uuid::Uuid;

use crate::{Result, changes, guests, origins, restore::Gate, undo};

/// Says which tables changed, and the other one which rows.
const TABLES: &str = "hub";
const ROWS: &str = "hub_rows";

/// Tells for each statement which table changed, and which ids its rows mention, so that whoever keeps up with single rows
/// need not read whole tables. An empty message about rows means that it could be anything.
///
/// A statement that leaves everything as it was says nothing. Otherwise a part of the hub that writes something down while
/// somebody looks, only in case it is new, would make everybody look again, and again.
///
/// What does not matter to the search is in `hub.unsearched`. If nothing else has changed, no rows are named.
///
/// PostgreSQL leaves out what it has said already in the same transaction, so a thousand new rows are one message about
/// their table. All of this has its own schema, to stay out of the way of what the AI makes.
const TELL: &str = "
    create schema if not exists hub;
    comment on schema hub is 'Tells the apps what has changed. Belongs to the hub.';
    create table if not exists hub.unsearched (
        tab text not null,
        col text not null default '*',
        primary key (tab, col)
    );
    comment on table hub.unsearched is 'Columns that cannot be found with the search, or whole tables if the column is a star.';
    create or replace function hub.tell_ids(ids text[]) returns void language plpgsql as $$
    begin
        if cardinality(ids) > 5000 then
            perform pg_notify('hub_rows', '');
        elsif ids is not null then
            -- A message can have 8000 bytes.
            for n in 0 .. (cardinality(ids) - 1) / 200 loop
                perform pg_notify('hub_rows', array_to_string(ids[n * 200 + 1 : n * 200 + 200], ','));
            end loop;
        end if;
    end
    $$;
    create or replace function hub.tell_table(silent regclass) returns void language plpgsql as $$
    declare
        called text;
        quiet text[];
        many bigint;
        ids text[];
    begin
        execute format('select count(*) from (select from %s limit 5001) r', silent) into many;
        if many = 0 then
            return;
        end if;
        select relname into called from pg_class where oid = silent;
        perform pg_notify('hub', called);
        select coalesce(array_agg(col), '{}') into quiet from hub.unsearched where tab = called;
        if '*' = any(quiet) then
            return;
        end if;
        if many > 5000 then
            perform pg_notify('hub_rows', '');
            return;
        end if;
        execute format('select array_agg(distinct it.value) from %s r, jsonb_each_text(to_jsonb(r) - $1) it '
                       'where length(it.value) = 36', silent) into ids using quiet;
        perform hub.tell_ids(ids);
    end
    $$;
    create or replace function hub.tell_rows() returns trigger language plpgsql
    security definer set search_path = pg_catalog, pg_temp as $$
    -- A guest may change a table and not read what the hub keeps about it, so this has the rights of the owner.
    declare
        quiet text[];
        touched text[];
    begin
        -- Nested, because PostgreSQL only knows the rows that this kind of statement has.
        if tg_op = 'INSERT' then
            if not exists (select from new_rows) then
                return null;
            end if;
        elsif tg_op = 'DELETE' then
            if not exists (select from old_rows) then
                return null;
            end if;
        elsif tg_op = 'UPDATE' then
            if not exists (select to_jsonb(r) from new_rows r except select to_jsonb(r) from old_rows r) then
                return null;
            end if;
        end if;
        perform pg_notify('hub', tg_table_name);
        select coalesce(array_agg(col), '{}') into quiet from hub.unsearched where tab = tg_table_name;
        if '*' = any(quiet) then
            return null;
        end if;
        if tg_op = 'INSERT' then
            select array_agg(distinct it.value) into touched
            from new_rows r, jsonb_each_text(to_jsonb(r) - quiet) it where length(it.value) = 36;
        elsif tg_op = 'DELETE' then
            select array_agg(distinct it.value) into touched
            from old_rows r, jsonb_each_text(to_jsonb(r) - quiet) it where length(it.value) = 36;
        elsif tg_op = 'UPDATE' then
            with after as (select to_jsonb(r) - quiet as r from new_rows r),
                 before as (select to_jsonb(r) - quiet as r from old_rows r),
                 different as (
                     (select r from after except select r from before) union all
                     (select r from before except select r from after)
                 )
            select array_agg(distinct it.value) into touched
            from different, jsonb_each_text(different.r) it where length(it.value) = 36;
        end if;
        if tg_op = 'TRUNCATE' then
            perform pg_notify('hub_rows', '');
        else
            perform hub.tell_ids(touched);
        end if;
        return null;
    end
    $$;
";

/// Every table of our own that does not speak yet. The AI often fills a table right after it made it, and nobody has heard of
/// those rows.
const LISTEN_IN: &str = "
    do $$
    declare silent regclass;
    begin
        -- Before, tables had a trigger that spoke after every statement, whether it changed something or not.
        if to_regprocedure('hub.tell()') is not null then
            drop function hub.tell() cascade;
        end if;
        for silent in
            select c.oid from pg_class c
            where c.relnamespace = 'public'::regnamespace and c.relkind in ('r', 'p') and not c.relispartition
              and pg_has_role(c.relowner, 'usage')
              and not exists (select from pg_trigger t where t.tgrelid = c.oid and t.tgname = 'hub_rows_added')
        loop
            execute format(
                'create trigger hub_rows_added after insert on %1$s referencing new table as new_rows '
                'for each statement execute function hub.tell_rows();'
                'create trigger hub_rows_changed after update on %1$s '
                'referencing old table as old_rows new table as new_rows '
                'for each statement execute function hub.tell_rows();'
                'create trigger hub_rows_gone after delete on %1$s referencing old table as old_rows '
                'for each statement execute function hub.tell_rows();'
                'create trigger hub_rows_emptied after truncate on %1$s '
                'for each statement execute function hub.tell_rows()', silent);
            perform hub.tell_table(silent);
        end loop;
    end
    $$;
";

/// Makes every table say when it changes. Call it again after new tables were made.
pub(crate) async fn give_voice(connection: &mut PgConnection) -> Result<()> {
    for functions in [TELL, undo::FUNCTIONS, changes::FUNCTIONS, origins::FUNCTIONS, guests::HOUSE_RULES] {
        // A hub that is newer than its database may have others.
        let bodies: Vec<_> = functions.split("$$").skip(1).step_by(2).collect();
        let same: i64 = sqlx::query_scalar(
            "select count(distinct prosrc) from pg_proc
             where pronamespace = to_regnamespace('hub') and prosrc = any($1)",
        )
        .bind(&bodies)
        .fetch_one(&mut *connection)
        .await?;
        if same < bodies.len() as i64 {
            sqlx::raw_sql(functions).execute(&mut *connection).await?;
        }
    }
    sqlx::raw_sql(LISTEN_IN).execute(&mut *connection).await?;
    sqlx::raw_sql(undo::TRIGGERS).execute(&mut *connection).await?;
    sqlx::raw_sql(changes::TRIGGERS).execute(connection).await?;
    Ok(())
}

/// Makes the search leave these columns out, or a whole table if the column is `*`.
pub(crate) async fn leave_out(connection: &mut PgConnection, table: &str, columns: &[&str]) -> Result<()> {
    sqlx::query("insert into hub.unsearched (tab, col) select $1, unnest($2::text[]) on conflict do nothing")
        .bind(table)
        .bind(columns)
        .execute(connection)
        .await?;
    Ok(())
}

/// PostgreSQL delivers messages in the order in which the transactions were finished, so this one comes after all that is
/// written already.
pub(crate) async fn send_mark(connection: &mut PgConnection, mark: Uuid) -> sqlx::Result<()> {
    sqlx::query("select pg_notify($1, $2)").bind(ROWS).bind(mark.to_string()).execute(connection).await?;
    Ok(())
}

/// Passes on what the tables say, for as long as somebody uses the database.
pub(crate) async fn listen(pool: PgPool, live: Live, to: To, in_use: Gate) {
    const PATIENCE: Duration = Duration::from_millis(200);
    const SOME_TIMES: u32 = 25;
    let mut has_missed = false;
    loop {
        // Whoever makes or brings back a restore point disconnects this first. Nobody is told to look again before that
        // is over, because until then there is nothing to see.
        let using = in_use.clone().read_owned().await;
        match connect(&pool).await {
            Ok(mut listener) => {
                // The connection was lost and is back. What happened in between nobody knows.
                if has_missed {
                    // It may be a database from before the tables could speak.
                    let mut spoke = speak(&pool).await;
                    for _ in 0..SOME_TIMES {
                        if spoke.is_ok() {
                            break;
                        }
                        tokio::time::sleep(PATIENCE).await;
                        spoke = speak(&pool).await;
                    }
                    if let Err(error) = spoke {
                        tracing::error!("Some tables cannot say when they change: {error}");
                    }
                    live.tell_everything(to);
                    live.tell_rows(Rows { of: to, ids: None });
                }
                drop(using);
                pass_on(&mut listener, &live, to).await;
                has_missed = true;
            }
            Err(sqlx::Error::PoolClosed) => return,
            Err(error) => {
                drop(using);
                tracing::debug!("Not listening to a database yet: {error}");
                tokio::time::sleep(PATIENCE).await;
            }
        }
    }
}

async fn speak(pool: &PgPool) -> Result<()> {
    give_voice(&mut *pool.acquire().await?).await
}

/// Until the connection is lost.
async fn pass_on(listener: &mut PgListener, live: &Live, to: To) {
    while let Ok(Some(news)) = listener.try_recv().await {
        if news.channel() == ROWS {
            let ids: Vec<Uuid> = news.payload().split(',').filter_map(|id| id.parse().ok()).collect();
            let ids = (!news.payload().is_empty()).then(|| ids.into());
            live.tell_rows(Rows { of: to, ids });
        } else {
            live.tell(to, news.payload());
            // The apps know everybody whom somebody can reach by one name, wherever that is written down.
            if ["people", "organizations"].contains(&news.payload()) {
                live.tell(to, CONTACTS);
            }
        }
    }
}

async fn connect(pool: &PgPool) -> sqlx::Result<PgListener> {
    let mut listener = PgListener::connect_with(pool).await?;
    // Whoever calls this has to know that something was missed.
    listener.eager_reconnect(false);
    listener.listen_all([TABLES, ROWS]).await?;
    Ok(listener)
}
