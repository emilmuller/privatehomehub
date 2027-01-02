//! Looking at a real database as if somebody had changed it.

use std::{collections::HashSet, path::PathBuf, time::Duration};

use hub_home::{Applied, Doer, Draft, Home, Preview, undo};
use hub_live::Live;
use hub_postgres::{Database, Engine};
use sqlx::{AssertSqlSafe, Connection, PgPool, postgres::PgConnectOptions};
use uuid::Uuid;

async fn open(name: &'static str, admin: &PgConnectOptions) -> Home {
    let database = Database { name, role: name, password: "home", max_connections: 20 };
    let administrator = PgPool::connect_with(admin.clone()).await.unwrap();
    database.ensure(&administrator).await.unwrap();
    administrator.close().await;
    Home::open(database.pool(admin), &Live::default()).await.unwrap()
}

/// What these statements would change. Nothing of it happens.
async fn draft(home: &Home, sql: &'static str) -> Draft {
    let mut connection = home.connection().await.unwrap();
    let mut tx = connection.begin().await.unwrap();
    let recording = undo::record(&mut tx).await.unwrap();
    sqlx::raw_sql(sql).execute(&mut *tx).await.unwrap();
    let recorded = recording.so_far(&mut tx).await.unwrap().unwrap();
    tx.rollback().await.unwrap();
    recorded.into()
}

async fn run(home: &Home, sql: &'static str) -> sqlx::Result<()> {
    sqlx::raw_sql(sql).execute(&mut *home.connection().await.unwrap()).await.map(drop)
}

/// All rows of a query, each as one text.
async fn rows(home: &Home, sql: &str) -> Vec<String> {
    sqlx::query_scalar(AssertSqlSafe(sql.to_owned())).fetch_all(&mut *home.connection().await.unwrap()).await.unwrap()
}

#[tokio::test]
async fn whoever_looks_at_a_preview_sees_the_changes_and_nobody_else_does() {
    let folder = tempfile::tempdir().unwrap();
    let programs = std::env::var_os("HOMEHUB_POSTGRES_PROGRAMS").map(PathBuf::from);
    let engine = Engine::start(&folder.path().join("postgres"), programs.as_deref(), "admin").await.unwrap();
    let (home, private) = (open("home", engine.admin()).await, open("private", engine.admin()).await);
    run(
        &home,
        "create table trips (id int generated always as identity primary key, place text not null, days int,
             packed jsonb not null default '[]', version int not null default 1);
         create table seats (trip int references trips on delete cascade, who text, primary key (trip, who));
         create view long_trips as select id, place from trips where days > 5;
         create view busy as select place || ' (' || count(who) || ')' as line from long_trips
             left join seats on trip = id group by id, place",
    )
    .await
    .unwrap();
    home.announce_new_tables(&mut home.connection().await.unwrap()).await.unwrap();
    run(
        &home,
        "insert into trips (place, days) values ('Oslo', 3), ('Rome', 7), ('Bern', 9);
         insert into seats values (1, 'Anna'), (2, 'Anna'), (2, 'Bob'), (3, 'Leo')",
    )
    .await
    .unwrap();

    let changes = "update trips set days = 8, packed = '[\"tent\"]' where place = 'Oslo';
        update trips set place = 'Oslo and Bergen' where place = 'Oslo';
        delete from trips where place = 'Bern';
        insert into trips (place, days) values ('Paris', 6);
        insert into seats select id, 'Bob' from trips where place = 'Paris';
        insert into trips (place) values ('Nowhere');
        delete from trips where place = 'Nowhere'";
    let planned = draft(&home, changes).await;
    let preview = Preview::new([(&home, planned.clone())]);
    let trips = "select concat_ws(' ', place, days, packed) from trips order by place";
    let busy = "select line from busy order by line";
    let as_it_is = ["Bern 9 []", "Oslo 3 []", "Rome 7 []"];
    let as_it_would_be = ["Oslo and Bergen 8 [\"tent\"]", "Paris 6 []", "Rome 7 []"];
    assert_eq!(preview.shows(rows(&home, trips)).await, as_it_would_be);
    assert_eq!(rows(&home, trips).await, as_it_is);
    // What was made on top of the tables before sees it as well, and what the changes take along is gone.
    assert_eq!(preview.shows(rows(&home, busy)).await, ["Oslo and Bergen (1)", "Paris (1)", "Rome (2)"]);
    assert_eq!(rows(&home, busy).await, ["Bern (1)", "Rome (2)"]);

    // Nothing can be written there, not even into a database that does not change.
    for home in [&home, &private] {
        for sql in ["delete from entities", "insert into entities (kind, name) values ('list', 'Trip')"] {
            assert!(preview.shows(run(home, sql)).await.is_err(), "{sql}");
        }
    }
    assert!(preview.shows(run(&home, "delete from public.trips")).await.is_err());
    // The connections were closed, so nobody gets one of them.
    run(&home, "update trips set days = days").await.unwrap();

    // Somebody who looks keeps nobody waiting, and sees at once what the others do meanwhile.
    preview
        .shows(async {
            let looking = home.connection().await.unwrap();
            let change = "set statement_timeout = 2000; update trips set days = 10 where place = 'Rome';
                          reset statement_timeout";
            Preview::none(run(&home, change)).await.unwrap();
            drop(looking);
            assert_eq!(rows(&home, trips).await[2], "Rome 10 []");
        })
        .await;

    // Somebody has changed something else about the same trip. The rest is exactly what was shown, and in one name.
    run(&home, "update trips set version = 2 where place = 'Oslo'").await.unwrap();
    assert!(home.still_fits(&planned).await.unwrap());
    let anna = Doer::new(Some(Uuid::now_v7()), true);
    let Applied::Made(recorded) = anna.does(home.apply(&planned)).await.unwrap() else { panic!("it still fits") };
    assert_eq!(rows(&home, trips).await, ["Oslo and Bergen 8 [\"tent\"]", "Paris 6 []", "Rome 10 []"]);
    assert_eq!(rows(&home, "select version::text from trips where place like 'Oslo%'").await, ["2"]);
    assert!(!recorded.rows.is_empty());
    let deed = home.deed(anna.deed).await.unwrap().expect("it is in the list of recent changes");
    assert_eq!((deed.person, deed.by_assistant), (anna.person, true));

    // Nobody applies it twice, and nothing of it happens when a part does not fit any more.
    assert_eq!(home.apply(&planned).await.unwrap(), Applied::Outdated);
    let later =
        draft(&home, "update trips set days = 1 where place = 'Rome'; delete from seats where who = 'Bob'").await;
    run(&home, "update trips set days = 12 where place = 'Rome'").await.unwrap();
    assert!(!home.still_fits(&later).await.unwrap());
    assert_eq!(home.apply(&later).await.unwrap(), Applied::Outdated);
    assert_eq!(rows(&home, "select who from seats where who = 'Bob'").await.len(), 2);
}

