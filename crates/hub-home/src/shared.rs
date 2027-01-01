//! The hub's database has every table once, and each row says who can see it, in `seen_by`: everybody at home, one account, or a
//! circle. The hub's own code works in it with a login for one audience. Row-level security makes sure that this login meets
//! nothing else, also if a query forgets to ask.
//!
//! A feature makes its tables without knowing about this. [`share`] adds what is missing, whenever there are new ones:
//!
//! - The column `seen_by`, which is filled in with the audience of the login.
//! - Keys that are not an id are only unique for one audience. Otherwise somebody would learn from an error what others have,
//!   and only one person could have a list called `tasks`. A query says so: `on conflict (seen_by, kind)`. If the id of a thing
//!   is the key of what somebody notes about it, each audience notes something of its own, and the migration has to name the
//!   key: `primary key (seen_by, place)`.
//! - A trigger that notes which rows have changed, for the [rooms](crate::rooms).
//!
//! [`unshare`] takes all of that away again, for a database that only one audience ever uses.

use hub_postgres::{quote_name, quote_text};
use sqlx::{AssertSqlSafe, FromRow, PgConnection};
use uuid::Uuid;

use crate::Result;

/// Who sees what everybody at home sees.
pub const EVERYBODY: Uuid = Uuid::nil();

/// Which login sees what, and what has changed. `hub.begun` says which feature has had its first rows for an audience.
const WHO: &str = "
    create schema if not exists hub;
    grant usage on schema hub to public;
    create table if not exists hub.logins (
        login name primary key,
        writes uuid not null,
        reads uuid[] not null,
        knows uuid[] not null default '{$everybody}'
    );
    comment on column hub.logins.knows is 'Whose things this audience can say more about, see hub.know.';
    create table if not exists hub.touched (
        n bigint generated always as identity primary key,
        tx xid8 not null default pg_current_xact_id(),
        at timestamptz not null default now(),
        tab text not null,
        key jsonb not null,
        was_seen_by uuid,
        seen_by uuid
    );
    create index if not exists touched_tx on hub.touched (tx);
    -- Whoever owns the tables can do something as somebody else, and that counts. Nobody else can.
    create or replace function hub.login(who name) returns hub.logins language sql stable security definer
        set search_path = pg_catalog, pg_temp as
        $$ select l from hub.logins l where l.login = who and pg_has_role(session_user, who, 'set') $$;
    create or replace function hub.reads() returns uuid[] language sql stable as
        $$ select coalesce((hub.login(current_user)).reads, '{}') $$;
    create or replace function hub.knows() returns uuid[] language sql stable as
        $$ select coalesce((hub.login(current_user)).knows, '{}') $$;
    create or replace function hub.writes() returns uuid language sql stable as
        $$ select (hub.login(current_user)).writes $$;
    create table if not exists hub.begun (
        seen_by uuid not null default hub.writes(),
        feature text not null,
        primary key (seen_by, feature)
    );
    create table if not exists hub.known (
        seen_by uuid not null default hub.writes(),
        id uuid not null,
        primary key (seen_by, id)
    );
    create or replace function hub.known_ids() returns uuid[] language sql stable as
        $$ select coalesce(array_agg(id), '{}') from hub.known where seen_by = any(hub.reads()) $$;
    -- With the names of the columns that make up the key.
    create or replace function hub.touch() returns trigger language plpgsql security definer
        set search_path = pg_catalog, pg_temp as $$
    declare
        was jsonb := case when tg_op <> 'INSERT' then to_jsonb(old) end;
        became jsonb := case when tg_op <> 'DELETE' then to_jsonb(new) end;
        was_key jsonb;
        key jsonb;
        tab text := case when tg_table_schema <> 'public' then tg_table_schema || '.' else '' end || tg_table_name;
    begin
        if was = became then
            return null;
        end if;
        -- Nobody can say which row it is without a key.
        select coalesce(jsonb_object_agg(k, was -> k), '{}'), coalesce(jsonb_object_agg(k, became -> k), '{}')
            into was_key, key from unnest(tg_argv) k;
        if was is not null and (became is null or was_key <> key) then
            insert into hub.touched (tab, key, was_seen_by) values (tab, was_key, (was ->> 'seen_by')::uuid);
        end if;
        if became is not null then
            insert into hub.touched (tab, key, was_seen_by, seen_by)
            values (tab, key, (was ->> 'seen_by')::uuid, (became ->> 'seen_by')::uuid);
        end if;
        return null;
    end
    $$;
    -- What has become visible since, of what this login could or can see.
    create or replace function hub.touched_since(since pg_snapshot, who name default current_user) returns table (tab text, key jsonb)
        language sql stable security definer set search_path = pg_catalog, pg_temp as $$
        select distinct t.tab, t.key from hub.touched t, hub.login(who) l
        where t.tx >= pg_snapshot_xmin(since) and not pg_visible_in_snapshot(t.tx, since)
          and (t.was_seen_by = any(l.reads) or t.seen_by = any(l.reads)
               or t.tab in ('entities', 'people', 'organizations')
                   and (t.was_seen_by = any(l.knows) or t.seen_by = any(l.knows)))
    $$;
    insert into hub.logins values (session_user, '$everybody', '{$everybody}') on conflict do nothing;
