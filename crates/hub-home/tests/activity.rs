//! What is written down of what the hub does.

mod common;

use std::{path::PathBuf, time::Instant};

use common::open;
use hub_home::{Circles, Entry, Journal, PrivateHomes};
use hub_live::Live;
use hub_postgres::{AccountDatabases, Database, Engine};
use hub_protocol::activity::Filter;
use sqlx::PgPool;
use uuid::Uuid;

const EMIL: Uuid = Uuid::from_u128(1);

#[tokio::test]
async fn nothing_is_lost_when_the_hub_stops() {
    let folder = tempfile::tempdir().unwrap();
    let programs = std::env::var_os("HOMEHUB_POSTGRES_PROGRAMS").map(PathBuf::from);
    let engine = Engine::start(&folder.path().join("postgres"), programs.as_deref(), "admin").await.unwrap();
    let family = open(engine.admin(), "home").await;
    let circles = Database { name: "circles", role: "circles", password: "circles", max_connections: 5 };
    let administrator = PgPool::connect_with(engine.admin().clone()).await.unwrap();
    circles.ensure(&administrator).await.unwrap();
    administrator.close().await;
    let live = Live::default();
    let circles = Circles::open(circles.pool(engine.admin()), live.clone()).await.unwrap();
    let accounts = AccountDatabases::new(engine.admin().clone(), |_| Ok("private".into()));
    let private = PrivateHomes::new(&accounts, vec![], live, circles);
    let journal = Journal::new(family.clone(), private.clone());

    // These wait for more of the same.
    journal.add(None, Entry::hub("photos", "Looked at a photo"));
    journal.add(None, Entry::hub("photos", "Looked at a photo"));
    journal.add(Some(EMIL), Entry::hub("mail", "Read new mail"));
    // Whoever writes this is stopped before it is written.
    let writing = journal.clone();
    let writer = tokio::spawn(async move { writing.write(None, Entry::hub("backup", "Made a backup")).await });
    tokio::task::yield_now().await;
    writer.abort();

    let began = Instant::now();
    journal.finish().await;
    assert!(began.elapsed().as_secs() < 5);
    let kept = family.activity(None, 10, Filter::Everything, None).await.unwrap();
    let mut titles: Vec<_> = kept.iter().map(|kept| kept.entry.title.as_str()).collect();
    titles.sort();
    assert_eq!(titles, ["Looked at a photo", "Made a backup"]);
    let private = private.open(EMIL).await.unwrap().home;
    let kept = private.activity(None, 10, Filter::Everything, None).await.unwrap();
    assert_eq!(kept.iter().map(|kept| kept.entry.title.as_str()).collect::<Vec<_>>(), ["Read new mail"]);
    engine.stop().await.unwrap();
}
