//! A copy of the databases has to start on its own, whatever happened while it was made.

use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::mpsc::{Receiver, channel},
    time::Duration,
};

use hub_postgres::{Contents, Engine};
use sqlx::{AssertSqlSafe, PgPool};

/// A place that takes nothing until somebody lets it, like a disk that is busy.
struct Busy {
    file: fs::File,
    until: Option<Receiver<()>>,
}

impl io::Write for Busy {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if let Some(until) = self.until.take() {
            until.recv().map_err(io::Error::other)?;
        }
        self.file.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

/// The file with the most in it.
fn largest(folder: &Path) -> PathBuf {
    let mut found: Vec<PathBuf> = vec![];
    let mut folders = vec![folder.to_owned()];
    while let Some(folder) = folders.pop() {
        for path in fs::read_dir(folder).unwrap().map(|entry| entry.unwrap().path()) {
            if path.is_dir() { folders.push(path) } else { found.push(path) }
        }
    }
    found.retain(|path| !path.components().any(|part| part.as_os_str() == "pg_wal"));
    found.into_iter().max_by_key(|path| path.metadata().unwrap().len()).unwrap()
}

/// Turns one bit in the middle around, as an old disk does. The second time, all is well again.
fn damage(file: &Path) {
    let mut content = fs::read(file).unwrap();
    let middle = content.len() / 2;
    content[middle] ^= 1;
    fs::write(file, content).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_copy_starts_although_much_was_written_meanwhile() {
    let programs = std::env::var_os("HOMEHUB_POSTGRES_PROGRAMS").map(PathBuf::from);
    let (home, copy) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let engine = Engine::start(home.path(), programs.as_deref(), "secret").await.unwrap();
    let pool = PgPool::connect_with(engine.admin().clone()).await.unwrap();
    let run = async |sql: &str| sqlx::raw_sql(AssertSqlSafe(sql.to_owned())).execute(&pool).await.map(drop).unwrap();
    run("create table photos (n int, about text); insert into photos values (0, 'the first')").await;
    // The way PostgreSQL leaves a database behind if the power goes out while it is deleted.
    run("create database deleted").await;
    run("update pg_database set datconnlimit = -2 where datname = 'deleted'").await;

    let (go_on, until) = channel();
    let archive = copy.path().join("copy.tar");
    let busy = Busy { file: fs::File::create(&archive).unwrap(), until: Some(until) };
    let snapshots = engine.snapshots();
    let making = tokio::spawn(async move {
        let archive = snapshots.add_to(tar::Builder::new(busy), Path::new("postgres")).await?;
        anyhow::Ok(archive.into_inner()?)
    });
    // Somebody adds so many photos that PostgreSQL would like to forget how it began.
    for n in 0..6 {
        run("insert into photos select n, repeat(md5(random()::text), 60) from generate_series(1, 60000) n").await;
        run("checkpoint").await;
        if n == 5 {
            go_on.send(()).unwrap();
        }
    }
    making.await.unwrap().unwrap();
    // PostgreSQL would keep the log of everything for ever if this stayed. The connection may still be closing.
    let slots = "select count(*) from pg_replication_slots";
    let ended = async {
        while sqlx::query_scalar::<_, i64>(slots).fetch_one(&pool).await.unwrap() > 0 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(10), ended).await.expect("PostgreSQL still keeps the log");
    pool.close().await;
    let home_programs = Engine::install(home.path(), programs.as_deref()).await.unwrap();

    // The hub finds out by itself that the copy works, next to the PostgreSQL that everybody uses.
    let copied = copy.path().join("postgres");
    tar::Archive::new(fs::File::open(&archive).unwrap()).unpack(copy.path()).unwrap();
    let try_out = async || Engine::try_out(&copied, &home_programs, "secret").await;
    assert_eq!(try_out().await.unwrap(), Contents { tables: 1, rows: 360_001 });
    let photos = largest(&copied);
    damage(&photos);
    let error = format!("{:#}", try_out().await.unwrap_err());
    assert!(error.contains("public.photos can't be read"), "{error}");
    assert_eq!(
        fs::read_dir(&copied).unwrap().flatten().filter(|it| it.path().join("postmaster.pid").exists()).count(),
        0
    );
    engine.stop().await.unwrap();

    damage(&photos);
    let engine = Engine::start(&copied, programs.as_deref(), "secret").await.unwrap();
    let pool = PgPool::connect_with(engine.admin().clone()).await.unwrap();
    let first: String = sqlx::query_scalar("select about from photos where n = 0").fetch_one(&pool).await.unwrap();
    assert_eq!(first, "the first");
    pool.close().await;
    engine.stop().await.unwrap();

    // If it doesn't even start, only the log of this PostgreSQL knows why, and that goes away with the copy.
    let data = fs::read_dir(&copied).unwrap().flatten().find(|it| it.path().join("global").exists()).unwrap();
    fs::remove_file(data.path().join("global/pg_control")).unwrap();
    let error = format!("{:#}", try_out().await.unwrap_err());
    assert!(error.contains("pg_control\""), "{error}");
    assert!(!error.contains("ready to accept connections"), "of an earlier start: {error}");
}
