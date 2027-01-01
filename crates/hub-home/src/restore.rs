//! Going back to an earlier moment.
//!
//! Every change to a row is written down, whoever or whatever made it, see [`changes`](crate::changes). So a restore point is
//! only a moment with a name, and going back to it gives each row that has changed since what it said then. Nobody has to
//! wait, and it is only about the rows that one audience sees: somebody going back in private changes nothing for the family,
//! and the family going back takes nothing private away.
//!
//! Going back is a change like all others. That's why it can be undone with the restore point that it leaves behind.

use hub_live::{Live, To};
use hub_protocol::{RestorePoint, RestorePointReason};
use jiff::{SignedDuration, Timestamp};
use jiff_sqlx::Timestamp as SqlTimestamp;
use sqlx::{Connection, FromRow, PgConnection, types::Json};
use uuid::Uuid;

use crate::{Doer, Home, HomeError, Preview, Result, announce, changes::KEPT};

/// Automatic restore points beyond this many are removed, oldest first. Ones made by people are never removed.
const KEEP_AUTOMATIC: i64 = 14;

/// The same for the ones made before changes by the AI. They are counted apart, so that a busy AI never pushes out the
/// daily ones.
const KEEP_BEFORE_AI_CHANGE: i64 = 20;

/// What apps hear when there is a new restore point or one is gone. Going back to one leaves a new one too.
pub const RESTORE_POINTS: &str = "restore_points";

/// A transaction that makes a restore point is after it, whatever PostgreSQL says about the moment.
pub(crate) const TABLES: &str = "
    create table if not exists hub.restore_points (
        id      uuid primary key default uuidv7(),
        label   text not null,
        reason  jsonb not null,
        made_at timestamptz not null default clock_timestamp(),
        moment  pg_snapshot not null default pg_current_snapshot(),
        tx      xid8 not null default pg_current_xact_id()
    );
    comment on table hub.restore_points is 'Moments that somebody can go back to. What has changed since is in hub.changes.';
";

