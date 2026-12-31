//! The hub's own smart home in a backup: its devices, their history, the automations' own values, and the keys of the
//! Matter and Thread networks. Without the keys, somebody would have to reset every device and add it again.
//!
//! The smart home is a program of its own that goes on while the hub makes a backup, and nobody else can read the files
//! that it has open. So it makes a copy of them. After a restore, the hub opens the safe with the recovery key, and the
//! smart home puts everything in its place when it starts the next time, because only it knows when nothing is open.

use std::{
    fs, io,
    path::{Path, PathBuf},
    time::SystemTime,
};

use anyhow::{Context, ensure};
use hub_blobs::Key;
use hub_house_line::{Ask, FOLDER, FROM_BACKUP, OPEN_FILES, RESTORED, SAFE, call};
use hub_safe::Safe;
use redb::Database;
use serde_json::Value;

use crate::{restore::remove, snapshot};

/// The files as they were at one moment, until this is dropped. None if this hub has no smart home.
pub(crate) async fn copy(data: &Path) -> anyhow::Result<Option<tempfile::TempDir>> {
    let home = data.join(FOLDER);
    if !home.join(OPEN_FILES[0]).exists() {
        return Ok(None);
    }
    let copy = tempfile::Builder::new().prefix("smart-home-").tempdir_in(data.join("backup"))?;
    match call(&home).await {
        Ok((line, _news)) => {
            line.ask::<Value>(&Ask::Copy { to: copy.path().into() }).await?;
        }
        // It doesn't run, so nobody has them open.
        Err(_) => {
            for name in OPEN_FILES {
                copy_closed(&home.join(name), &copy.path().join(name))?;
            }
        }
    }
    Ok(Some(copy))
}

fn copy_closed(from: &Path, to: &Path) -> anyhow::Result<()> {
    let mut from = match fs::File::open(from) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        from => from?,
    };
    from.try_lock_shared().context("the smart home runs, but it doesn't answer")?;
    io::copy(&mut from, &mut fs::File::create(to)?)?;
    Ok(())
}

pub(crate) fn add<W: io::Write>(
    archive: &mut tar::Builder<W>,
    data: &Path,
    copy: &Path,
    recovery: &Key,
) -> anyhow::Result<()> {
    let folder = Path::new(FOLDER);
    for name in OPEN_FILES {
        let file = copy.join(name);
        if file.exists() {
            snapshot::add_file(archive, &folder.join(name), &file)?;
        }
    }
    let safe = folder.join(SAFE);
    snapshot::keep(archive, data, &safe)?;
    if let Some((name, sealed)) = hub_safe::key_for_snapshot(&data.join(&safe), recovery)? {
        snapshot::add(archive, &safe.join(name), &sealed)?;
    }
    Ok(())
}

/// Opens the safe of a smart home that was just restored, which takes the recovery key. Then it waits for the smart home.
pub fn settle_smart_home(data: &Path, recovery: &Key) -> anyhow::Result<()> {
    let (from_backup, restored) = (data.join(FROM_BACKUP), data.join(RESTORED));
    if !from_backup.exists() {
        return Ok(());
    }
    ensure_opens(&from_backup, recovery)?;
    remove(&restored)?;
    fs::rename(&from_backup, &restored)?;
    Ok(())
}

fn ensure_opens(folder: &Path, recovery: &Key) -> anyhow::Result<()> {
    let safe = Safe::open(folder.join(SAFE), recovery)?;
    for name in safe.names("") {
        safe.get(&name)?;
    }
    Ok(())
}

