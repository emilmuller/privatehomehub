//! Where the values of a row are from stays right, whatever happens to the row.

mod common;

use std::path::PathBuf;

use common::{Hub, all, does, has, hub, open, run, whole};
use hub_home::{
    Doer, Home, HomeError, Origin, Rests,
    rooms::{Kept, until_kept},
    shared::EVERYBODY,
};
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
    let who = async || all(&home, "select id, who from services order by id").await;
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
    let words = all(&home, "select became from hub.changes where became ->> 'id' = '3'").await;
    assert!(words.is_empty(), "{words:?}");

    // Later, only what still stands there is kept.
    run(&home, "update hub.origins set at = at - interval '40 days'; delete from services where id = 2").await;
    run(&home, "update services set cost = 5500 where id = 1; select hub.forget_origins(30)").await;
    let left: Vec<String> = all(&home, "select says from hub.origins where tab = 'services'").await;
    assert_eq!(left.len(), 1, "{left:?}");
    assert_eq!(count().await, 1);
}

/// The same for tables that the assistant has made, which are only words in the hub's database.
#[tokio::test]
async fn it_also_does_in_tables_of_the_assistant() {
    const EMIL: Uuid = Uuid::from_u128(1);
    let folder = tempfile::tempdir().unwrap();
    let Hub { engine, rooms, owner } = hub(folder.path(), "").await;
    let family = rooms.seen_by(EVERYBODY).await.unwrap();
    family.ensure_person(EMIL, "Emil").await.unwrap();
    let car =
        "insert into entities (id, kind, name) values ('00000000-0000-0000-0000-0000000000ca', 'car', 'The Volvo')";
    run(&family, car).await;
    let own = rooms.seen_by(EMIL).await.unwrap();
    let room = own.room().await.unwrap();
    let write = async |doer: &Doer, sql: &str, rests_on: &[Rests]| {
        let written = doer.does(until_kept(|| async {
            let mut connection = room.connection().await?;
            let mut tx = connection.begin().await?;
            let begun = room.begins(&mut tx).await?;
            sqlx::raw_sql(AssertSqlSafe(sql.to_owned())).execute(&mut *tx).await?;
            let Ok(mut hub) = room.into_hub(tx, begun).await? else { return Ok((Kept::No, ())) };
            own.note_origins(&mut hub, rests_on).await?;
            Ok::<_, HomeError>((Kept::by(hub).await?, ()))
        }));
        written.await.unwrap();
    };
    let look = "select e.name, t.* from tyres t join entities e using (id)";
    let columns = |origin: &Origin| origin.columns.join(" ");
    let [letter, bill] = ["225/45", "In May"].map(|quote| Rests { source: Uuid::now_v7(), quote: quote.into() });

    // The car belongs to the family, and what Emil notes about it is only theirs.
    let makes = Doer::new(Some(EMIL), true);
    let tyres = format!(
        "create table tyres (id uuid primary key references entities on delete cascade, size text, changed text, bad text);
         comment on column tyres.size is 'Written on the side';
         {car};
         insert into tyres (id, size) select id, '225/45' from entities where kind = 'car'"
    );
    write(&makes, &tyres, std::slice::from_ref(&letter)).await;
    assert!(all(&room, look).await[0].contains("The Volvo"));
    assert_eq!(whole(&owner, "select from entities where kind = 'car'").await.len(), 1);
    assert!(!has(&family.room().await.unwrap(), "tyres").await);
    run(&family, "update entities set name = 'The old Volvo' where kind = 'car'").await;
    assert!(all(&room, look).await[0].contains("The old Volvo"));
    let renames = "update entities set name = 'Mine' where kind = 'car'";
    assert!(!does(&room, renames).await.unwrap(), "it isn't");

    write(&Doer::new(Some(EMIL), true), "update tyres set changed = 'May'", std::slice::from_ref(&bill)).await;
    let row = async || all(&room, "select hub.as_kept(t) as row from tyres t").await[0].clone();
    let origins = async || {
        let row = row().await;
        own.origins("tyres", row.strip_prefix(r#"{"row": "#).unwrap().strip_suffix('}').unwrap()).await.unwrap()
    };
    assert_eq!(origins().await.iter().map(columns).collect::<Vec<_>>(), ["changed", "size"]);
    assert_eq!(own.tables_resting_on(&[letter.source]).await.unwrap(), [(letter.source, "tyres".into())]);

    // Somebody gives a column another name and removes one, and undoes that.
    write(&Doer::new(Some(EMIL), false), "select hub.rename_column('tyres', 'changed', 'new_since')", &[]).await;
    assert_eq!(origins().await.iter().map(columns).collect::<Vec<_>>(), ["new_since", "size"]);
    let removes = Doer::new(Some(EMIL), false);
    write(&removes, "select hub.remove_column('tyres', 'size')", &[]).await;
    assert!(!row().await.contains("size"));
    assert_eq!(removes.does(own.undo_deed(removes.deed)).await.unwrap(), Some(0));
    assert!(row().await.contains(r#""size": "225/45""#), "{}", row().await);
    let about = "select col_description('tyres'::regclass, attnum) as about from pg_attribute where attrelid = 'tyres'::regclass and attname = 'size'";
    assert_eq!(all(&room, about).await, [r#"{"about": "Written on the side"}"#]);
    assert_eq!(removes.does(own.redo_deed(removes.deed)).await.unwrap(), Some(0));
    assert!(row().await.contains(r#""size": null"#), "{}", row().await);
    assert_eq!(removes.does(own.undo_deed(removes.deed)).await.unwrap(), Some(0));

    // What is only known from a source goes with it, and the row with the last of it.
    own.let_go_of(bill.source).await.unwrap();
    assert!(row().await.contains(r#""new_since": null"#));
    assert!(
        whole(&owner, "select from hub.changes where became::text like '%May%' or was::text like '%May%'")
            .await
            .is_empty()
    );
    own.let_go_of(letter.source).await.unwrap();
    assert_eq!(all(&room, look).await, Vec::<String>::new());
    let left = "select from hub.changes where became::text like '%225/45%' or was::text like '%225/45%'";
    assert!(whole(&owner, left).await.is_empty());
    drop((room, own, family, rooms, owner));
    engine.stop().await.unwrap();
}
