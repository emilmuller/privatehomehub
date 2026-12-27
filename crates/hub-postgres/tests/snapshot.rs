//! A copy of the databases has to start on its own, whatever happened while it was made.

use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::mpsc::{Receiver, channel},
    time::Duration,
};

use hub_postgres::Engine;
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

#[tokio::test(flavor = "multi_thread")]
async fn a_copy_starts_although_much_was_written_meanwhile() {
    let programs = std::env::var_os("HOMEHUB_POSTGRES_PROGRAMS").map(PathBuf::from);
    let (home, copy) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let engine = Engine::start(home.path(), programs.as_deref(), "secret").await.unwrap();
    let pool = PgPool::connect_with(engine.admin().clone()).await.unwrap();
    let run = async |sql: &str| sqlx::raw_sql(AssertSqlSafe(sql.to_owned())).execute(&pool).await.map(drop).unwrap();
    run("create table photos (n int, about text); insert into photos values (0, 'the first')").await;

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
    engine.stop().await.unwrap();

    tar::Archive::new(fs::File::open(&archive).unwrap()).unpack(copy.path()).unwrap();
    let engine = Engine::start(&copy.path().join("postgres"), programs.as_deref(), "secret").await.unwrap();
    let pool = PgPool::connect_with(engine.admin().clone()).await.unwrap();
    let first: String = sqlx::query_scalar("select about from photos where n = 0").fetch_one(&pool).await.unwrap();
    assert_eq!(first, "the first");
    pool.close().await;
    engine.stop().await.unwrap();
}