/// Only the hub's database has them, and they need the tables that it is made of.
pub(crate) const FUNCTIONS: &str = "
    create or replace function hub.is_after(tx xid8, point hub.restore_points) returns boolean language sql stable as $$
        select tx = point.tx or not pg_visible_in_snapshot(tx, point.moment)
    $$;
    create or replace function hub.key_of_kept(tab text) returns text[] language sql stable as $$
        select case tab when 'hub.made' then array['one'] when 'hub.made_rows' then array['n'] else hub.key_columns(tab) end
    $$;
    -- Goes back for whoever is connected, and does nothing to the rows of others that wouldn't happen anyway when something
    -- is deleted. Returns how many rows are different now.
    create or replace function hub.go_back(id uuid, deed uuid, person uuid, whose uuid) returns bigint language plpgsql security definer
        set search_path = public, pg_temp set timezone = 'UTC' as $$
    #variable_conflict use_column
    declare
        point hub.restore_points;
        one record;
        names text;
        key text;
        same text;
        news text;
        nothing text;
        done bigint;
        count bigint := 0;
    begin
        if whose is distinct from (hub.login(session_user)).writes then
            raise insufficient_privilege;
        end if;
        select * into strict point from hub.restore_points p where p.id = go_back.id and p.seen_by = whose;
        create temp table hub_since on commit drop as
            select c.id, c.tab, c.deed, c.undoes, c.was, c.became, hub.key_of_kept(c.tab) as key from hub.changes c
            where c.seen_by = whose and c.tx >= pg_snapshot_xmin(point.moment) and hub.is_after(c.tx, point)
              and not hub.is_from_elsewhere(whose, c.tab, coalesce(c.became, c.was));
        -- What each row said then. The first time that something happens to it, that is what it said before.
        create temp table hub_back on commit drop as
            select tab, key, (array_agg(was order by id))[1] as was from (
                select id, tab, hub.part(was, key) as key, was from pg_temp.hub_since where key is not null and was is not null
                union all
                select id, tab, hub.part(became, key), null from pg_temp.hub_since
                where key is not null and became is not null and hub.part(was, key) is distinct from hub.part(became, key)
            ) event group by tab, key;
        delete from pg_temp.hub_back b where to_regclass(case when b.tab like 'hub.%' then b.tab else format('public.%I', b.tab) end) is null;
        create temp table hub_tables on commit drop as
            select tab, to_regclass(case when tab like 'hub.%' then tab else format('public.%I', tab) end) as name
            from pg_temp.hub_back group by tab;
        set constraints all deferred;
        for one in select * from pg_temp.hub_tables loop
            select string_agg(format('t.%1$I = r.%1$I', n), ' and ') into same from unnest(hub.key_of_kept(one.tab)) n;
            execute format('delete from %1$s t using pg_temp.hub_back b, jsonb_populate_record(null::%1$s, b.key) r '
                'where b.tab = $1 and b.was is null and t.seen_by = $2 and %2$s', one.name, same) using one.tab, whose;
            get diagnostics done = row_count;
            count := count + done;
        end loop;
        -- A row can be from before a column was there.
        for one in select t.tab, t.name, b.columns from pg_temp.hub_tables t
            join (select distinct tab, array(select jsonb_object_keys(was)) as columns from pg_temp.hub_back where was is not null) b
                using (tab)
        loop
            select string_agg(quote_ident(a.attname), ', '), string_agg(format('r.%I', a.attname), ', '),
                    'update set ' || string_agg(format('%1$I = excluded.%1$I', a.attname), ', ')
                        filter (where a.attname <> all(hub.key_of_kept(one.tab))) || ' where t.seen_by = $2'
                into names, news, nothing
            from pg_attribute a where a.attrelid = one.name and a.attnum > 0 and not a.attisdropped and a.attgenerated = ''
                and a.attname = any(one.columns);
            select string_agg(quote_ident(a.attname), ', ') into key from pg_index i
            join pg_attribute a on a.attrelid = i.indrelid and a.attnum = any(i.indkey)
            where i.indrelid = one.name and i.indisprimary;
            execute format('insert into %1$s as t (seen_by, %2$s) overriding system value '
                'select $2, %3$s from pg_temp.hub_back b, jsonb_populate_record(null::%1$s, b.was) r '
                'where b.tab = $1 and array(select jsonb_object_keys(b.was)) = $3 '
                'on conflict (%4$s) do %5$s', one.name, names, news, key, coalesce(nothing, 'nothing'))
                using one.tab, whose, one.columns;
            get diagnostics done = row_count;
            count := count + done;
        end loop;
        -- Whoever fills a table that is gone again hears of it, and makes it again with its rows.
        delete from hub.made_rows r where r.seen_by = whose and exists (select from pg_temp.hub_tables where tab = 'hub.made')
            and not exists (select from hub.made m, jsonb_array_elements(m.shape -> 'tables') t
                where m.seen_by = whose and t ->> 'name' = r.tab);
        -- Something that these rows refer to can be gone for good, because it belonged to others.
        loop
            done := 0;
            for one in
                select t.tab, t.name, f.confrelid::regclass as parent, f.confdeltype = 'n' as is_emptied,
                    (select string_agg(format('t.%I is not null', a.attname), ' and ') from pg_attribute a
                     where a.attrelid = f.conrelid and a.attnum = any(f.conkey)) as refers,
                    (select string_agg(format('%I = null', a.attname), ', ') from pg_attribute a
                     where a.attrelid = f.conrelid and a.attnum = any(f.conkey)) as empty,
                    (select string_agg(format('p.%I = t.%I', b.attname, a.attname), ' and ')
                     from unnest(f.conkey, f.confkey) k (ours, theirs)
                     join pg_attribute a on a.attrelid = f.conrelid and a.attnum = k.ours
                     join pg_attribute b on b.attrelid = f.confrelid and b.attnum = k.theirs) as matches,
                    (select string_agg(format('t.%1$I = r.%1$I', n), ' and ') from unnest(hub.key_of_kept(t.tab)) n) as same
                from pg_temp.hub_tables t join pg_constraint f on f.conrelid = t.name and f.contype = 'f'
            loop
                execute format(case when one.is_emptied then 'update %1$s t set %2$s' else 'delete from %1$s t using' end
                    || case when one.is_emptied then ' from ' else ' ' end
                    || 'pg_temp.hub_back b, jsonb_populate_record(null::%1$s, b.key) r where b.tab = $1 and b.was is not null '
                       'and t.seen_by = $2 and %3$s and %4$s and not exists (select from %5$s p where %6$s)',
                    one.name, one.empty, one.same, one.refers, one.parent, one.matches) using one.tab, whose;
                get diagnostics news = row_count;
                done := done + news::bigint;
            end loop;
            exit when done = 0;
        end loop;
        -- What somebody did since is undone, and what was only undone since is done again.
        delete from hub.undone u where u.seen_by = whose and hub.is_after(u.tx, point) and u.deed not in (select s.deed from pg_temp.hub_since s where s.deed is not null);
        insert into hub.undone (seen_by, deed, by_deed, person)
            select distinct whose, s.deed, go_back.deed, go_back.person from pg_temp.hub_since s
            where s.deed is not null and s.undoes is null
            on conflict do nothing;
        return count;
    end
    $$;
    -- Forgets changes that nobody can undo any more. A restore point only needs the first one of each row since.
    create or replace function hub.forget_changes(days int) returns void language plpgsql as $$
    begin
        delete from hub.restore_points p
        where p.made_at < now() - make_interval(days => days) and p.reason in ('\"automatic\"', '\"before_ai_change\"');
        with old as (
            select c.id, c.seen_by, c.tab, c.tx, c.was, c.became, hub.part(coalesce(c.was, c.became), hub.key_of_kept(c.tab)) as key
            from hub.changes c where c.at < now() - make_interval(days => days)
        ), needed as (
            select o.id, row_number() over (partition by p.id, o.tab, o.key order by o.id) as nth
            from old o join hub.restore_points p on p.seen_by = o.seen_by and hub.is_after(o.tx, p) where o.key is not null
        )
        delete from hub.changes c using old o where o.id = c.id and c.id not in (select n.id from needed n where nth = 1);
        update hub.changes set deed = null, person = null where deed is not null and at < now() - make_interval(days => days);
    end
    $$;
