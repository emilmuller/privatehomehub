use std::{
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use futures::future::BoxFuture;
use hub_live::{Live, To};
use hub_postgres::{Database, quote_name};
use hub_protocol::{RestorePoint, RestorePointReason};
use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};
use sqlx::{AssertSqlSafe, Connection, PgConnection, PgPool, postgres::PgConnectOptions};
use tokio::sync::{OwnedRwLockWriteGuard, RwLock};
use uuid::Uuid;

use crate::{Home, HomeError, Result};

/// Automatic restore points beyond this many are removed, oldest first. Ones made by people are never removed.
const KEEP_AUTOMATIC: usize = 14;

/// The same for the ones made before changes by the AI. They are counted apart, so that a busy AI never pushes out the
/// daily ones.
const KEEP_BEFORE_AI_CHANGE: usize = 20;

/// How long to wait for whoever is using the database before disconnecting them anyway.
const PATIENCE: Duration = Duration::from_secs(5);

/// What apps hear when there is a new restore point or one is gone.
const RESTORE_POINTS: &str = "restore_points";

/// The restore points of all databases. Only the administrator can connect to `postgres`, where this is. A label can say
/// what somebody has changed in private, so it must not be the comment of the copy: every role of every database can read
/// the names and comments of all databases.
///
/// Labels made by earlier versions are such comments. They move here.
const LIST: &str = "
    begin;
    select pg_advisory_xact_lock(hashtextextended('hub: restore points', 0));
    create table if not exists restore_points (copy text primary key, facts jsonb not null);
    revoke all on restore_points from public;
    insert into restore_points (copy, facts)
        select datname, shobj_description(oid, 'pg_database')::jsonb from pg_database
        where datname ~ '_restore_[0-9a-f]{32}$' and shobj_description(oid, 'pg_database') is json object
        on conflict (copy) do nothing;
    do $$
    declare copy text;
    begin
        for copy in select datname from pg_database
            where datname ~ '_restore_[0-9a-f]{32}$' and shobj_description(oid, 'pg_database') is not null
        loop
            execute format('comment on database %I is null', copy);
        end loop;
    end
    $$;
    delete from restore_points where copy not in (select datname from pg_database);
    commit";

/// Everybody using the database holds this for reading, and whoever needs it for themselves holds it for writing.
pub(crate) type Gate = Arc<RwLock<()>>;

/// Gives a database the tables that the features of this version need.
type Update = Arc<dyn Fn(Home) -> BoxFuture<'static, anyhow::Result<()>> + Send + Sync>;

/// Restore points of the home database.
///
/// Each one is a complete copy of the database inside the same PostgreSQL. What it is called and when it was made is in the
/// `postgres` database, see [`LIST`]. A copy that is not in that list was interrupted halfway.
///
/// The administrator only ever connects to the `postgres` database here, never to the home database or a copy of it.
/// The AI could have left functions there that would then run with full rights.
#[derive(Clone)]
pub struct RestorePoints {
    admin: PgConnectOptions,
    database: String,
    role: String,
    password: String,
    live: Live,
    /// Who hears of its restore points.
    to: To,
    update: Update,
    pub(crate) in_use: Gate,
    /// How often another version has taken the place of the database since the hub started.
    pub(crate) swaps: Arc<AtomicU64>,
}

#[derive(Serialize, Deserialize)]
struct Facts {
    label: String,
    reason: RestorePointReason,
    created_at: Timestamp,
    /// How many rows had ever been changed at that moment, to skip automatic copies when nothing happened since.
    changes: i64,
}

impl RestorePoints {
    pub fn new(admin: PgConnectOptions, home: &Database<'_>, live: &Live, to: To) -> Self {
        let (database, role, password) = (home.name.into(), home.role.into(), home.password.into());
        let update: Update = Arc::new(|_| Box::pin(async { Ok(()) }));
        let (in_use, swaps) = (Arc::default(), Arc::default());
        Self { admin, database, role, password, live: live.clone(), to, update, in_use, swaps }
    }

    /// `update` gives the database the tables of the features when it is opened, and a restore point before it is restored,
    /// because it can be older than this version of the hub.
    pub fn with_update(
        self,
        update: impl Fn(Home) -> BoxFuture<'static, anyhow::Result<()>> + Send + Sync + 'static,
    ) -> Self {
        Self { update: Arc::new(update), ..self }
    }

    /// Opens the database with everything that belongs into it.
    pub async fn open(&self, pool: PgPool) -> Result<Home> {
        let home = Home::open(pool, self, &self.live, self.to).await?;
        (self.update)(home.clone()).await.map_err(HomeError::Feature)?;
        Ok(home)
    }

