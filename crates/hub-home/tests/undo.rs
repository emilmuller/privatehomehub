//! Undoing what somebody changed in a real database, next to what others did in the meantime.

use std::path::PathBuf;

use hub_home::{Home, RestorePoints, undo};
use hub_live::{Live, To};
use hub_postgres::{Database, Engine};
use sqlx::{Connection, PgPool};

async fn change(home: &Home, statements: &str) -> Option<undo::Recorded> {
    let mut connection = home.connection().await.unwrap();
    let mut tx = connection.begin().await.unwrap();
    // The AI thinks in the time zone of the person, and whoever undoes it does not.
    sqlx::raw_sql("set local timezone = 'Asia/Tokyo'").execute(&mut *tx).await.unwrap();
    let recording = undo::record(&mut tx).await.unwrap();
    sqlx::raw_sql(sqlx::AssertSqlSafe(statements.to_owned())).execute(&mut *tx).await.unwrap();
    home.announce_new_tables(&mut tx).await.unwrap();
    let recorded = recording.end(&mut tx).await.unwrap();
    tx.commit().await.unwrap();
    recorded
}

async fn undo(home: &Home, recorded: &undo::Recorded) -> usize {
    let mut connection = home.connection().await.unwrap();
    let mut tx = connection.begin().await.unwrap();
    let stayed = undo::undo(&mut tx, recorded).await.unwrap();
    tx.commit().await.unwrap();
    stayed
}

#[tokio::test]
async fn changes_can_be_undone_next_to_those_of_others() {
    let folder = tempfile::tempdir().unwrap();
    let programs = std::env::var_os("HOMEHUB_POSTGRES_PROGRAMS").map(PathBuf::from);
    let engine = Engine::start(&folder.path().join("postgres"), programs.as_deref(), "admin").await.unwrap();
    let admin = engine.admin().clone();
    let database = Database { name: "home", role: "hub_home", password: "home", max_connections: 20 };
    let administrator = PgPool::connect_with(admin.clone()).await.unwrap();
    database.ensure(&administrator).await.unwrap();
    administrator.close().await;
    let restore_points = RestorePoints::new(admin.clone(), &database, &Live::default(), To::Everyone);
    let pool = database.pool(&admin);
    let home = Home::open(pool.clone(), &restore_points, &Live::default(), To::Everyone).await.unwrap();

    let run = async |sql: &'static str| {
        sqlx::raw_sql(sql).execute(&mut *home.connection().await.unwrap()).await.unwrap();
    };
    let state = async |table: &str| -> Vec<String> {
        let all = format!("select to_jsonb(t)::text from {table} t order by 1");
        sqlx::query_scalar(sqlx::AssertSqlSafe(all)).fetch_all(&mut *home.connection().await.unwrap()).await.unwrap()
    };
    run("create table chores (id int generated always as identity primary key, what text not null, who text, times numeric,
             tags text[], added_at timestamptz not null default now(), loud text generated always as (upper(what)) stored);
         create table steps (id int primary key, chore int not null references chores on delete cascade, what text);
         create table loose (what text, n int);
         insert into chores (what, who, times, tags) values
             ('Dishes', 'Leo', 1.23456789012345678901234567890, '{a,\"b, c\"}'), ('Trash', null, 2, null), ('Plants', 'Anna', 3, '{}');
         insert into steps values (1, 1, 'Wash'), (2, 1, 'Dry'), (3, 2, 'Carry');
         insert into loose values ('x', 1), ('x', 1), ('y', 2)")
    .await;
    home.announce_new_tables(&mut home.connection().await.unwrap()).await.unwrap();
    let before = (state("chores").await, state("steps").await, state("loose").await);

    // All kinds of changes, also the steps that go with a chore.
    let everything = "
        insert into chores (what, who) values ('Windows', 'Emil');
        update chores set who = 'Emil', what = 'Dish washer' where what = 'Dishes';
        update chores set who = 'Anna' where what = 'Windows';
        update chores set who = who;
        delete from chores where what = 'Trash';
        delete from chores where what = 'Dish washer';
        delete from loose where what = 'y';
        update loose set n = 5 where n = 1;
        create table books (id int primary key, title text, added_at timestamptz default now());
        insert into books values (1, 'Momo')";
    let recorded = change(&home, everything).await.unwrap();
    assert_eq!(recorded.tables, ["books"]);
    assert_eq!(state("chores").await.len(), 2);
    let again: undo::Recorded = serde_json::from_str(&serde_json::to_string(&recorded).unwrap()).unwrap();
    assert_eq!(undo(&home, &again).await, 0);
    let after = (state("chores").await, state("steps").await, state("loose").await);
    assert_eq!(after.0, before.0);
    assert_eq!(after.1, before.1);
    assert!(sqlx::raw_sql("select from books").execute(&pool).await.is_err());

    // What others did since stays, and so does what they did to the same thing.
    let recorded = change(
        &home,
        "update chores set who = 'Emil', times = 7 where what = 'Plants';
         insert into chores (what) values ('Attic'), ('Cellar');
         create table notes (id int primary key)",
    )
    .await
    .unwrap();
    run("update chores set tags = '{green}' where what = 'Plants'; update chores set who = 'Leo' where what = 'Attic';
         insert into chores (what) values ('Garage'); insert into notes values (1)")
    .await;
    assert_eq!(undo(&home, &recorded).await, 2);
    let chores: Vec<(String, Option<String>, String)> =
        sqlx::query_as("select what, who, concat(times, tags::text) from chores order by id")
            .fetch_all(&pool)
            .await
            .unwrap();
    let named =
        |what: &str| chores.iter().find(|(chore, ..)| chore == what).map(|(_, who, more)| (who.as_deref(), &**more));
    assert_eq!(named("Plants"), Some((Some("Anna"), "3{green}")));
    assert_eq!(named("Attic"), Some((Some("Leo"), "")));
    assert_eq!((named("Cellar"), named("Garage")), (None, Some((None, ""))));
    assert_eq!(state("notes").await.len(), 1);

    // Within one statement, what belongs to something is written down before the thing itself.
    let recorded = change(
        &home,
        "with chore as (insert into chores (what) values ('Oven') returning id)
         insert into steps select 9, id, 'Scrub' from chore",
    );
    let recorded = recorded.await.unwrap();
    assert_eq!(undo(&home, &recorded).await, 0);
    assert!(!state("chores").await.concat().contains("Oven") && !state("steps").await.concat().contains("Scrub"));

    // A new column goes with what was written into it, but not if somebody else has used it since.
    for (more, stayed) in [("", 0), ("update chores set room = 'Cellar' where what = 'Garage'", 1)] {
        let recorded =
            change(&home, "alter table chores add room text; update chores set room = 'Attic' where what = 'Attic'");
        let recorded = recorded.await.unwrap();
        if !more.is_empty() {
            run(more).await;
        }
        assert_eq!(undo(&home, &recorded).await, stayed);
        assert_eq!(state("chores").await.concat().contains("room"), stayed > 0);
    }

    // Nobody keeps what is too much, and nothing is kept when nobody asked for it.
    assert_eq!(change(&home, "insert into loose select 'z', n from generate_series(1, 3000) n").await, None);
    run("delete from loose").await;

    for statement in ["Create  table x (id int)", "-- more\nupdate x set y = 1", "alter table x add y int"] {
        assert!(undo::can_undo(statement), "{statement}");
    }
    for statement in
        ["drop table x", "alter table x drop y", "truncate x", "do $$ $$", "create function f()", "call p()"]
    {
        assert!(!undo::can_undo(statement), "{statement}");
    }
    engine.stop().await.unwrap();
}