";

/// What is about the whole database, and not about anybody's rows.
const NOBODYS: &[&str] = &["logins", "measured", "touched", "unkept", "unsearched"];

#[derive(FromRow)]
struct Table {
    schema: String,
    name: String,
    /// It has all of this.
    is_shared: bool,
    /// It has the column.
    has_column: bool,
    /// The columns that name a row.
    key: Vec<String>,
}

/// The tables that belong to people, and the hub's own about them.
const TABLES: &str = "select n.nspname::text as schema, c.relname::text as name, c.relrowsecurity as is_shared,
        exists (select from pg_attribute a where a.attrelid = c.oid and a.attname = 'seen_by' and not a.attisdropped) as has_column,
        array(select a.attname::text from pg_index i join pg_attribute a on a.attrelid = i.indrelid and a.attnum = any(i.indkey)
              where i.indrelid = c.oid and i.indisprimary) as key
    from pg_class c join pg_namespace n on n.oid = c.relnamespace
    where n.nspname in ('public', 'hub') and c.relkind = 'r' and c.relname not like '\\_%'
      and not (n.nspname = 'hub' and c.relname = any($1)) and pg_has_role(c.relowner, 'usage')
    order by 1 desc, c.oid";

#[derive(FromRow)]
struct Key {
    /// Its table, with the schema.
    table: String,
    index: String,
    rule: Option<String>,
    is_primary: bool,
    /// Two rows with nothing in it are the same.
    nothing_is_same: bool,
    parts: Vec<String>,
    /// Which rows it is about.
    only: Option<String>,
    /// A table refers to it.
    is_used_by: Option<String>,
}

/// Everything unique. An id is unique everywhere, and tells nothing.
const KEYS: &str = "select i.indrelid::regclass::text as \"table\", i.indexrelid::regclass::text as index,
        quote_ident(k.conname) as rule, i.indisprimary as is_primary, i.indnullsnotdistinct as nothing_is_same,
        array(select pg_get_indexdef(i.indexrelid, n, false) from generate_series(1, i.indnkeyatts) n) as parts,
        pg_get_expr(i.indpred, i.indrelid) as only,
        (select f.conrelid::regclass::text from pg_constraint f where f.conindid = i.indexrelid and f.contype = 'f' limit 1) as is_used_by,
        exists (select from pg_attribute a where a.attrelid = i.indrelid and a.attnum = any(i.indkey) and a.attname = 'seen_by') as is_shared
    from pg_index i join pg_class c on c.oid = i.indrelid join pg_namespace n on n.oid = c.relnamespace
        left join pg_constraint k on k.conindid = i.indexrelid and k.contype in ('p', 'u')
    where i.indisunique and n.nspname in ('public', 'hub') and c.relkind = 'r' and c.relname not like '\\_%'
      and not (n.nspname = 'hub' and c.relname = any($1)) and pg_has_role(c.relowner, 'usage')
      and not (i.indisprimary and i.indnkeyatts = 1 and exists (
          select from pg_attribute a where a.attrelid = i.indrelid and a.attnum = i.indkey[0]
            and (a.atttypid = 'uuid'::regtype or a.attidentity <> '')))";

impl Key {
    /// What takes its place, with these parts.
    fn again(&self, parts: &[&str]) -> String {
        let Self { table, index, rule, only, .. } = self;
        let gone = match rule {
            Some(rule) => format!("alter table {table} drop constraint {rule}"),
            None => format!("drop index {index}"),
        };
        format!("{gone}; {}", self.made(parts, only.as_deref()))
    }

