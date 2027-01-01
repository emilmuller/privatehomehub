//! Lets the database say itself when something in it changes, whoever changed it: a feature, the AI, or a program that
//! is connected to it. It also covers what is in the tables that the AI makes, see [`crate::rooms`].

use std::time::Duration;

use hub_live::{Live, Rows, To};
use hub_protocol::contacts::CONTACTS;
use sqlx::{PgConnection, PgPool, postgres::PgListener};
use uuid::Uuid;

use crate::{
    Result, changes, columns, origins,
    shared::{self, EVERYBODY},
    undo,
};

/// The first one says which tables changed, the second one in which of them only what is measured, and the last one which
/// rows.
const TABLES: &str = "hub";
const MEASURED: &str = "hub_measured";
const ROWS: &str = "hub_rows";

/// Tells for each statement which table changed, and which ids its rows mention, so that whoever keeps up with single rows
/// need not read whole tables. In front of that is who sees these rows, because one statement can be about the rows of
/// several. A message without any ids means that it could be anything.
///
/// A statement that leaves everything as it was says nothing. Otherwise a part of the hub that writes something down while
/// somebody looks, only in case it is new, would make everybody look again, and again.
///
/// What does not matter to the search is in `hub.unsearched`. If nothing else has changed, no rows are named.
///
/// What a machine writes every few seconds, such as a temperature, is in `hub.measured`. If nothing else has changed, the
/// message about the table says so, see [`Live::tell_measured`].
///
/// PostgreSQL leaves out what it has said already in the same transaction, so a thousand new rows are one message about
/// their table. All of this has its own schema, to stay out of the way of what the AI makes.
const TELL: &str = "
    comment on schema hub is 'Tells the apps what has changed. Belongs to the hub.';
    create table if not exists hub.unsearched (
        tab text not null,
        col text not null default '*',
        primary key (tab, col)
    );
    comment on table hub.unsearched is 'Columns that cannot be found with the search, or whole tables if the column is a star.';
    create table if not exists hub.measured (
        tab text not null,
        col text not null,
        primary key (tab, col)
    );
    comment on table hub.measured is 'Columns that are measured, and can be another number every few seconds.';
    create or replace function hub.say(whose uuid, what text) returns void language sql as $$
        select pg_notify('hub', whose || ' ' || what)
    $$;
    create or replace function hub.say_measured(whose uuid, what text) returns void language sql as $$
        select pg_notify('hub_measured', whose || ' ' || what)
    $$;
    create or replace function hub.say_ids(whose uuid, ids text[]) returns void language plpgsql as $$
    begin
        if cardinality(ids) > 5000 then
            perform pg_notify('hub_rows', whose || ' ');
        elsif ids is not null then
            -- A message can have 8000 bytes.
            for n in 0 .. (cardinality(ids) - 1) / 200 loop
                perform pg_notify('hub_rows', whose || ' ' || array_to_string(ids[n * 200 + 1 : n * 200 + 200], ','));
            end loop;
        end if;
    end
    $$;
    -- The columns of a table that the search leaves out. Null if it leaves out all of it.
    create or replace function hub.quiet_in(called text) returns text[] language sql stable as $$
        select case when not coalesce(bool_or(col = '*'), false) then coalesce(array_agg(col), '{}') || 'seen_by'::text end
        from hub.unsearched where tab = called
    $$;
    create or replace function hub.tell_table(silent regclass) returns void language plpgsql as $$
    declare
        called text;
        quiet text[];
        one record;
    begin
        select relname into called from pg_class where oid = silent;
        quiet := hub.quiet_in(called);
        for one in execute format('select seen_by as whose, count(*) as many from %s group by 1', silent) loop
            perform hub.say(one.whose, called);
            if quiet is not null then
                perform pg_notify('hub_rows', one.whose || ' ');
            end if;
        end loop;
    end
    $$;
    create or replace function hub.tell_rows() returns trigger language plpgsql as $$
    declare
        quiet text[] := hub.quiet_in(tg_table_name);
        measured text[] := (select array_agg(col) from hub.measured where tab = tg_table_name);
        one record;
    begin
        -- Nested, because PostgreSQL only knows the rows that this kind of statement has.
        if tg_op = 'INSERT' then
            for one in select seen_by as whose from new_rows group by 1 loop
                perform hub.say(one.whose, tg_table_name);
            end loop;
            if quiet is not null then
                for one in select r.seen_by as whose, array_agg(distinct it.value) as ids
                    from new_rows r, jsonb_each_text(to_jsonb(r) - quiet) it where length(it.value) = 36 group by 1
                loop
                    perform hub.say_ids(one.whose, one.ids);
                end loop;
            end if;
        elsif tg_op = 'DELETE' then
            for one in select seen_by as whose from old_rows group by 1 loop
                perform hub.say(one.whose, tg_table_name);
            end loop;
            if quiet is not null then
                for one in select r.seen_by as whose, array_agg(distinct it.value) as ids
                    from old_rows r, jsonb_each_text(to_jsonb(r) - quiet) it where length(it.value) = 36 group by 1
                loop
                    perform hub.say_ids(one.whose, one.ids);
                end loop;
            end if;
        elsif tg_op = 'UPDATE' then
            if measured is null then
                for one in with after as (select seen_by as whose, to_jsonb(r) as r from new_rows r),
                         before as (select seen_by as whose, to_jsonb(r) as r from old_rows r),
                         different as (
                             (select * from after except select * from before) union all
                             (select * from before except select * from after)
                         )
                    select whose from different group by 1
                loop
                    perform hub.say(one.whose, tg_table_name);
                end loop;
            else
                for one in with after as (select seen_by as whose, to_jsonb(r) as r from new_rows r),
                         before as (select seen_by as whose, to_jsonb(r) as r from old_rows r),
                         different as (
                             (select * from after except select * from before) union all
                             (select * from before except select * from after)
                         ),
                         but_measured as (
                             (select whose, r - measured from after except select whose, r - measured from before) union all
                             (select whose, r - measured from before except select whose, r - measured from after)
                         )
                    select whose, whose in (select b.whose from but_measured b) as is_more from different group by 1
                loop
                    if one.is_more then
                        perform hub.say(one.whose, tg_table_name);
                    else
                        perform hub.say_measured(one.whose, tg_table_name);
                    end if;
                end loop;
            end if;
            if quiet is not null then
                for one in with after as (select seen_by as whose, to_jsonb(r) - quiet as r from new_rows r),
                         before as (select seen_by as whose, to_jsonb(r) - quiet as r from old_rows r),
                         different as (
                             (select * from after except select * from before) union all
                             (select * from before except select * from after)
                         )
                    select d.whose, array_agg(distinct it.value) as ids
                    from different d, jsonb_each_text(d.r) it where length(it.value) = 36 group by 1
                loop
                    perform hub.say_ids(one.whose, one.ids);
                end loop;
            end if;
        end if;
        return null;
    end
    $$;