    fn prefix(&self) -> String {
        format!("{}_restore_", self.database)
    }

    fn copy_name(&self, id: Uuid) -> String {
        format!("{}{}", self.prefix(), id.simple())
    }

    fn staging_name(&self) -> String {
        format!("{}_incoming", self.database)
    }

    /// Only one copy or restore can happen at a time, also across processes. The lock ends with the connection.
    async fn connect(&self) -> Result<PgConnection> {
        let mut admin = PgConnection::connect_with(&self.admin).await?;
        sqlx::query("select pg_advisory_lock(hashtextextended($1, 0))")
            .bind(&self.database)
            .execute(&mut admin)
            .await?;
        Ok(admin)
    }

    /// Waits until nobody uses the database and keeps it that way until the guard is gone. Without this, a request
    /// that happens to run at that moment would fail.
    async fn quiet(&self) -> Option<OwnedRwLockWriteGuard<()>> {
        tokio::time::timeout(PATIENCE, self.in_use.clone().write_owned()).await.ok()
    }

    /// Removes what an interrupted copy or restore left behind. Call once at start, before the database is used.
    pub async fn clean_up(&self) -> Result<()> {
        let mut admin = self.connect().await?;
        run(&mut admin, LIST.into()).await?;
        let unfinished: Vec<String> = sqlx::query_scalar(
            "select datname::text from pg_database
             where datname = $1 or (starts_with(datname, $2) and datname not in (select copy from restore_points))",
        )
        .bind(self.staging_name())
        .bind(self.prefix())
        .fetch_all(&mut admin)
        .await?;
        for name in unfinished {
            tracing::warn!("Removing {name}, which was not finished");
            drop_database(&mut admin, &name).await?;
        }
        allow_connections(&mut admin, &self.database, true).await
    }

    /// Newest first.
    pub async fn list(&self) -> Result<Vec<RestorePoint>> {
        let mut admin = PgConnection::connect_with(&self.admin).await?;
        Ok(self.read(&mut admin).await?.into_iter().map(|(point, _)| point).collect())
    }

    async fn read(&self, admin: &mut PgConnection) -> Result<Vec<(RestorePoint, Facts)>> {
        let rows: Vec<(String, String, i64)> = sqlx::query_as(
            "select substr(datname, length($1) + 1), facts::text, pg_database_size(oid)
             from pg_database join restore_points on copy = datname
             where starts_with(datname, $1)",
        )
        .bind(self.prefix())
        .fetch_all(admin)
        .await?;
        let mut points: Vec<_> = rows
            .into_iter()
            .filter_map(|(id, facts, size_bytes)| {
                let facts: Facts = serde_json::from_str(&facts).ok()?;
                let point = RestorePoint {
                    id: id.parse().ok()?,
                    label: facts.label.clone(),
                    reason: facts.reason,
                    created_at: facts.created_at,
                    size_bytes,
                };
                Some((point, facts))
            })
            .collect();
        points.sort_by_key(|(point, _)| std::cmp::Reverse(point.created_at));
        Ok(points)
    }

    /// Copies the database as it is now. Everyone using it is disconnected for the moment this takes and reconnects
    /// by itself.
    pub async fn create(&self, label: &str, reason: RestorePointReason) -> Result<RestorePoint> {
        let mut admin = self.connect().await?;
        let facts = Facts {
            label: label.into(),
            reason,
            created_at: Timestamp::now(),
            changes: self.changes(&mut admin).await?,
        };
        let id = Uuid::now_v7();
        let name = self.copy_name(id);
        self.copy(&mut admin, &self.database, &name).await?;
        describe(&mut admin, &name, &facts).await?;
        self.remove_old(&mut admin).await?;
        self.live.tell(self.to, RESTORE_POINTS);
        let points = self.read(&mut admin).await?;
        points.into_iter().map(|(point, _)| point).find(|p| p.id == id).ok_or(HomeError::NoSuchRestorePoint)
    }

    /// Makes an automatic restore point if the newest one is older than `age` and something changed since.
    pub async fn create_if_due(&self, age: SignedDuration) -> Result<Option<RestorePoint>> {
        let mut admin = PgConnection::connect_with(&self.admin).await?;
        let changes = self.changes(&mut admin).await?;
        let newest = self.read(&mut admin).await?.into_iter().next();
        if newest.is_some_and(|(_, facts)| {
            facts.changes == changes || Timestamp::now().duration_since(facts.created_at) < age
        }) {
            return Ok(None);
        }
        self.create("Daily", RestorePointReason::Automatic).await.map(Some)
    }

