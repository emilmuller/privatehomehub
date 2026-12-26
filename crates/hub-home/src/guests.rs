//! Programs that get to less than the people they work for, such as a page that another home has sent.
//!
//! Each of them is a guest: it has a role of its own in PostgreSQL, which owns nothing and gets to nothing but its
//! [`Limits`]. So nothing depends on what the program looks like, on how it writes its queries, or on somebody having read
//! it. What has a table of its own is allowed or not. Everything that shares `entities` is told apart by its kind, and a
//! guest does not find out that there is more.
//!
//! The limits are kept in the database they are about. A restore point takes them along, and bringing one back never
//! leaves a program there without them.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, btree_map, hash_map::Entry},
    sync::{Arc, OnceLock},
};

use hub_postgres::{AccountDatabases, quote_name, quote_text};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use sqlx::{AssertSqlSafe, PgConnection, PgPool, types::Json};
use uuid::Uuid;

use crate::{Home, HomeError, Result};

/// All that a guest gets to in one database.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Limits {
    /// The tables that came with it, where it can do everything: what it calls them, and their names here.
    pub tables: BTreeMap<String, String>,
    /// The kinds of its own things in `entities`.
    pub kinds: BTreeSet<String>,
    /// What belongs to others.
    pub lent: Vec<Lent>,
}

/// Something that others keep, as far as a guest can use it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Lent {
    /// The kinds of such things in `entities`.
    pub kinds: Vec<String>,
    pub tables: Vec<LentTable>,
    /// Whether it can also add, change and delete them.
    pub can_change: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LentTable {
    pub name: String,
    /// All of them if there are none.
    pub columns: Vec<String>,
}

impl Limits {
    /// The same without changing anything that belongs to others.
    pub fn only_reading(&self) -> Self {
        let lent = self.lent.iter().map(|lent| Lent { can_change: false, ..lent.clone() });
        Self { tables: BTreeMap::new(), kinds: BTreeSet::new(), lent: lent.collect() }
    }

    /// Each table of others once, with the columns that count for it, or none for all of them, and whether it can change.
    fn all_lent(&self) -> BTreeMap<&str, (BTreeSet<&str>, bool)> {
        let mut all: BTreeMap<&str, (BTreeSet<&str>, bool)> = BTreeMap::new();
        for lent in &self.lent {
            for table in &lent.tables {
                let these = table.columns.iter().map(String::as_str);
                match all.entry(&table.name) {
                    btree_map::Entry::Vacant(place) => drop(place.insert((these.collect(), lent.can_change))),
                    btree_map::Entry::Occupied(mut known) => {
                        let (columns, can_change) = known.get_mut();
                        *can_change |= lent.can_change;
                        if columns.is_empty() || table.columns.is_empty() {
                            columns.clear();
                        } else {
                            columns.extend(these);
                        }
                    }
                }
            }
        }
        all
    }
}

/// How guests get in, and those who are there. Empty as long as nobody has said how, and then nobody gets in.
#[derive(Clone, Default)]
pub(crate) struct Guests {
    door: Arc<OnceLock<AccountDatabases>>,
    inside: Arc<Mutex<HashMap<Uuid, PgPool>>>,
}

impl Guests {
    /// The same way in, for a copy of the database. Nobody is there yet.
    pub(crate) fn elsewhere(&self) -> Self {
        Self { door: self.door.clone(), inside: Arc::default() }
    }
}

