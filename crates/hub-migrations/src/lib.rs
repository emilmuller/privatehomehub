//! Every feature has tables, and a folder with migrations that make and change them.
//!
//! A home can go from the official version to a fork and back. So a database may know migrations that this version does
//! not. If a fork made them, they are left alone: such a migration has [`FORK`] in front of its name and only adds
//! something, see `docs/your-own-version.md`. If not, the home was used with a newer version, and this one could break
//! what it does not know.

use sqlx::{
    AssertSqlSafe, PgConnection, PgPool,
    migrate::{MigrateError, Migrator},
};

/// What the name of a migration begins with if a fork added it to a feature of the official version, such as
/// `20270103120000_fork_garden.sql`.
pub const FORK: &str = "fork_";

/// Where a feature keeps track of its migrations if it has a database of its own.
const LIST: &str = "_sqlx_migrations";

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Your home was last used with a newer version of Private Home Hub. Install that version or a newer one")]
    Newer,
    #[error(transparent)]
    Migration(#[from] MigrateError),
}

impl From<sqlx::Error> for Error {
    fn from(error: sqlx::Error) -> Self {
        Self::Migration(error.into())
    }
}

/// Creates or updates the tables of a feature that has a database of its own.
pub async fn update(migrations: Migrator, pool: &PgPool) -> Result<(), Error> {
    update_with_list(migrations, LIST, &mut *pool.acquire().await?).await
}

/// The same for one that shares a database with others. `list` is the table in which it keeps track of its migrations.
pub async fn update_with_list(
    mut migrations: Migrator,
    list: &'static str,
    connection: &mut PgConnection,
) -> Result<(), Error> {
    let done = done(&migrations, list, connection).await?;
    migrations.dangerous_set_table_name(list);
    migrations.set_ignore_missing(done.has_a_fork);
    // `run` is the same, but cannot be sent between threads with a connection.
    Ok(migrations.run_direct(None, connection, false).await?)
}

/// Whether the tables of a feature are as this version needs them. The database may have had a part of its migrations,
/// and in any order, because parts of a feature that grow at the same time can get theirs out of order.
pub async fn is_done(migrations: &Migrator, list: &str, connection: &mut PgConnection) -> Result<bool, Error> {
    let done = done(migrations, list, connection).await?.known;
    Ok(!done.is_empty() && migrations.iter().all(|migration| done.contains(&migration.version)))
}

struct Done {
    known: Vec<i64>,
    has_a_fork: bool,
}

/// Which migrations a database has had. Fails if a newer version has left some there.
async fn done(migrations: &Migrator, list: &str, connection: &mut PgConnection) -> Result<Done, Error> {
    let is_there: bool =
        sqlx::query_scalar("select to_regclass($1) is not null").bind(list).fetch_one(&mut *connection).await?;
    let done: Vec<(i64, String)> = match is_there {
        true => {
            let done = format!("select version, description from {list} where success");
            sqlx::query_as(AssertSqlSafe(done)).fetch_all(connection).await?
        }
        false => Vec::new(),
    };
    let (known, unknown): (Vec<_>, Vec<_>) =
        done.into_iter().partition(|(version, _)| migrations.version_exists(*version));
    // In the database, the name has spaces.
    let of_a_fork = FORK.replace('_', " ");
    if !unknown.iter().all(|(_, name)| name.starts_with(&of_a_fork)) {
        return Err(Error::Newer);
    }
    Ok(Done { known: known.into_iter().map(|(version, _)| version).collect(), has_a_fork: !unknown.is_empty() })
}