    /// Makes a restore point before the AI changes something, unless there is one from the last few minutes.
    ///
    /// One change often consists of many small ones. The point before the first of them is the one worth keeping.
    pub async fn create_before_ai_change(&self, label: &str) -> Result<Option<RestorePoint>> {
        const SAME_CHANGE: SignedDuration = SignedDuration::from_mins(5);
        let mut admin = PgConnection::connect_with(&self.admin).await?;
        let changes = self.changes(&mut admin).await?;
        let points = self.read(&mut admin).await?;
        let newest = points.iter().map(|(_, facts)| facts).next();
        let recent = points.iter().find(|(point, _)| point.reason == RestorePointReason::BeforeAiChange);
        if newest.is_some_and(|facts| facts.changes == changes)
            || recent.is_some_and(|(point, _)| Timestamp::now().duration_since(point.created_at) < SAME_CHANGE)
        {
            return Ok(None);
        }
        self.create(label, RestorePointReason::BeforeAiChange).await.map(Some)
    }

    /// Brings back an earlier version. The version it replaces becomes a restore point itself, which is returned.
    ///
    /// Goes on when whoever asked for it does not wait, because nobody can use the database halfway through. That also makes
    /// it the hub that updates the tables, and not the one who asked.
    pub async fn restore(&self, id: Uuid) -> Result<RestorePoint> {
        let this = self.clone();
        match tokio::spawn(async move { this.swap_in(id).await }).await {
            Ok(replaced) => replaced,
            Err(error) => std::panic::resume_unwind(error.into_panic()),
        }
    }

    async fn swap_in(&self, id: Uuid) -> Result<RestorePoint> {
        let mut admin = self.connect().await?;
        let source = self.copy_name(id);
        let points = self.read(&mut admin).await?;
        let label = points
            .iter()
            .find(|(point, _)| point.id == id)
            .map(|(point, _)| format!("Before restoring “{}”", point.label))
            .ok_or(HomeError::NoSuchRestorePoint)?;

        // The slow part comes first and changes nothing. A crash here only leaves a copy that clean_up removes.
        let staging = self.staging_name();
        drop_database(&mut admin, &staging).await?;
        self.copy(&mut admin, &source, &staging).await?;
        if let Err(error) = self.bring_up_to_date(&mut admin, &staging).await {
            tracing::error!("A restore point cannot be updated: {error}");
            drop_database(&mut admin, &staging).await?;
            return Err(HomeError::OldRestorePoint);
        }

        let facts = Facts {
            label,
            reason: RestorePointReason::BeforeRestore,
            created_at: Timestamp::now(),
            changes: self.changes(&mut admin).await?,
        };
        let replaced = Uuid::now_v7();
        let _quiet = self.quiet().await;
        allow_connections(&mut admin, &self.database, false).await?;
        let swapped = self.swap(&mut admin, &self.copy_name(replaced), &staging, &facts).await;
        self.swaps.fetch_add(1, Ordering::SeqCst);
        // Whatever happened, the name now belongs to a complete database again, the old or the new one.
        allow_connections(&mut admin, &self.database, true).await?;
        swapped?;
        let points = self.read(&mut admin).await?;
        points.into_iter().map(|(point, _)| point).find(|p| p.id == replaced).ok_or(HomeError::NoSuchRestorePoint)
    }

    /// Does with a copy what happens to the database itself when the hub starts. So nobody meets tables that this version
    /// does not know, and an update that fails harms nothing.
    async fn bring_up_to_date(&self, admin: &mut PgConnection, copy: &str) -> Result<()> {
        run(admin, format!("alter database {} owner to {}", quote_name(copy), quote_name(&self.role))).await?;
        allow_connections(admin, copy, true).await?;
        // The database itself is still in use, with the same role. This is as many as that leaves free.
        let database = Database { name: copy, role: &self.role, password: &self.password, max_connections: 8 };
        let pool = database.pool(&self.admin);
        // The apps look again once it is in its place.
        let points = Self { in_use: Arc::default(), swaps: Arc::default(), live: Live::default(), ..self.clone() };
        let updated = points.open(pool.clone()).await.map(drop);
        // Whatever still runs in there is of no use to anybody.
        let _ = tokio::time::timeout(PATIENCE, pool.close()).await;
        allow_connections(admin, copy, false).await?;
        disconnect_everyone(admin, copy).await?;
        updated
    }