";

/// The restore points of one audience. Cheap to clone.
#[derive(Clone)]
pub struct RestorePoints {
    home: Home,
    live: Live,
    /// Who hears of them.
    to: To,
}

#[derive(FromRow)]
struct Point {
    id: Uuid,
    label: String,
    reason: Json<RestorePointReason>,
    made_at: SqlTimestamp,
    size_bytes: i64,
}

const LIST: &str = "select p.id, p.label, p.reason, p.made_at,
        (select coalesce(sum(pg_column_size(c.*)), 0) from hub.changes c
         where c.seen_by = p.seen_by and c.tx >= pg_snapshot_xmin(p.moment) and hub.is_after(c.tx, p))::bigint as size_bytes
    from hub.restore_points p where p.seen_by = hub.writes() order by p.made_at desc";

/// Whether anything has changed since the latest restore point, apart from what the hub looks up again.
const IS_NEW: &str = "select coalesce((select exists (select from hub.changes c
         where c.seen_by = p.seen_by and c.tx >= pg_snapshot_xmin(p.moment) and hub.is_after(c.tx, p)
             and c.tab not in (select tab from hub.unkept))
     from hub.restore_points p where p.seen_by = hub.writes() order by p.made_at desc limit 1), true)";

impl RestorePoints {
    pub fn new(home: &Home, live: &Live) -> Self {
        Self { home: home.clone(), live: live.clone(), to: announce::to(home.audience()) }
    }

    /// Newest first. How big one is says how much has changed since.
    pub async fn list(&self) -> Result<Vec<RestorePoint>> {
        let points: Vec<Point> = sqlx::query_as(LIST).fetch_all(&mut *self.home.connection().await?).await?;
        let points = points.into_iter().map(|point| RestorePoint {
            id: point.id,
            label: point.label,
            reason: point.reason.0,
            created_at: point.made_at.to_jiff(),
            size_bytes: point.size_bytes,
        });
        Ok(points.collect())
    }

    pub async fn create(&self, label: &str, reason: RestorePointReason) -> Result<RestorePoint> {
        let id = add(&mut *self.home.connection().await?, label, reason).await?;
        self.live.tell(self.to, RESTORE_POINTS);
        self.one(id).await
    }

    async fn one(&self, id: Uuid) -> Result<RestorePoint> {
        self.list().await?.into_iter().find(|point| point.id == id).ok_or(HomeError::NoSuchRestorePoint)
    }

    /// Whether something has changed since the latest one, and nothing has the last of this kind for so long.
    async fn is_due(&self, reasons: &[RestorePointReason], age: SignedDuration) -> Result<bool> {
        let mut connection = self.home.connection().await?;
        let last: Option<SqlTimestamp> = sqlx::query_scalar(
            "select max(made_at) from hub.restore_points where seen_by = hub.writes() and ($1::jsonb = '[]' or $1 @> reason)",
        )
        .bind(Json(reasons))
        .fetch_one(&mut *connection)
        .await?;
        if last.is_some_and(|last| Timestamp::now().duration_since(last.to_jiff()) < age) {
            return Ok(false);
        }
        Ok(sqlx::query_scalar(IS_NEW).fetch_one(&mut *connection).await?)
    }

