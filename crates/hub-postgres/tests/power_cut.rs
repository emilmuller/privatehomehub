//! What a power cut leaves behind must not keep the hub from starting.
#![cfg(unix)]

use std::{fs, path::PathBuf, process::Command};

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