/// Whether the smart home in an unpacked snapshot could take over. Looks at everything that is in it.
pub(crate) fn check(unpacked: &Path, data: &Path, made: SystemTime, recovery: &Key) -> anyhow::Result<()> {
    let folder = unpacked.join(FOLDER);
    let file = |folder: &Path| -> PathBuf { folder.join(OPEN_FILES[0]) };
    if !file(&folder).exists() {
        let since = fs::metadata(file(&data.join(FOLDER))).and_then(|here| here.created()).ok();
        ensure!(since.is_none_or(|since| since > made), "the smart home isn't in it");
        return Ok(());
    }
    for name in OPEN_FILES {
        let file = folder.join(name);
        if file.exists() {
            ensure!(Database::open(&file)?.check_integrity()?, "{name} is damaged");
        }
    }
    ensure_opens(&folder, recovery)
}

#[cfg(test)]
mod tests {
    use redb::{ReadableDatabase, ReadableTable, TableDefinition};

    use super::*;

    const TABLE: TableDefinition<'_, &str, &str> = TableDefinition::new("devices");

    #[tokio::test]
    async fn a_smart_home_comes_back_with_its_keys() {
        let (old, new) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let recovery = Key::generate().unwrap();
        fs::create_dir(old.path().join("backup")).unwrap();
        assert!(copy(old.path()).await.unwrap().is_none(), "there is none");
        let home = old.path().join(FOLDER);
        fs::create_dir(&home).unwrap();
        // It has a key of its own, which it never shows to the hub.
        Safe::open(home.join(SAFE), &Key::generate().unwrap()).unwrap().put("matter/keys", "secret").unwrap();
        for name in OPEN_FILES {
            let database = Database::create(home.join(name)).unwrap();
            let write = database.begin_write().unwrap();
            write.open_table(TABLE).unwrap().insert("lamp", name).unwrap();
            write.commit().unwrap();
        }

        let copied = copy(old.path()).await.unwrap().unwrap();
        let mut archive = tar::Builder::new(Vec::new());
        add(&mut archive, old.path(), copied.path(), &recovery).unwrap();
        let archive = archive.into_inner().unwrap();
        assert!(!archive.windows(6).any(|part| part == b"secret"));
        tar::Archive::new(archive.as_slice()).unpack(new.path()).unwrap();
        check(new.path(), old.path(), SystemTime::now(), &recovery).unwrap();
        assert!(
            check(new.path(), old.path(), SystemTime::now(), &Key::generate().unwrap()).is_ok(),
            "it was opened before"
        );

        fs::rename(new.path().join(FOLDER), new.path().join(FROM_BACKUP)).unwrap();
        settle_smart_home(new.path(), &recovery).unwrap();
        let restored = new.path().join(RESTORED);
        let safe = Safe::open(restored.join(SAFE), &Key::generate().unwrap()).unwrap();
        assert_eq!(safe.get("matter/keys").unwrap().unwrap().as_str(), "secret");
        let database = Database::open(restored.join(OPEN_FILES[1])).unwrap();
        let read = database.begin_read().unwrap();
        assert_eq!(read.open_table(TABLE).unwrap().get("lamp").unwrap().unwrap().value(), OPEN_FILES[1]);
        settle_smart_home(new.path(), &recovery).unwrap();
    }

    #[tokio::test]
    async fn a_test_notices_when_it_is_missing_or_damaged() {
        let (hub, unpacked) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let recovery = Key::generate().unwrap();
        let checked = |made| check(unpacked.path(), hub.path(), made, &recovery);
        checked(SystemTime::now()).unwrap();
        fs::create_dir(hub.path().join(FOLDER)).unwrap();
        fs::write(hub.path().join(FOLDER).join(OPEN_FILES[0]), "").unwrap();
        checked(SystemTime::UNIX_EPOCH).unwrap();
        let later = SystemTime::now() + std::time::Duration::from_secs(60);
        assert_eq!(checked(later).unwrap_err().to_string(), "the smart home isn't in it");
        fs::create_dir(unpacked.path().join(FOLDER)).unwrap();
        fs::write(unpacked.path().join(FOLDER).join(OPEN_FILES[0]), "half of it").unwrap();
        assert!(checked(later).is_err());
    }
}