";

/// Every table of our own that does not speak yet. Somebody can have filled it right after it was made, and nobody has heard
/// of those rows.
const LISTEN_IN: &str = "
    do $$
    declare silent regclass;
    begin
        for silent in
            select c.oid from pg_class c
            where c.relnamespace = 'public'::regnamespace and c.relkind = 'r' and c.relrowsecurity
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
                'for each statement execute function hub.tell_rows()', silent);
            perform hub.tell_table(silent);
        end loop;
    end
    $$;
";

/// Makes every table say who sees what and when it changes. Call it again after new tables were made.
pub(crate) async fn give_voice(connection: &mut PgConnection) -> Result<()> {
    for functions in [TELL, columns::FUNCTIONS, undo::FUNCTIONS, changes::FUNCTIONS, origins::FUNCTIONS] {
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
    shared::share(connection).await?;
    for triggers in [LISTEN_IN, undo::TRIGGERS, changes::TRIGGERS] {
        sqlx::raw_sql(triggers).execute(&mut *connection).await?;
    }
    Ok(())
}

/// Makes the search leave these columns out and no others, or a whole table if the column is `*`.
pub(crate) async fn leave_out(connection: &mut PgConnection, table: &str, columns: &[&str]) -> Result<()> {
    let only_these = "with others as (delete from hub.unsearched where tab = $1 and col <> all($2::text[]))
        insert into hub.unsearched (tab, col) select $1, unnest($2::text[]) on conflict do nothing";
    sqlx::query(only_these).bind(table).bind(columns).execute(connection).await?;
    Ok(())
}

/// Says that these columns are measured, and no others of this table.
pub(crate) async fn measure(connection: &mut PgConnection, table: &str, columns: &[&str]) -> Result<()> {
    let only_these = "with others as (delete from hub.measured where tab = $1 and col <> all($2::text[]))
        insert into hub.measured (tab, col) select $1, unnest($2::text[]) on conflict do nothing";
    sqlx::query(only_these).bind(table).bind(columns).execute(connection).await?;
    Ok(())
}

/// PostgreSQL delivers messages in the order in which the transactions were finished, so this one comes after all that is
/// written already.
pub(crate) async fn send_mark(connection: &mut PgConnection, mark: Uuid) -> sqlx::Result<()> {
    let says = "select pg_notify($1, hub.writes() || ' ' || $2)";
    sqlx::query(says).bind(ROWS).bind(mark.to_string()).execute(connection).await?;
    Ok(())
}

/// Passes on what the tables say, for as long as somebody uses the database.
pub(crate) async fn listen(pool: PgPool, live: Live) {
    const PATIENCE: Duration = Duration::from_millis(200);
    let mut has_missed = false;
    loop {
        match connect(&pool).await {
            Ok(mut listener) => {
                // The connection was lost and is back. What happened in between nobody knows.
                if has_missed {
                    for to in everyone(&pool).await.unwrap_or_default() {
                        live.tell_everything(to);
                        live.tell_rows(Rows { of: to, ids: None });
                    }
                }
                while let Ok(Some(news)) = listener.try_recv().await {
                    pass_on(news.channel(), news.payload(), &live);
                }
                has_missed = true;
            }
            Err(sqlx::Error::PoolClosed) => return,
            Err(error) => {
                tracing::debug!("Not listening to the database yet: {error}");
                tokio::time::sleep(PATIENCE).await;
            }
        }
    }
}

/// Who hears of the rows of an audience.
pub(crate) fn to(audience: Uuid) -> To {
    if audience == EVERYBODY { To::Everyone } else { To::User(audience) }
}

async fn everyone(pool: &PgPool) -> sqlx::Result<Vec<To>> {
    let all: Vec<Uuid> = sqlx::query_scalar("select writes from hub.logins").fetch_all(pool).await?;
    Ok(all.into_iter().map(to).collect())
}

fn pass_on(channel: &str, news: &str, live: &Live) {
    let Some((whose, news)) = news.split_once(' ') else { return };
    let Ok(of) = whose.parse().map(to) else { return };
    if channel == ROWS {
        let ids: Vec<Uuid> = news.split(',').filter_map(|id| id.parse().ok()).collect();
        let ids = (!news.is_empty()).then(|| ids.into());
        live.tell_rows(Rows { of, ids });
    } else if channel == MEASURED {
        live.tell_measured(of, news);
    } else {
        live.tell(of, news);
        // The apps know everybody whom somebody can reach by one name, wherever that is written down.
        if ["people", "organizations"].contains(&news) {
            live.tell(of, CONTACTS);
        }
    }
}

async fn connect(pool: &PgPool) -> sqlx::Result<PgListener> {
    let mut listener = PgListener::connect_with(pool).await?;
    // Whoever calls this has to know that something was missed.
    listener.eager_reconnect(false);
    listener.listen_all([TABLES, MEASURED, ROWS]).await?;
    Ok(listener)
}