    /// Makes an automatic restore point if the newest one is older than `age` and something changed since.
    pub async fn create_if_due(&self, age: SignedDuration) -> Result<Option<RestorePoint>> {
        match self.is_due(&[], age).await? {
            true => self.create("Daily", RestorePointReason::Automatic).await.map(Some),
            false => Ok(None),
        }
    }

    /// Makes a restore point before the AI changes something, unless there is one from the last few minutes.
    ///
    /// One change often consists of many small ones. The point before the first of them is the one worth keeping.
    pub async fn create_before_ai_change(&self, label: &str) -> Result<Option<RestorePoint>> {
        const SAME_CHANGE: SignedDuration = SignedDuration::from_mins(5);
        match self.is_due(&[RestorePointReason::BeforeAiChange], SAME_CHANGE).await? {
            true => self.create(label, RestorePointReason::BeforeAiChange).await.map(Some),
            false => Ok(None),
        }
    }

    /// Goes back to it. What there is now becomes a restore point itself, which is returned.
    pub async fn restore(&self, id: Uuid) -> Result<RestorePoint> {
        const TRIES: u32 = 5;
        let doer = Doer::now();
        // The rows that change are nobody's deed. What people did since is undone together.
        let replaced = Doer::nobody(Preview::none(async {
            let mut tried = 1;
            loop {
                match self.go_back(id, doer.as_ref()).await {
                    Err(HomeError::Database(error)) if tried < TRIES && crate::moving::is_overtaken(&error) => {
                        tried += 1
                    }
                    replaced => return replaced,
                }
            }
        }))
        .await?;
        self.live.tell(self.to, RESTORE_POINTS);
        self.live.tell(self.to, crate::changes::CHANGES);
        self.one(replaced).await
    }

    async fn go_back(&self, id: Uuid, doer: Option<&Doer>) -> Result<Uuid> {
        let mut connection = self.home.connection().await?;
        let mut tx = connection.begin_with("begin isolation level repeatable read").await?;
        let label: Option<String> =
            sqlx::query_scalar("select label from hub.restore_points where id = $1 and seen_by = hub.writes()")
                .bind(id)
                .fetch_optional(&mut *tx)
                .await?;
        let label = format!("Before restoring “{}”", label.ok_or(HomeError::NoSuchRestorePoint)?);
        let replaced = add(&mut tx, &label, RestorePointReason::BeforeRestore).await?;
        sqlx::query("select hub.go_back($1, $2, $3, hub.writes())")
            .bind(id)
            .bind(Uuid::now_v7())
            .bind(doer.and_then(|doer| doer.person))
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(replaced)
    }

    pub async fn delete(&self, id: Uuid) -> Result<()> {
        let gone = sqlx::query("delete from hub.restore_points where id = $1")
            .bind(id)
            .execute(&mut *self.home.connection().await?)
            .await?;
        if gone.rows_affected() == 0 {
            return Err(HomeError::NoSuchRestorePoint);
        }
        self.live.tell(self.to, RESTORE_POINTS);
        Ok(())
    }
}

async fn add(connection: &mut PgConnection, label: &str, reason: RestorePointReason) -> Result<Uuid> {
    let id = sqlx::query_scalar("insert into hub.restore_points (label, reason) values ($1, $2) returning id")
        .bind(label)
        .bind(Json(reason))
        .fetch_one(&mut *connection)
        .await?;
    for (reason, keep) in
        [(RestorePointReason::Automatic, KEEP_AUTOMATIC), (RestorePointReason::BeforeAiChange, KEEP_BEFORE_AI_CHANGE)]
    {
        let old = "delete from hub.restore_points where id in (
            select id from hub.restore_points where reason = $1 and seen_by = hub.writes() order by made_at desc offset $2)";
        sqlx::query(old).bind(Json(reason)).bind(keep).execute(&mut *connection).await?;
    }
    Ok(id)
}

/// Forgets what nobody can go back to or undo any more.
pub(crate) async fn forget(connection: &mut PgConnection) -> sqlx::Result<()> {
    sqlx::query("select hub.forget_changes($1)").bind(KEPT as i32).execute(connection).await.map(drop)
}