    fn made(&self, parts: &[&str], only: Option<&str>) -> String {
        let (table, parts) = (&self.table, parts.join(", "));
        if self.is_primary {
            return format!("alter table {table} add primary key ({parts})");
        }
        let nothing = if self.nothing_is_same { " nulls not distinct" } else { "" };
        let only = only.map_or_else(String::new, |only| format!(" where {only}"));
        format!("create unique index on {table} ({parts}){nothing}{only}")
    }
}

async fn run(connection: &mut PgConnection, statement: impl Into<String>) -> Result<()> {
    // Every name comes from the database with its quotes, or goes through quote_name.
    sqlx::raw_sql(AssertSqlSafe(statement.into())).execute(connection).await?;
    Ok(())
}

/// Before the first table is made. Whoever is connected owns the tables, and writes for everybody.
pub(crate) async fn prepare(owner: &mut PgConnection) -> Result<()> {
    run(owner, WHO.replace("$everybody", &EVERYBODY.to_string())).await
}

/// Makes all tables say who sees what. Whoever owns them calls this, again after making new ones. What is in them already is
/// for everybody.
pub(crate) async fn share(owner: &mut PgConnection) -> Result<()> {
    let tables: Vec<Table> = sqlx::query_as(TABLES).bind(NOBODYS).fetch_all(&mut *owner).await?;
    let new: Vec<_> = tables.iter().filter(|table| !table.is_shared).collect();
    for table in new.iter().filter(|table| !table.has_column) {
        let name = table.quoted();
        let add = format!(
            "alter table {name} add seen_by uuid not null default '{EVERYBODY}';
             alter table {name} alter seen_by set default hub.writes();
             create index on {name} (seen_by)"
        );
        run(owner, add).await?;
    }
    let keys: Vec<Key> = sqlx::query_as(AssertSqlSafe(format!("select * from ({KEYS}) k where not is_shared")))
        .bind(NOBODYS)
        .fetch_all(&mut *owner)
        .await?;
    for key in &keys {
        if let Some(by) = &key.is_used_by {
            let why = format!("{by} refers to {}, which is not an id. Name the key in the migration", key.index);
            return Err(sqlx::Error::Configuration(why.into()).into());
        }
        let parts: Vec<&str> = ["seen_by"].into_iter().chain(key.parts.iter().map(String::as_str)).collect();
        run(owner, key.again(&parts)).await?;
    }
    for table in new {
        let name = table.quoted();
        // People are there once, and each account knows everybody whom all at home know. Of what others have, somebody sees
        // what they say more about.
        let said = "or seen_by = any((select hub.knows())::uuid[]) and id = any((select hub.known_ids())::uuid[])";
        let too = match (&*table.schema, &*table.name) {
            ("public", "entities") => {
                format!(" or seen_by = '{EVERYBODY}' and kind in ('person', 'organization', 'assistant') {said}")
            }
            ("public", "people" | "organizations") => format!(" or seen_by = '{EVERYBODY}' {said}"),
            _ => String::new(),
        };
        let rules = format!(
            "alter table {name} enable row level security;
             create policy look on {name} for select using (seen_by = any((select hub.reads())::uuid[]){too});
             create policy adds on {name} for insert with check (seen_by = (select hub.writes()));
             create policy changes on {name} for update using (seen_by = (select hub.writes()));
             create policy removes on {name} for delete using (seen_by = (select hub.writes()));
             grant select, insert, update, delete on {name} to public"
        );
        run(owner, rules).await?;
        let key: Vec<&str> = match (&*table.schema, &*table.name) {
            ("hub", "made") => vec!["one"],
            ("hub", "made_rows") => vec!["tab", "key"],
            ("hub", "known") => vec!["id"],
            ("hub", _) => continue,
            _ => table.key.iter().map(String::as_str).collect(),
        };
        let key: Vec<_> = key.into_iter().filter(|part| *part != "seen_by").map(quote_text).collect();
        let trigger = format!(
            "create trigger hub_touched after insert or update or delete on {name}
             for each row execute function hub.touch({})",
            key.join(", ")
        );
        run(owner, trigger).await?;
    }
    run(owner, REST).await
}

