use std::{
    collections::HashSet,
    fs, io,
    io::{Read, Write},
    path::{Path, PathBuf},
};

use anyhow::{Context, ensure};
use sqlx::{Connection, PgConnection, postgres::PgConnectOptions};

/// Copies all databases of an [`Engine`](crate::Engine) together, while they are in use.
///
/// This is PostgreSQL's own way of making a base backup. The files change while they are copied, and the log of all
/// changes that comes with them lets PostgreSQL put everything right when it starts from the copy. Unlike a dump, it
/// needs no knowledge of what is inside, so it keeps whatever the AI has built.
#[derive(Clone)]
pub struct Snapshots {
    pub(crate) admin: PgConnectOptions,
    pub(crate) data: PathBuf,
    pub(crate) programs: PathBuf,
}

/// Has to be there, but its content is only useful to the running PostgreSQL.
const EMPTY: &[&str] =
    &["pg_wal", "pg_replslot", "pg_dynshmem", "pg_notify", "pg_serial", "pg_snapshots", "pg_subtrans"];
const LEFT_OUT: &[&str] = &["postmaster.pid", "postmaster.opts", "backup_label", "tablespace_map"];

impl Snapshots {
    /// Adds a copy to an archive, below `folder`. Unpacked into the folder of a new engine, it starts by itself.
    pub async fn add_to<W: Write + Send + 'static>(
        &self,
        mut archive: tar::Builder<W>,
        folder: &Path,
    ) -> anyhow::Result<tar::Builder<W>> {
        let name = self.data.file_name().context("the database is in a folder")?;
        let (data, target) = (self.data.clone(), folder.join(name));

        // PostgreSQL ends the backup if this connection closes, so it is safe to leave at any point.
        let mut admin = PgConnection::connect_with(&self.admin).await?;
        // Copying takes minutes on a slow disk, and somebody may be adding thousands of photos meanwhile. Without this,
        // PostgreSQL throws away the beginning of the log then, and nobody could start from the copy. It goes with the
        // connection, so that stays open until the log is copied.
        let keep = "select pg_create_physical_replication_slot('snapshot_' || pg_backend_pid(), true, true)";
        sqlx::query(keep).execute(&mut admin).await?;
        let first: String = sqlx::query_scalar("select pg_walfile_name(pg_backup_start('Private Home Hub', true))")
            .fetch_one(&mut admin)
            .await?;
        let (mut archive, data, target) = tokio::task::spawn_blocking(move || {
            add_folder(&mut archive, &data, &target, true)?;
            anyhow::Ok((archive, data, target))
        })
        .await??;
        let label: String =
            sqlx::query_scalar("select labelfile from pg_backup_stop(false)").fetch_one(&mut admin).await?;

        let archive = tokio::task::spawn_blocking(move || {
            add_bytes(&mut archive, &target.join("backup_label"), label.as_bytes())?;
            let mut has_first = false;
            for entry in fs::read_dir(data.join("pg_wal"))? {
                let entry = entry?;
                let name = entry.file_name();
                let is_log =
                    name.len() == 24 && name.to_str().is_some_and(|n| n.bytes().all(|b| b.is_ascii_hexdigit()));
                // The names count up, so everything before the first one is older than this copy.
                if is_log && name.to_str() >= Some(first.as_str()) {
                    has_first |= name.to_str() == Some(first.as_str());
                    add_file(&mut archive, &entry.path(), &target.join("pg_wal").join(&name))?;
                }
            }
            ensure!(has_first, "the log of what changed meanwhile is not complete");
            anyhow::Ok(archive)
        })
        .await??;
        admin.close().await?;
        Ok(archive)
    }
}

fn add_folder<W: Write>(archive: &mut tar::Builder<W>, from: &Path, to: &Path, top: bool) -> anyhow::Result<()> {
    let mut header = tar::Header::new_gnu();
    header.set_entry_type(tar::EntryType::Directory);
    header.set_mode(0o700);
    header.set_size(0);
    archive.append_data(&mut header, to, io::empty())?;
    let entries = match fs::read_dir(from) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        entries => entries?,
    };
    let entries = entries.collect::<io::Result<Vec<_>>>()?;
    let names = entries.iter().map(|entry| entry.file_name().into_string());
    let unlogged: HashSet<String> =
        names.flatten().filter_map(|name| Some(name.strip_suffix("_init")?.to_owned())).collect();
    for entry in entries {
        let name = entry.file_name();
        let name = name.to_str().context("PostgreSQL only uses plain names")?;
        if name.starts_with("pgsql_tmp") || (top && LEFT_OUT.contains(&name)) || is_emptied(name, &unlogged) {
            continue;
        }
        let kind = match entry.file_type() {
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            kind => kind?,
        };
        match kind.is_dir() {
            true if top && EMPTY.contains(&name) => add_folder(archive, Path::new(""), &to.join(name), false)?,
            true => add_folder(archive, &entry.path(), &to.join(name), false)?,
            false => add_file(archive, &entry.path(), &to.join(name))?,
        }
    }
    Ok(())
}

/// Whether this is what an unlogged table holds. PostgreSQL empties these whenever it starts from a copy, so all it needs is
/// the file that says how an empty one looks.
fn is_emptied(name: &str, unlogged: &HashSet<String>) -> bool {
    let table = name.split(['.', '_']).next().unwrap_or(name);
    unlogged.contains(table) && !name.ends_with("_init")
}

/// The file may grow, shrink or vanish at any moment.
fn add_file<W: Write>(archive: &mut tar::Builder<W>, from: &Path, to: &Path) -> anyhow::Result<()> {
    let file = match fs::File::open(from) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        file => file.with_context(|| format!("{} could not be read", from.display()))?,
    };
    let len = file.metadata()?.len();
    let mut header = tar::Header::new_gnu();
    header.set_mode(0o600);
    header.set_size(len);
    archive.append_data(&mut header, to, file.chain(io::repeat(0)).take(len))?;
    Ok(())
}

fn add_bytes<W: Write>(archive: &mut tar::Builder<W>, to: &Path, content: &[u8]) -> io::Result<()> {
    let mut header = tar::Header::new_gnu();
    header.set_mode(0o600);
    header.set_size(content.len() as u64);
    archive.append_data(&mut header, to, content)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_is_unlogged_is_left_out() {
        let unlogged = HashSet::from(["16401".to_owned()]);
        for (name, leaves) in [
            ("16401", true),
            ("16401.1", true),
            ("16401_fsm", true),
            ("16401_init", false),
            ("164010", false),
            ("16402", false),
            ("PG_VERSION", false),
        ] {
            assert_eq!(is_emptied(name, &unlogged), leaves, "{name}");
        }
    }
}