/// What everybody has in `entities` and `links`, told apart by who asks. Whoever owns the tables sees all of it. What is
/// in `attributes` can be about anything, so no guest reads that. The quotes of what is no function look different, so that
/// this is only done if it has not been done yet.
pub(crate) const HOUSE_RULES: &str = "
    create table if not exists hub.guests (
        id     uuid primary key,
        role   text not null unique,
        limits jsonb not null,
        brought jsonb
    );
    comment on table hub.guests is 'What programs from other homes get to in this database.';
    comment on column hub.guests.brought is 'What came along with the program for its own use.';
    create or replace function hub.guest_kinds(to_change boolean) returns text[]
    language sql stable security definer set search_path = pg_catalog, pg_temp as $$
        select coalesce(array_agg(kind), '{}') from hub.guests g, lateral (
            select jsonb_array_elements_text(g.limits -> 'kinds') as kind
            union all
            select jsonb_array_elements_text(lent -> 'kinds') from jsonb_array_elements(g.limits -> 'lent') lent
            where not to_change or (lent -> 'can_change')::boolean
        ) allowed
        where g.role = session_user
    $$;
    create or replace function hub.is_at_home(one uuid) returns boolean
    language sql stable security definer set search_path = pg_catalog, pg_temp as $$
        select exists (select from public.people p where p.id = one and p.at_home)
    $$;
    do $rules$
    begin
        if exists (select from pg_class where oid = 'public.entities'::regclass and not relrowsecurity) then
            alter table public.entities enable row level security;
        end if;
        if exists (select from pg_class where oid = to_regclass('public.links') and not relrowsecurity) then
            alter table public.links enable row level security;
        end if;
        if not exists (select from pg_policy where polrelid = 'public.entities'::regclass and polname = 'guests_see') then
            create policy guests_see on public.entities for select
                using (kind = any ((select hub.guest_kinds(false))::text[]));
            create policy guests_add on public.entities for insert
                with check (kind = any ((select hub.guest_kinds(true))::text[]));
            create policy guests_change on public.entities for update
                using (kind = any ((select hub.guest_kinds(true))::text[]))
                with check (kind = any ((select hub.guest_kinds(true))::text[]));
            create policy guests_delete on public.entities for delete
                using (kind = any ((select hub.guest_kinds(true))::text[]));
        end if;
        -- Programs from other homes can work with the family. Whom else these people know is not for them.
        if not exists (select from pg_policy where polrelid = 'public.entities'::regclass and polname = 'guests_know') then
            create policy guests_know on public.entities as restrictive for select
                using (kind <> 'person' or hub.is_at_home(id));
        end if;
        if exists (select from pg_class where oid = to_regclass('public.people') and not relrowsecurity) then
            alter table public.people enable row level security;
        end if;
        if to_regclass('public.people') is not null and not exists (
            select from pg_policy where polrelid = to_regclass('public.people') and polname = 'guests_know'
        ) then
            create policy guests_know on public.people for select using (at_home);
        end if;
        if to_regclass('public.links') is not null and not exists (
            select from pg_policy where polrelid = to_regclass('public.links') and polname = 'guests_see'
        ) then
            -- What is asked in here is asked by the guest, who only finds what it can see.
            create policy guests_see on public.links for select
                using (exists (select from public.entities e where e.id = from_id)
                    and exists (select from public.entities e where e.id = to_id));
            create policy guests_add on public.links for insert
                with check (exists (select from public.entities e where e.id = from_id)
                    and exists (select from public.entities e where e.id = to_id)
                    and exists (select from public.entities e where e.id in (from_id, to_id)
                        and e.kind = any ((select hub.guest_kinds(true))::text[])));
            create policy guests_delete on public.links for delete
                using (exists (select from public.entities e where e.id in (from_id, to_id)
                    and e.kind = any ((select hub.guest_kinds(true))::text[])));
        end if;
    end
    $rules$;
";

/// What every guest can do in the tables that are told apart by who asks. It finds them in a schema of its own, without the
/// columns that it cannot read, so that a program that asks for all of them gets those it can.
const FOR_ALL: &str = "
    grant select (id, kind, name, created_at, updated_at), insert (id, kind, name), update (name, updated_at), delete
        on public.entities to {role};
    grant select (id, from_id, relation, to_id, created_at), insert (id, from_id, relation, to_id), delete
        on public.links to {role};
    create view {role}.entities with (security_invoker = true) as
        select id, kind, name, created_at, updated_at from public.entities;
    create view {role}.links with (security_invoker = true) as
        select id, from_id, relation, to_id, created_at from public.links;
    grant select, insert, update, delete on {role}.entities, {role}.links to {role};
";

fn role_of(id: Uuid) -> String {
    format!("guest_{}", id.simple())
}

impl Home {
    /// Lets [`let_in`](Self::let_in) make a role for each guest.
    pub fn open_door(&self, databases: &AccountDatabases) {
        let _ = self.guests.door.set(databases.clone());
    }

    /// Prepares the role of a guest. It cannot do anything yet.
    pub async fn expect(&self, id: Uuid) -> Result<()> {
        self.pool_of(id).await.map(drop)
    }

