//! What people change is written down in a real database, and can be undone and done again.

use std::path::PathBuf;

use hub_home::{Doer, Home, RestorePoints};
use hub_live::{Live, To};
use hub_postgres::{Database, Engine};
use sqlx::PgPool;
use uuid::Uuid;

/// Runs this in the name of somebody.
async fn run(home: &Home, doer: &Doer, sql: &'static str) {
    doer.does(async {
        // Each on a connection of its own, as if a request did several things.
        for statement in sql.split(";;") {
            sqlx::raw_sql(statement).execute(&mut *home.connection().await.unwrap()).await.unwrap();
        }
    })
    .await;
}

async fn names(home: &Home) -> Vec<String> {
    let names = "select name from entities where kind = 'list' order by name";
    sqlx::query_scalar(names).fetch_all(&mut *home.connection().await.unwrap()).await.unwrap()
}

#[tokio::test]
async fn whatever_somebody_did_can_be_undone_and_done_again() {
    let folder = tempfile::tempdir().unwrap();
    let programs = std::env::var_os("HOMEHUB_POSTGRES_PROGRAMS").map(PathBuf::from);
    let engine = Engine::start(&folder.path().join("postgres"), programs.as_deref(), "admin").await.unwrap();
    let admin = engine.admin().clone();
    let database = Database { name: "home", role: "hub_home", password: "home", max_connections: 20 };
    let administrator = PgPool::connect_with(admin.clone()).await.unwrap();
    database.ensure(&administrator).await.unwrap();
    administrator.close().await;
    let restore_points = RestorePoints::new(admin.clone(), &database, &Live::default(), To::Everyone);
    let open =
        async |pool: &PgPool| Home::open(pool.clone(), &restore_points, &Live::default(), To::Everyone).await.unwrap();
    let pool = database.pool(&admin);
    let home = open(&pool).await;
    let nobody = async |sql: &'static str| {
        sqlx::raw_sql(sql).execute(&mut *home.connection().await.unwrap()).await.unwrap();
    };
    nobody(
        "create table lists (id uuid primary key references entities on delete cascade, color text,
             version int not null default 1, raw json);
         create table steps (id int primary key, list uuid not null references lists on delete cascade, what text);
         create table noise (n int)",
    )
    .await;
    home.announce_new_tables(&mut home.connection().await.unwrap()).await.unwrap();
    home.leave_out_of_changes(&["noise"]).await.unwrap();
    nobody(
        "insert into entities (id, kind, name) values ('00000000-0000-0000-0000-000000000001', 'list', 'Trip');
         insert into lists (id, color, raw) values ('00000000-0000-0000-0000-000000000001', 'red', '{}');
         insert into steps select n, '00000000-0000-0000-0000-000000000001', 'Step ' || n from generate_series(1, 3) n",
    )
    .await;
    // What the hub does by itself is nobody's change.
    assert!(home.deeds(None, None, None, 10, 10).await.unwrap().is_empty());

    let [anna, bob] = [Uuid::now_v7(), Uuid::now_v7()];
    let renames = Doer::new(Some(anna), false);
    run(
        &home,
        &renames,
        "update entities set name = 'Cabin', updated_at = now() + interval '1 minute' where kind = 'list';;
         update lists set version = version + 1, color = 'blue';;
         update lists set color = color;;
         insert into noise values (1)",
    )
    .await;
    let deletes = Doer::new(Some(bob), true);
    run(&home, &deletes, "delete from entities where kind = 'list'").await;
    let deeds = home.deeds(None, None, None, 10, 3).await.unwrap();
    assert_eq!(deeds.iter().map(|deed| deed.id).collect::<Vec<_>>(), [deletes.deed, renames.deed]);
    assert_eq!((deeds[0].person, deeds[0].by_assistant, deeds[1].by_assistant), (Some(bob), true, false));
    // The list, what it is, and its three steps.
    assert_eq!((deeds[0].how_many, deeds[0].rows.len(), deeds[1].how_many), (5, 3, 2));
    assert_eq!(home.deeds(Some(deeds[0].at), None, None, 10, 3).await.unwrap().len(), 1);
    let trip = Uuid::from_u128(1);
    assert!(home.changed_by_assistant(&[trip]).await.unwrap().is_empty(), "it was done for Bob");
    assert_eq!(home.names_of_deleted(&[trip, anna]).await.unwrap(), [(trip, "list".into(), "Cabin".into())]);

    // Anna undoes it, and does it again.
    let undoes = Doer::new(Some(anna), false);
    assert_eq!(undoes.does(home.undo_deed(deletes.deed)).await.unwrap(), Some(0));
    assert_eq!(names(&home).await, ["Cabin"]);
    let steps: i64 = sqlx::query_scalar("select count(*) from steps")
        .fetch_one(&mut *home.connection().await.unwrap())
        .await
        .unwrap();
    assert_eq!(steps, 3);
    let deeds = home.deeds(None, None, None, 10, 3).await.unwrap();
    assert_eq!((deeds.len(), deeds[0].undone.unwrap().by), (2, Some(anna)));
    // Only once.
    assert_eq!(Doer::new(Some(anna), false).does(home.undo_deed(deletes.deed)).await.unwrap(), None);
    for _ in 0..2 {
        let again = Doer::new(Some(anna), false);
        assert_eq!(again.does(home.redo_deed(deletes.deed)).await.unwrap(), Some(0));
        assert!(names(&home).await.is_empty());
        assert_eq!(home.deeds(None, None, None, 10, 3).await.unwrap()[0].undone, None);
        let undoes = Doer::new(Some(bob), false);
        assert_eq!(undoes.does(home.undo_deed(deletes.deed)).await.unwrap(), Some(0));
        assert_eq!(names(&home).await, ["Cabin"]);
    }
    assert_eq!(home.deeds(None, None, None, 10, 3).await.unwrap().len(), 2);

    // Somebody has changed one of two things since. That one stays, and so does what somebody else did to it.
    run(&home, &Doer::new(Some(bob), false), "update lists set color = 'green', version = version + 1").await;
    let undoes = Doer::new(Some(bob), false);
    assert_eq!(undoes.does(home.undo_deed(renames.deed)).await.unwrap(), Some(1));
    assert_eq!(names(&home).await, ["Trip"]);
    // Nothing of a new table with another name is written down, and nobody does not have a name.
    assert_eq!(Doer::nobody(home.undo_deed(renames.deed)).await.unwrap(), None);

    // The hub starts again and still knows it.
    drop(home);
    pool.close().await;
    let pool = database.pool(&admin);
    let home = open(&pool).await;
    assert_eq!(home.deeds(None, None, None, 10, 3).await.unwrap().len(), 3);
    drop(home);
    pool.close().await;
    engine.stop().await.unwrap();
}