/// Everybody who wants something from a database shares a few connections.
#[tokio::test]
async fn nobody_waits_for_the_connections_of_a_preview() {
    let folder = tempfile::tempdir().unwrap();
    let programs = std::env::var_os("HOMEHUB_POSTGRES_PROGRAMS").map(PathBuf::from);
    let engine = Engine::start(&folder.path().join("postgres"), programs.as_deref(), "admin").await.unwrap();
    let home = open("home", engine.admin()).await;
    run(&home, "create table trips (id int primary key, place text not null)").await.unwrap();
    home.announce_new_tables(&mut home.connection().await.unwrap()).await.unwrap();
    let preview = Preview::new([(&home, draft(&home, "insert into trips values (1, 'Oslo')").await)]);

    // One more is for whoever listens to the tables.
    let all_at_once = async || {
        let all = (0..15).map(|_| home.connection());
        let all = futures::future::try_join_all(all);
        tokio::time::timeout(Duration::from_secs(5), all).await.expect("nobody waits for a connection").unwrap()
    };
    let who = "select pg_backend_pid()::text from trips";
    let mut shown = HashSet::new();
    for mut connection in preview.shows(all_at_once()).await {
        let pid: String = sqlx::query_scalar(who).fetch_one(&mut *connection).await.unwrap();
        shown.insert(pid);
    }
    tokio::time::sleep(Duration::from_millis(100)).await;
    for _ in 0..3 {
        assert!(shown.contains(&preview.shows(rows(&home, who)).await[0]), "it uses them again");
    }

    // All of them rest, and somebody else needs as many as there can be.
    let others = all_at_once().await;
    drop(others);
    assert!(rows(&home, "select place from trips").await.is_empty(), "they see nothing of it");
    assert_eq!(preview.shows(rows(&home, "select place from trips")).await, ["Oslo"]);

    // They are of no use to anybody once it is over.
    let last = preview.shows(rows(&home, who)).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    drop(preview);
    let is_there = format!("select pid::text from pg_stat_activity where pid = {}", last[0]);
    let is_gone = async {
        while !rows(&home, &is_there).await.is_empty() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(5), is_gone).await.expect("its connections are closed");
}
