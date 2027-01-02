//! What a power cut leaves behind must not keep the hub from starting.
#![cfg(unix)]

use std::{
    fs,
    path::PathBuf,
    process::Command,
    time::{Duration, Instant},
};

use hub_postgres::Engine;

#[tokio::test]
async fn it_starts_when_something_else_has_the_number_of_its_process() {
    let folder = tempfile::tempdir().unwrap();
    let programs = std::env::var_os("HOMEHUB_POSTGRES_PROGRAMS").map(PathBuf::from);
    let start = async || Engine::start(folder.path(), programs.as_deref(), "secret").await.unwrap();

    let engine = start().await;
    let data = fs::read_dir(folder.path()).unwrap().flatten().map(|entry| entry.path());
    let file = data.into_iter().find(|path| path.join("PG_VERSION").exists()).unwrap().join("postmaster.pid");
    let left = fs::read_to_string(&file).unwrap();
    engine.stop().await.unwrap();

    let mut other = Command::new("sleep").arg("60").spawn().unwrap();
    let (_, rest) = left.split_once('\n').unwrap();
    fs::write(&file, format!("{}\n{rest}", other.id())).unwrap();
    let engine = start().await;
    assert!(sqlx::PgPool::connect_with(engine.admin().clone()).await.is_ok());
    engine.stop().await.unwrap();

    // The same with a hub that is about to be replaced by a restored one, which ends whatever still runs.
    fs::write(&file, format!("{}\n{rest}", other.id())).unwrap();
    Engine::halt(folder.path(), programs.as_deref()).await.unwrap();
    assert!(other.try_wait().unwrap().is_none(), "it ended another program");
    other.kill().unwrap();
    other.wait().unwrap();
}

#[tokio::test]
async fn it_waits_for_what_the_last_one_still_does() {
    let folder = tempfile::tempdir().unwrap();
    let programs = std::env::var_os("HOMEHUB_POSTGRES_PROGRAMS").map(PathBuf::from);
    let start = async || Engine::start(folder.path(), programs.as_deref(), "secret").await;

    let engine = start().await.unwrap();
    let busy = sqlx::PgPool::connect_with(engine.admin().clone()).await.unwrap();
    // Keeps the processor busy, because one that only waits notices at once that its parent is gone.
    let works = tokio::spawn(async move {
        let works = "do $$ declare until timestamptz := clock_timestamp() + interval '4 seconds';
                     begin while clock_timestamp() < until loop end loop; end $$";
        sqlx::query(works).execute(&busy).await
    });
    tokio::time::sleep(Duration::from_millis(300)).await;
    let first = hub_postgres::process_in(folder.path()).unwrap();
    assert!(Command::new("kill").args(["-s", "KILL", &first.to_string()]).status().unwrap().success());
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!works.is_finished(), "it has to be at work still");

    let engine = start().await.unwrap();
    assert!(sqlx::PgPool::connect_with(engine.admin().clone()).await.is_ok());
    engine.stop().await.unwrap();
    works.await.unwrap().ok();
}

#[tokio::test]
async fn whoever_waits_gets_the_database_back_soon() {
    let folder = tempfile::tempdir().unwrap();
    let programs = std::env::var_os("HOMEHUB_POSTGRES_PROGRAMS").map(PathBuf::from);
    let engine = Engine::start(folder.path(), programs.as_deref(), "secret").await.unwrap();
    let pool = sqlx::PgPool::connect_with(engine.admin().clone()).await.unwrap();
    let keeps = tokio::spawn(engine.clone().keep_running());
    for _ in 0..3 {
        tokio::time::sleep(Duration::from_millis(300)).await;
        let first = hub_postgres::process_in(folder.path()).unwrap();
        assert!(Command::new("kill").args(["-s", "KILL", &first.to_string()]).status().unwrap().success());
        let since = Instant::now();
        while sqlx::query("select 1").execute(&pool).await.is_err()
            || hub_postgres::process_in(folder.path()) == Some(first)
        {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let (waited, most) = (since.elapsed(), Duration::from_secs(4));
        assert!(waited < most, "it took {waited:?}");
        println!("{waited:?}");
    }
    keeps.abort();
    engine.stop().await.unwrap();
}
