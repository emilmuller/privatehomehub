//! Lets the database say itself when something in it changes, whoever changed it: a feature, the AI, or a program that
//! is connected to it. It also covers tables that the AI makes later.

use std::time::Duration;

use hub_live::{Live, To};
use sqlx::{PgConnection, PgPool, postgres::PgListener};

use crate::Result;

pub(crate) const CHANNEL: &str = "hub";

/// PostgreSQL leaves out what it has said already in the same transaction, so a thousand new rows are one message.
///
/// It has its own schema, to stay out of the way of what the AI makes.
const TELL: &str = "
    create schema if not exists hub;
    comment on schema hub is 'Tells the apps what has changed. Belongs to the hub.';
    create or replace function hub.tell() returns trigger language plpgsql as $$
    begin
        perform pg_notify('hub', tg_table_name);
        return null;
    end
    $$;
";

/// Every table of our own that does not speak yet.
const LISTEN_IN: &str = "
    do $$
    declare silent regclass;
    begin
        for silent in
            select c.oid from pg_class c
            where c.relnamespace = 'public'::regnamespace and c.relkind in ('r', 'p') and not c.relispartition
              and pg_has_role(c.relowner, 'usage')
              and not exists (select from pg_trigger t where t.tgrelid = c.oid and t.tgname = 'hub_tell')
        loop
            execute format(
                'create trigger hub_tell after insert or update or delete or truncate on %s '
                'for each statement execute function hub.tell()', silent);
        end loop;
    end
    $$;
";

/// Makes every table say when it changes. Call it again after new tables were made.
pub(crate) async fn give_voice(connection: &mut PgConnection) -> Result<()> {
    let there: bool =
        sqlx::query_scalar("select to_regprocedure('hub.tell()') is not null").fetch_one(&mut *connection).await?;
    if !there {
        sqlx::raw_sql(TELL).execute(&mut *connection).await?;
    }
    sqlx::raw_sql(LISTEN_IN).execute(connection).await?;
    Ok(())
}

/// Passes on what a database says with `NOTIFY` on this channel, for as long as somebody uses it. Each message is a topic.
pub async fn pass_on(pool: PgPool, channel: &str, live: Live, to: To) {
    // While a restore point is made, nobody can connect for a moment.
    const PATIENCE: Duration = Duration::from_millis(200);
    let mut listener = loop {
        match connect(&pool, channel).await {
            Ok(listener) => break listener,
            Err(sqlx::Error::PoolClosed) => return,
            Err(error) => tracing::debug!("Not listening to a database yet: {error}"),
        }
        tokio::time::sleep(PATIENCE).await;
    };
    loop {
        match listener.try_recv().await {
            Ok(Some(news)) => live.tell(to, news.payload()),
            // The connection was lost and is back. What happened in between nobody knows.
            Ok(None) => live.tell_everything(to),
            Err(sqlx::Error::PoolClosed) => return,
            Err(_) => tokio::time::sleep(PATIENCE).await,
        }
    }
}

async fn connect(pool: &PgPool, channel: &str) -> sqlx::Result<PgListener> {
    let mut listener = PgListener::connect_with(pool).await?;
    listener.listen(channel).await?;
    Ok(listener)
}
