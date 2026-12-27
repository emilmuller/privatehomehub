//! Where the values of a row are from stays right, whatever happens to the row.

mod common;

use std::path::PathBuf;

use common::{open, run};
use hub_home::{Doer, Home, Origin, Rests};
use hub_postgres::Engine;
use sqlx::{AssertSqlSafe, Connection};
use uuid::Uuid;

async fn write(home: &Home, doer: &Doer, sql: &str, rests_on: &[Rests]) {
    doer.does(async {
        let mut connection = home.connection().await.unwrap();
        let mut tx = connection.begin().await.unwrap();
        sqlx::raw_sql(AssertSqlSafe(sql.to_owned())).execute(&mut *tx).await.unwrap();
        home.note_origins(&mut tx, rests_on).await.unwrap();
        tx.commit().await.unwrap();
    })
    .await;
}

async fn origins(home: &Home, table: &str, id: i32) -> Vec<Origin> {
    let row = format!("select hub.as_kept(t)::text from {table} t where id = {id}");
    let row: String =
        sqlx::query_scalar(AssertSqlSafe(row)).fetch_one(&mut *home.connection().await.unwrap()).await.unwrap();
    home.origins(table, &row).await.unwrap()
}

#[tokio::test]
async fn every_value_says_where_it_is_from() {
    let folder = tempfile::tempdir().unwrap();
    let programs = std::env::var_os("HOMEHUB_POSTGRES_PROGRAMS").map(PathBuf::from);
    let engine = Engine::start(&folder.path().join("postgres"), programs.as_deref(), "admin").await.unwrap();
    let home = open(engine.admin(), "home").await;
    run(
        &home,
        "create table services (id int primary key, day date, cost numeric, who text, done_at timestamptz, updated_at timestamptz);
         create table loose (what text)",
    )
    .await;
    let (anna, bob) = (Uuid::now_v7(), Uuid::now_v7());
    let [letter, bill] = ["on 3 May", "5400 kr"].map(|quote| Rests { source: Uuid::now_v7(), quote: quote.into() });
    let assistant = Doer::new(Some(bob), true);
    let columns = |origin: &Origin| origin.columns.join(" ");

    write(
        &home,
        &assistant,
        "insert into services (id, day, done_at) values (1, '2026-05-03', '2026-05-03 09:00+02'), (2, '2025-05-04', null);
         insert into loose values ('Nothing tells it from others')",
        std::slice::from_ref(&letter),
    )
    .await;
    let found = origins(&home, "services", 1).await;
    assert_eq!((found.len(), columns(&found[0])), (1, "day done_at".into()));
    assert_eq!((&found[0].rests_on, found[0].person, found[0].by_assistant), (&Some(letter.clone()), Some(bob), true));

    // Another source for another value of the same row.
    let bills = Doer::new(None, true);
    write(&home, &bills, "update services set cost = 5400, updated_at = now() where id = 1", &[bill.clone()]).await;
    let found = origins(&home, "services", 1).await;
    assert_eq!(found.iter().map(columns).collect::<Vec<_>>(), ["cost", "day done_at"]);
    assert_eq!(origins(&home, "services", 2).await.len(), 1);

    // Anna knows better, and nobody says any more that the letter says it.
    let corrects = Doer::new(Some(anna), false);
    write(&home, &corrects, "update services set day = '2026-05-04', done_at = null where id = 1", &[]).await;
    let found = origins(&home, "services", 1).await;
    assert_eq!(found.iter().map(columns).collect::<Vec<_>>(), ["day", "cost"]);
    assert_eq!((&found[0].rests_on, found[0].person, found[0].by_assistant), (&None, Some(anna), false));

    // Undone, it is from the letter again.
    let undoes = Doer::new(Some(anna), false);
    assert_eq!(undoes.does(home.undo_deed(corrects.deed)).await.unwrap(), Some(0));
    let found = origins(&home, "services", 1).await;
    assert_eq!(found.iter().map(columns).collect::<Vec<_>>(), ["cost", "day done_at"]);

    // What an app of the hub keeps is only noted if it rests on something.
    let trip = "insert into entities (id, kind, name) values (gen_random_uuid(), 'list', 'Trip')";
    write(&home, &Doer::new(Some(anna), false), trip, &[]).await;
    let noted = "select count(*) from hub.origins where tab = 'entities'";
    let count =
        async || -> i64 { sqlx::query_scalar(noted).fetch_one(&mut *home.connection().await.unwrap()).await.unwrap() };
    assert_eq!(count().await, 0);
    write(&home, &Doer::new(Some(anna), true), &trip.replace("Trip", "Cabin"), &[letter]).await;
    assert_eq!(count().await, 1);

    // Whatever is only known from a source goes with it.
    let memo = Rests { source: Uuid::now_v7(), quote: "Per cleaned it".into() };
    let both = "insert into services (id, day, who) values (3, '2026-06-01', 'Per'); update services set who = 'Per' where id = 1";
    write(&home, &assistant, both, std::slice::from_ref(&memo)).await;
    let tables = home.tables_resting_on(&[memo.source, bill.source]).await.unwrap();
    assert_eq!(tables.iter().map(|(_, table)| table.as_str()).collect::<Vec<_>>(), ["services", "services"]);
    let who = async || common::all(&home, "select id, who from services order by id").await;
    let (with, without) = (who().await, [r#"{"id": 1, "who": null}"#, r#"{"id": 2, "who": null}"#]);
    // Whoever deletes the source can still undo that, and then everything is from there again.
    let deletes = Doer::new(Some(anna), false);
    deletes.does(home.delete_known_from(memo.source)).await.unwrap();
    assert_eq!(who().await, without);
    assert_eq!(deletes.does(home.undo_deed(deletes.deed)).await.unwrap(), Some(0));
    assert_eq!((with.len(), who().await), (3, with));
    assert_eq!(origins(&home, "services", 3).await[0].rests_on, Some(memo.clone()));

    home.let_go_of(memo.source).await.unwrap();
    assert_eq!(who().await, without);
    assert_eq!(home.tables_resting_on(&[memo.source]).await.unwrap(), []);
    let words = common::all(&home, "select became from hub.changes where became ->> 'id' = '3'").await;
    assert!(words.is_empty(), "{words:?}");

    // Later, only what still stands there is kept.
    run(&home, "update hub.origins set at = at - interval '40 days'; delete from services where id = 2").await;
    run(&home, "update services set cost = 5500 where id = 1; select hub.forget_origins(30)").await;
    let left: Vec<String> = common::all(&home, "select says from hub.origins where tab = 'services'").await;
    assert_eq!(left.len(), 1, "{left:?}");
    assert_eq!(count().await, 1);
}
