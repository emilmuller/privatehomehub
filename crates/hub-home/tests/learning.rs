//! What a real database knows about how people want things.

use std::path::PathBuf;

use hub_home::{Doer, Home, RestorePoints};
use hub_live::{Live, To};
use hub_postgres::{Database, Engine};
use jiff::{Timestamp, tz::TimeZone};
use sqlx::PgPool;
use uuid::Uuid;

#[tokio::test]
async fn it_knows_what_was_corrected_and_what_comes_up_again() {
    let folder = tempfile::tempdir().unwrap();
    let programs = std::env::var_os("HOMEHUB_POSTGRES_PROGRAMS").map(PathBuf::from);
    let engine = Engine::start(&folder.path().join("postgres"), programs.as_deref(), "admin").await.unwrap();
    let admin = engine.admin().clone();
    let database = Database { name: "home", role: "hub_home", password: "home", max_connections: 20 };
    let administrator = PgPool::connect_with(admin.clone()).await.unwrap();
    database.ensure(&administrator).await.unwrap();
    administrator.close().await;
    let restore_points = RestorePoints::new(admin.clone(), &database, &Live::default(), To::Everyone);
    let home = Home::open(database.pool(&admin), &restore_points, &Live::default(), To::Everyone).await.unwrap();
    let run = async |doer: Option<&Doer>, sql: &'static str| {
        let run = async { sqlx::raw_sql(sql).execute(&mut *home.connection().await.unwrap()).await.unwrap() };
        match doer {
            Some(doer) => doer.does(run).await,
            None => run.await,
        };
    };
    run(None, "create table groceries (id int primary key, name text, shop text, updated_at timestamptz)").await;
    home.announce_new_tables(&mut home.connection().await.unwrap()).await.unwrap();

    let [anna, bob] = [Uuid::now_v7(), Uuid::now_v7()];
    let (anna_does, bob_does) = (Doer::new(Some(anna), false), Doer::new(Some(bob), false));
    let assistant = Doer::new(Some(anna), true);
    run(Some(&assistant), "insert into groceries values (1, 'Milk', 'Rema'), (2, 'Bread', 'Rema')").await;
    run(Some(&anna_does), "insert into groceries values (3, 'Eggs', 'Rema')").await;
    // Only one of these says that the assistant was wrong. The next one changes what Anna wrote, and the last one nothing.
    run(Some(&anna_does), "update groceries set shop = 'Kiwi' where id = 1").await;
    run(Some(&anna_does), "update groceries set shop = 'Meny' where id in (1, 3)").await;
    run(Some(&bob_does), "update groceries set updated_at = now() where id = 2").await;
    let since = Timestamp::UNIX_EPOCH;
    let corrected = home.corrected(since, Some(anna), 10).await.unwrap();
    assert_eq!(corrected.len(), 1, "{corrected:?}");
    assert!(corrected[0].change.became.as_ref().unwrap().contains("Kiwi") && corrected[0].person == Some(anna));
    assert!(home.corrected(since, None, 10).await.unwrap().len() == 1);
    assert!(home.corrected(Timestamp::now(), None, 10).await.unwrap().is_empty());

    // Something is a habit when it happened on three days, whoever wrote it in which letters.
    for (id, name, person, days) in [
        (10, "Coffee", bob, 14),
        (11, "coffee ", bob, 7),
        (12, "Coffee", bob, 7),
        (13, "Tea", bob, 3),
        (14, "Tea", bob, 2),
        (15, "Tea", anna, 1),
    ] {
        sqlx::query(
            "insert into hub.changes (deed, at, person, by_assistant, tab, became)
             values ($1, now() - make_interval(days => $2), $3, false, 'groceries', jsonb_build_object('id', $4, 'name', $5))",
        )
        .bind(Uuid::now_v7())
        .bind(days)
        .bind(person)
        .bind(id)
        .bind(name)
        .execute(&mut *home.connection().await.unwrap())
        .await
        .unwrap();
    }
    let zone = TimeZone::get("Europe/Oslo").unwrap();
    assert!(home.repeated(since, None, &zone, 10).await.unwrap().is_empty());
    run(Some(&bob_does), "insert into groceries values (16, 'Coffee', 'Rema')").await;
    let repeated = home.repeated(since, Some(bob), &zone, 10).await.unwrap();
    assert_eq!(repeated.len(), 1, "{repeated:?}");
    let coffee = &repeated[0];
    assert_eq!((coffee.table.as_str(), coffee.name.as_str(), coffee.days.len()), ("groceries", "Coffee", 3));
    assert!(home.repeated(since, Some(anna), &zone, 10).await.unwrap().is_empty());
    engine.stop().await.unwrap();
}
