//! What the tables say when something in them changes.

mod common;

use std::{collections::BTreeSet, path::PathBuf, sync::Arc, time::Duration};

use common::run;
use hub_home::Home;
use hub_live::{Changed, Listening, Live};
use hub_postgres::{Database, Engine};
use sqlx::PgPool;

/// What has changed, and behind it what is only measured.
async fn heard(news: &mut Listening) -> (Vec<String>, Vec<String>) {
    let next = tokio::time::timeout(Duration::from_secs(10), news.next()).await;
    let Ok(Some(Changed::Topics(topics))) = next else { panic!("nothing was said") };
    let names = |all: &BTreeSet<Arc<str>>| all.iter().map(|topic| topic.to_string()).collect();
    (names(&topics), names(topics.measured()))
}

#[tokio::test]
async fn a_temperature_is_less_news_than_a_lamp() {
    let folder = tempfile::tempdir().unwrap();
    let programs = std::env::var_os("HOMEHUB_POSTGRES_PROGRAMS").map(PathBuf::from);
    let engine = Engine::start(&folder.path().join("postgres"), programs.as_deref(), "admin").await.unwrap();
    let database = Database { name: "home", role: "home", password: "home", max_connections: 20 };
    let administrator = PgPool::connect_with(engine.admin().clone()).await.unwrap();
    database.ensure(&administrator).await.unwrap();
    administrator.close().await;
    let live = Live::default();
    let home = Home::open(database.pool(engine.admin()), &live).await.unwrap();
    run(
        &home,
        "create table devices (name text primary key, is_on boolean, value double precision, details jsonb);
         create table notes (name text primary key, value double precision);
         insert into devices values ('lamp', false, null, '{}'), ('thermometer', null, 21.5, '{}');
         insert into notes values ('milk', 1);",
    )
    .await;
    home.measures("devices", &["value", "details"]).await.unwrap();

    let mut news = live.listen_for_all();
    // Whatever was said about the new tables.
    while tokio::time::timeout(Duration::from_millis(300), news.next()).await.is_ok() {}
    let one = |name: &str| vec![name.to_owned()];
    for (change, all, measured) in [
        ("update devices set value = 21.6 where name = 'thermometer'", one("devices"), one("devices")),
        ("update devices set value = value + 1, details = '{\"battery\": 90}'", one("devices"), one("devices")),
        ("update devices set is_on = true where name = 'lamp'", one("devices"), vec![]),
        ("update devices set is_on = not is_on, value = value + 1", one("devices"), vec![]),
        ("insert into devices values ('plug', false, 3, '{}')", one("devices"), vec![]),
        ("delete from devices where name = 'plug'", one("devices"), vec![]),
        // The same number once more is no news at all.
        ("update devices set value = value; update notes set value = 2", one("notes"), vec![]),
    ] {
        run(&home, change).await;
        assert_eq!(heard(&mut news).await, (all, measured), "{change}");
    }

    home.measures("devices", &["details"]).await.unwrap();
    run(&home, "update devices set value = 0").await;
    assert_eq!(heard(&mut news).await, (one("devices"), vec![]), "a newer hub can see it differently");
    engine.stop().await.unwrap();
}