/// A view has the rights of whoever owns it, and would show everything to everybody. Going back to a restore point brings rows
/// back in any order.
///
/// Somebody can have a note about the family's car that nobody else sees. The car is still there only once: `hub.know` lets
/// them see it next to what they have noted. It says which of these things are there and belong to people whose things they
/// know. Once somebody has left a circle, they don't see its things any more. What they have noted stays, also when others
/// delete the thing: that can be undone, and nobody hears whether it is gone or only for fewer people now.
const REST: &str = "
    create or replace function hub.know(ids uuid[], who name default current_user) returns uuid[]
        language plpgsql security definer set search_path = public, pg_temp as $$
    declare
        me hub.logins := hub.login(who);
        others uuid[] := array(select e.id from public.entities e
            where e.id = any(ids) and e.seen_by = any(me.knows) and e.seen_by <> me.writes);
    begin
        insert into hub.known (seen_by, id) select me.writes, unnest(others) on conflict do nothing;
        return others;
    end
    $$;
    create or replace function hub.remove(whose uuid) returns void language plpgsql as $$
    declare one regclass;
    begin
        perform set_config('hub.forgets', 'on', true);
        for one in select attrelid from pg_attribute a join pg_class c on c.oid = a.attrelid
            where a.attname = 'seen_by' and c.relkind = 'r' and c.relrowsecurity
        loop
            execute format('delete from %s where seen_by = $1', one) using whose;
        end loop;
        delete from hub.touched where was_seen_by = whose or seen_by = whose;
        delete from hub.logins where writes = whose;
    end
    $$;
    do $$
    declare one record;
    begin
        for one in select oid::regclass as name from pg_class
            where relkind = 'v' and relnamespace = 'public'::regnamespace and pg_has_role(relowner, 'usage')
                and not coalesce(reloptions, '{}') @> '{security_invoker=true}'
        loop
            execute format('alter view %s set (security_invoker = true)', one.name);
            execute format('grant select on %s to public', one.name);
        end loop;
        for one in select conrelid::regclass as name, conname from pg_constraint
            where contype = 'f' and connamespace = 'public'::regnamespace and not condeferrable
        loop
            execute format('alter table %s alter constraint %I deferrable initially immediate', one.name, one.conname);
        end loop;
    end
    $$;
    grant select on hub.measured, hub.unkept, hub.unsearched to public;
    grant usage on schema public to public";

/// Takes all of that away, together with everything that the hub writes down for itself. What is in the tables is lost.
pub(crate) async fn unshare(owner: &mut PgConnection) -> Result<()> {
    run(
        owner,
        "do $$
         declare one text;
         begin
             for one in select format('%I.%I', schemaname, tablename) from pg_tables where schemaname = 'hub' loop
                 execute format('drop table %s cascade', one);
             end loop;
             for one in select format('drop trigger %I on %s', tgname, tgrelid::regclass) from pg_trigger
                 where not tgisinternal and tgname in ('hub_touched', 'hub_rows_added', 'hub_rows_changed', 'hub_rows_gone', 'hub_rows_kept')
             loop
                 execute one;
             end loop;
         end
         $$",
    )
    .await?;
    let tables: Vec<Table> = sqlx::query_as(TABLES).bind(NOBODYS).fetch_all(&mut *owner).await?;
    let keys: Vec<Key> = sqlx::query_as(AssertSqlSafe(format!("select * from ({KEYS}) k where is_shared")))
        .bind(NOBODYS)
        .fetch_all(&mut *owner)
        .await?;
    for table in tables.iter().filter(|table| table.is_shared) {
        let name = table.quoted();
        let policies = ["look", "adds", "changes", "removes"].map(|policy| format!("drop policy {policy} on {name}"));
        let rest = "alter table {name} disable row level security;
            alter table {name} drop column seen_by; revoke all on {name} from public";
        run(owner, format!("{}; {}", policies.join("; "), rest.replace("{name}", &name))).await?;
    }
    for key in &keys {
        // They went together with the column.
        let parts: Vec<&str> = key.parts.iter().map(String::as_str).filter(|part| *part != "seen_by").collect();
        if !parts.is_empty() {
            run(owner, key.made(&parts, key.only.as_deref())).await?;
        }
    }
    Ok(())
}

impl Table {
    fn quoted(&self) -> String {
        format!("{}.{}", self.schema, quote_name(&self.name))
    }
}