    /// Lets a guest get to all of this and nothing else, whatever it was before. Call [`expect`](Self::expect) first. This
    /// is for the transaction that also makes its tables, and holds once that is finished.
    pub async fn let_in(connection: &mut PgConnection, id: Uuid, limits: &Limits) -> Result<()> {
        let role = role_of(id);
        sqlx::query(
            "insert into hub.guests (id, role, limits) values ($1, $2, $3)
             on conflict (id) do update set limits = excluded.limits",
        )
        .bind(id)
        .bind(&role)
        .bind(Json(limits))
        .execute(&mut *connection)
        .await?;
        let role = quote_name(&role);
        let mut rules = format!(
            "revoke all on all tables in schema public from {role};
             revoke execute on all functions in schema public from public;
             drop schema if exists {role} cascade;
             create schema {role};
             grant usage on schema {role}, public to {role};"
        );
        rules += &FOR_ALL.replace("{role}", &role);
        for (called, name) in &limits.tables {
            let table = quote_name(name);
            rules += &format!("grant select, insert, update, delete on public.{table} to {role};");
            if called != name {
                let view = format!("{role}.{}", quote_name(called));
                rules += &format!(
                    "create view {view} with (security_invoker = true) as select * from public.{table};
                     grant select, insert, update, delete on {view} to {role};"
                );
            }
        }
        for (name, (columns, can_change)) in limits.all_lent() {
            let ways = if can_change { "insert, update, delete, select" } else { "select" };
            let table = quote_name(name);
            if columns.is_empty() {
                rules += &format!("grant {ways} on public.{table} to {role};");
                continue;
            }
            let columns = columns.iter().map(|column| quote_name(column)).collect::<Vec<_>>().join(", ");
            rules += &format!(
                "grant {ways} ({columns}) on public.{table} to {role};
                 create view {role}.{table} with (security_invoker = true) as select {columns} from public.{table};
                 grant {ways} on {role}.{table} to {role};"
            );
        }
        sqlx::raw_sql(AssertSqlSafe(rules)).execute(&mut *connection).await?;
        invite(connection, &role).await
    }

    /// This database the way a guest gets to it, with what it can do here. `None` if nobody has let it in.
    pub async fn guest(&self, id: Uuid) -> Result<Option<(Self, Limits)>> {
        let mut connection = self.connection().await?;
        let query = "select limits, has_database_privilege(role, current_database(), 'connect') from hub.guests
            where id = $1 and exists (select from pg_roles where rolname = role)";
        let known: Option<(Json<Limits>, bool)> =
            sqlx::query_as(query).bind(id).fetch_optional(&mut *connection).await?;
        let Some((Json(limits), is_invited)) = known else { return Ok(None) };
        if !is_invited {
            // A database that was brought back lets in nobody but its owner.
            invite(&mut connection, &quote_name(&role_of(id))).await?;
        }
        drop(connection);
        Ok(Some((Self { pool: self.pool_of(id).await?, ..self.clone() }, limits)))
    }

    /// Takes everything away from a guest that is not needed any more. What it brought stays where it is.
    pub async fn show_out(&self, id: Uuid) -> Result<()> {
        let inside = self.guests.inside.lock().remove(&id);
        if let Some(pool) = inside {
            pool.close().await;
        }
        let mut connection = self.connection().await?;
        let query = "delete from hub.guests where id = $1 returning role";
        let gone: Option<String> = sqlx::query_scalar(query).bind(id).fetch_optional(&mut *connection).await?;
        let Some(role) = gone else { return Ok(()) };
        let words = format!(
            "drop schema if exists {name} cascade;
             revoke all on all tables in schema public from {name};
             revoke usage on schema public from {name};
             do $$ begin execute format('revoke all on database %I from %s', current_database(), {text}); end $$",
            name = quote_name(&role),
            text = quote_text(&quote_name(&role)),
        );
        sqlx::raw_sql(AssertSqlSafe(words)).execute(&mut *connection).await?;
        Ok(())
    }

    async fn pool_of(&self, id: Uuid) -> Result<PgPool> {
        let find = || self.guests.inside.lock().get(&id).cloned();
        if let Some(pool) = find() {
            return Ok(pool);
        }
        let door = self.guests.door.get().ok_or(HomeError::NoGuests)?;
        let role = role_of(id);
        let pool = door.guest(&role, &self.database(), &format!("{role}, public")).await?;
        Ok(match self.guests.inside.lock().entry(id) {
            Entry::Occupied(there) => there.get().clone(),
            Entry::Vacant(place) => place.insert(pool).clone(),
        })
    }
}

/// Lets the role connect. Temporary tables are how a [`Preview`](crate::Preview) shows itself.
async fn invite(connection: &mut PgConnection, role: &str) -> Result<()> {
    let words = format!(
        "do $$ begin execute format('grant connect, temporary on database %I to %s', current_database(), {}); end $$",
        quote_text(role)
    );
    sqlx::raw_sql(AssertSqlSafe(words)).execute(connection).await?;
    Ok(())
}