    pub async fn delete(&self, id: Uuid) -> Result<()> {
        let mut admin = self.connect().await?;
        if !self.read(&mut admin).await?.iter().any(|(point, _)| point.id == id) {
            return Err(HomeError::NoSuchRestorePoint);
        }
        drop_copy(&mut admin, &self.copy_name(id)).await?;
        self.live.tell(self.to, RESTORE_POINTS);
        Ok(())
    }

    /// Both renames happen in one transaction, so there is never a moment without a home database.
    async fn swap(&self, admin: &mut PgConnection, replaced: &str, staging: &str, facts: &Facts) -> Result<()> {
        disconnect_everyone(admin, &self.database).await?;
        let mut tx = admin.begin().await?;
        let current = quote_name(&self.database);
        run(&mut tx, format!("alter database {current} rename to {}", quote_name(replaced))).await?;
        run(&mut tx, format!("alter database {} rename to {current}", quote_name(staging))).await?;
        describe(&mut tx, replaced, facts).await?;
        run(&mut tx, format!("alter database {} owner to current_user", quote_name(replaced))).await?;
        run(&mut tx, format!("alter database {current} owner to {}", quote_name(&self.role))).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Copies a database. The copy belongs to the administrator and accepts no connections, so the AI can neither
    /// change nor delete it.
    async fn copy(&self, admin: &mut PgConnection, from: &str, to: &str) -> Result<()> {
        let is_live = from == self.database;
        let _quiet = if is_live { self.quiet().await } else { None };
        if is_live {
            // PostgreSQL only copies a database nobody is connected to.
            allow_connections(admin, from, false).await?;
            disconnect_everyone(admin, from).await?;
        }
        let copied = run(
            admin,
            format!(
                "create database {} template {} strategy file_copy allow_connections false",
                quote_name(to),
                quote_name(from)
            ),
        )
        .await;
        if is_live {
            allow_connections(admin, from, true).await?;
        }
        copied?;
        run(admin, format!("revoke all on database {} from public", quote_name(to))).await
    }

    async fn remove_old(&self, admin: &mut PgConnection) -> Result<()> {
        let points = self.read(admin).await?;
        for (reason, keep) in [
            (RestorePointReason::Automatic, KEEP_AUTOMATIC),
            (RestorePointReason::BeforeAiChange, KEEP_BEFORE_AI_CHANGE),
        ] {
            for (point, _) in points.iter().filter(|(point, _)| point.reason == reason).skip(keep) {
                drop_copy(admin, &self.copy_name(point.id)).await?;
            }
        }
        Ok(())
    }

    async fn changes(&self, admin: &mut PgConnection) -> Result<i64> {
        let changes = sqlx::query_scalar(
            "select coalesce(sum(tup_inserted + tup_updated + tup_deleted), 0)::bigint from pg_stat_database
             where datname = $1",
        )
        .bind(&self.database)
        .fetch_one(admin)
        .await?;
        Ok(changes)
    }
}

async fn run(admin: &mut PgConnection, statement: String) -> Result<()> {
    // Statements like these cannot take parameters. Every value goes through quote_name or quote_text.
    sqlx::raw_sql(AssertSqlSafe(statement)).execute(admin).await?;
    Ok(())
}

async fn describe(admin: &mut PgConnection, database: &str, facts: &Facts) -> Result<()> {
    let facts = serde_json::to_string(facts).map_err(|e| sqlx::Error::Encode(e.into()))?;
    sqlx::query("insert into restore_points (copy, facts) values ($1, $2::jsonb)")
        .bind(database)
        .bind(facts)
        .execute(admin)
        .await?;
    Ok(())
}

/// Deletes a restore point, and what it was called.
async fn drop_copy(admin: &mut PgConnection, copy: &str) -> Result<()> {
    drop_database(admin, copy).await?;
    sqlx::query("delete from restore_points where copy = $1").bind(copy).execute(admin).await?;
    Ok(())
}

async fn allow_connections(admin: &mut PgConnection, database: &str, allow: bool) -> Result<()> {
    run(admin, format!("alter database {} allow_connections {allow}", quote_name(database))).await
}

async fn disconnect_everyone(admin: &mut PgConnection, database: &str) -> Result<()> {
    // The timeout makes PostgreSQL wait until each one is really gone.
    sqlx::query("select pg_terminate_backend(pid, 10000) from pg_stat_activity where datname = $1")
        .bind(database)
        .execute(admin)
        .await?;
    Ok(())
}

async fn drop_database(admin: &mut PgConnection, database: &str) -> Result<()> {
    run(admin, format!("drop database if exists {} with (force)", quote_name(database))).await
}
