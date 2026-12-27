//! Whether a copy of the databases works. Only a PostgreSQL that has started from it and has read all of it can tell.

use std::{fs, io, path::Path};

use anyhow::{Context, ensure};
use sqlx::{AssertSqlSafe, Connection, PgConnection, postgres::PgConnectOptions};

use crate::{Engine, Snapshots};

/// What there is in a copy, apart from what PostgreSQL has for itself.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Contents {
    pub tables: u64,
    pub rows: u64,
}

/// The real one may run next to it, on a small computer.
const SMALL: &str = "max_connections = 10\nshared_buffers = '16MB'\nautovacuum = off\n";
/// Nobody misses the copy if the power goes out.
const FLEETING: &str = "fsync = off\n";

/// Ends its PostgreSQL also when nobody waits for the outcome any more, such as when the hub stops.
struct Trial {
    engine: Engine,
    runs: bool,
}

impl Trial {
    async fn stop(mut self) -> anyhow::Result<()> {
        self.runs = false;
        self.engine.clone().stop().await
    }
}

impl Drop for Trial {
    fn drop(&mut self) {
        if self.runs {
            self.engine.abandon();
        }
    }
}

impl Engine {
    /// Starts a second, small PostgreSQL on a copy that [`Snapshots`] has made, reads every row of every
    /// table and stops again. Each page has a checksum, so this fails if anything is damaged. Afterwards, the copy is as good
    /// as before, and can be used.
    pub async fn try_out(copy: &Path, programs: &Path, password: &str) -> anyhow::Result<Contents> {
        try_out(copy, programs, Self::administrator(0, password), SMALL).await
    }
}

impl Snapshots {
    /// The same for a copy of these databases, next to them. Nobody can use the copy afterwards, because the disk may not
    /// have all of it.
    pub async fn try_out(&self, copy: &Path) -> anyhow::Result<Contents> {
        try_out(copy, &self.programs, self.admin.clone(), &format!("{SMALL}{FLEETING}")).await
    }

    /// Ends what [`try_out`](Self::try_out) has started if nobody waited for it. Then the copy can be removed.
    pub async fn halt(&self, copy: &Path) -> anyhow::Result<()> {
        Engine::halt(copy, Some(&self.programs)).await
    }

    /// How much room these databases take, with their log.
    pub async fn bytes(&self) -> anyhow::Result<u64> {
        let data = self.data.clone();
        Ok(tokio::task::spawn_blocking(move || size(&data)).await??)
    }
}

/// Files come and go meanwhile.
fn size(folder: &Path) -> io::Result<u64> {
    let mut all = 0;
    for entry in fs::read_dir(folder)?.flatten() {
        all += match entry.metadata() {
            Ok(it) if it.is_dir() => size(&entry.path()).unwrap_or_default(),
            Ok(it) => it.len(),
            Err(_) => 0,
        };
    }
    Ok(all)
}

async fn try_out(copy: &Path, programs: &Path, admin: PgConnectOptions, settings: &str) -> anyhow::Result<Contents> {
    let mut engine = Engine::at(copy, programs.to_owned());
    ensure!(engine.has_data(), "There are no databases in it");
    let port = engine.launch(settings).await?;
    let trial = Trial { engine, runs: true };
    let contents = read_all(&admin.port(port)).await;
    trial.stop().await?;
    contents
}

async fn read_all(admin: &PgConnectOptions) -> anyhow::Result<Contents> {
    let mut connection = PgConnection::connect_with(admin).await?;
    // -2 marks a database that somebody was deleting at the moment of the copy. PostgreSQL lets nobody in there any more,
    // and all that is left to do with it is to delete it again.
    let databases = "select datname from pg_database where datallowconn and datconnlimit <> -2";
    let databases: Vec<String> = sqlx::query_scalar(databases).fetch_all(&mut connection).await?;
    connection.close().await?;
    let mut all = Contents::default();
    for name in databases {
        let contents = read(&admin.clone().database(&name)).await.with_context(|| format!("{name} can't be read"))?;
        all = Contents { tables: all.tables + contents.tables, rows: all.rows + contents.rows };
    }
    Ok(all)
}

async fn read(database: &PgConnectOptions) -> anyhow::Result<Contents> {
    // Long values are in tables of their own, which have nothing in common with the others but the way to read them. An
    // index could answer how many rows there are, but then nobody has read them.
    const TABLES: &str = "select format('%I.%I', nspname, relname), nspname !~ '^(pg_|information_schema$)'
        from pg_class join pg_namespace on pg_namespace.oid = relnamespace
        where relkind in ('r', 'm', 't') and relpersistence = 'p'";
    const READ: &str = "set enable_indexscan = off; set enable_indexonlyscan = off; set enable_bitmapscan = off";
    let mut connection = PgConnection::connect_with(database).await?;
    let tables: Vec<(String, bool)> = sqlx::query_as(TABLES).fetch_all(&mut connection).await?;
    sqlx::raw_sql(READ).execute(&mut connection).await?;
    let mut contents = Contents::default();
    for (table, is_ours) in tables {
        let rows = AssertSqlSafe(format!("select count(*) from only {table}"));
        let rows: i64 = sqlx::query_scalar(rows)
            .fetch_one(&mut connection)
            .await
            .with_context(|| format!("The table {table} can't be read"))?;
        if is_ours {
            contents.tables += 1;
            contents.rows += rows as u64;
        }
    }
    connection.close().await?;
    Ok(contents)
}
