//! Moving what the AI made from one database to another.

mod common;

use std::{path::PathBuf, time::Duration};

use common::{BOOKS, all, has, open, run};
use hub_home::{HomeError, Moving, move_between, own_tables};
use hub_postgres::Engine;
use sqlx::Connection;
use uuid::Uuid;

fn why<T: std::fmt::Debug>(answer: Result<T, HomeError>) -> String {
    match answer {
        Err(HomeError::Stays(why)) => why,
        other => panic!("{other:?}"),
    }
}

const LEO: Uuid = Uuid::from_u128(1);
const FRIEND: Uuid = Uuid::from_u128(2);

const PAGE: &str =
    "const view = () => [sql`select * from dearest()`, sql`select * from \"Reading notes\"`, sql`select from links`]";

#[tokio::test]
async fn what_the_ai_made_moves_with_everything_in_it() {
    let folder = tempfile::tempdir().unwrap();
    let programs = std::env::var_os("HOMEHUB_POSTGRES_PROGRAMS").map(PathBuf::from);
    let engine = Engine::start(&folder.path().join("postgres"), programs.as_deref(), "admin").await.unwrap();
    let (family, own) = (open(engine.admin(), "family").await, open(engine.admin(), "own").await);
    family.ensure_person(LEO, "Leo").await.unwrap();
    own.ensure_person(LEO, "Leo").await.unwrap();
    // Somebody that only one person knows.
    own.ensure_person(FRIEND, "A secret friend").await.unwrap();
    run(&own, BOOKS).await;
    run(
        &own,
        &format!(
            "insert into shelves (name) values ('Top'), ('Low');
             insert into entities (id, kind, name) values ('{momo}', 'book', 'Momo'), ('{heidi}', 'book', 'Heidi'),
                 ('{shop}', 'shop', 'The shop');
             insert into books (id, shelf, reader, gift_of, mood, moods, price, read_at, cover) values
                 ('{momo}', 2, '{LEO}', '{shop}', 'funny ''ha''', '{{sad}}', 1.23456789012345678901, '2026-02-03 04:05:06.789012+05', '\\x00ff');
             insert into books (id, reader, after) values ('{heidi}', '{FRIEND}', '{momo}');
             insert into \"Reading notes\" (book, words) values ('{momo}', 'Time, \"slow\"'), ('{momo}', e'two\\nlines');
             insert into links (from_id, relation, to_id) values
                 ('{LEO}', 'likes', '{momo}'), ('{momo}', 'is like', '{heidi}'), ('{heidi}', 'is from', '{shop}')",
            momo = Uuid::from_u128(11),
            heidi = Uuid::from_u128(12),
            shop = Uuid::from_u128(13),
        ),
    )
    .await;

    let tables = own_tables(&own, PAGE).await.unwrap();
    assert_eq!(tables.iter().map(String::as_str).collect::<Vec<_>>(), ["Reading notes", "books", "shelves"]);
    let looks = [
        "select id, shelf, mood, moods, price, read_at, cover, after, loud, added_at from books",
        "select * from \"Reading notes\"",
        "select * from shelves",
        "select dearest()",
        "select obj_description('shelves'::regclass) as one, col_description('books'::regclass, 7) as two",
        "select indexdef from pg_indexes where tablename in ('books', 'shelves', 'Reading notes')",
        "select conname, pg_get_constraintdef(oid) from pg_constraint where conrelid = 'books'::regclass",
        "select e.name, l.relation, o.name as other from links l join entities e on e.id = l.from_id
         join entities o on o.id = l.to_id where o.kind = 'book'",
    ];
    let before = futures::future::join_all(looks.iter().map(|look| all(&own, look))).await;
    let what = || Moving { tables: tables.clone(), rows: vec![], code: PAGE };
    move_between(&own, &family, &family, &what()).await.unwrap();

    for (look, before) in looks.iter().zip(&before) {
        assert_eq!(&all(&family, look).await, before, "{look}");
    }
    // Who is not known here stays unknown, and so does what does not belong to it.
    let refers = "select reader, gift_of from books where reader is not null or gift_of is not null";
    assert_eq!(all(&family, refers).await, [format!("{{\"reader\": \"{LEO}\", \"gift_of\": null}}")]);
    let names = "select name from entities where kind <> 'person'";
    assert_eq!(all(&family, names).await, [r#"{"name": "Heidi"}"#, r#"{"name": "Momo"}"#]);
    assert_eq!(family.people().await.unwrap().len(), 1);
    // It works as before: numbers go on, and so does what happens by itself.
    run(&family, "insert into shelves (name) values ('New'); insert into \"Reading notes\" (book, words) select id, 'x' from books where shelf = 2")
        .await;
    assert_eq!(
        all(&family, "select id, name from shelves where id > 1").await,
        [r#"{"id": 2, "name": "Low+++"}"#, r#"{"id": 3, "name": "New"}"#]
    );
    let mut left = all(&own, names).await;
    left.extend(all(&own, "select proname from pg_proc where pronamespace = 'public'::regnamespace and proname in ('dearest', 'count_notes')").await);
    assert_eq!(left, [r#"{"name": "The shop"}"#]);
    for table in ["books", "\"Reading notes\"", "shelves", "long_books"] {
        assert!(!has(&own, table).await, "{table}");
    }
    // Nobody reads there that somebody has deleted all of it.
    assert_eq!(all(&own, "select from hub.changes where became is null").await.len(), 0);

    // It can go back, but not to where something has the same name, or without what else is made of it.
    run(&own, "create table shelves (id int)").await;
    assert!(why(move_between(&family, &own, &family, &what()).await).contains("same name"));
    run(&own, "drop table shelves").await;
    run(&family, "create view calendar_books as select id, 'x' as title from books").await;
    assert!(why(move_between(&family, &own, &family, &what()).await).contains("Something else uses"));
    assert!(has(&family, "books").await && !has(&own, "books").await);
    run(&family, "drop view calendar_books").await;
    move_between(&family, &own, &family, &what()).await.unwrap();
    assert_eq!(all(&own, "select dearest()").await, [r#"{"dearest": "Heidi"}"#]);

    // A single thing takes along what belongs to it, and leaves the others.
    let momo = Uuid::from_u128(11);
    let one = Moving { rows: vec![("entities", "id", momo)], ..Moving::default() };
    assert!(
        why(move_between(&own, &family, &family, &one).await).contains("Something else uses"),
        "Heidi comes after it"
    );
    run(&own, "update books set after = null; alter table books add column stars int; update books set stars = 5")
        .await;
    move_between(&own, &family, &family, &one).await.unwrap();
    let there = all(
        &family,
        "select e.name, b.stars, b.shelf, count(n) as notes from books b join entities e using (id)
        left join \"Reading notes\" n on n.book = b.id group by 1, 2, 3",
    )
    .await;
    assert_eq!(there, [r#"{"name": "Momo", "notes": 3, "shelf": null, "stars": 5}"#]);
    assert_eq!(all(&own, names).await, [r#"{"name": "Heidi"}"#, r#"{"name": "The shop"}"#]);

    // When something else changes the same at that moment, it begins again.
    let heidi = Uuid::from_u128(12);
    let change = format!("values (gen_random_uuid(), false, 'entities', '{{\"id\": \"{heidi}\"}}')");
    run(&own, &format!("insert into hub.changes (deed, by_assistant, tab, became) {change}")).await;
    let mut other = own.connection().await.unwrap();
    let mut other = other.begin().await.unwrap();
    sqlx::query("delete from hub.changes").execute(&mut *other).await.unwrap();
    let in_the_way = async {
        while all(&own, "select from pg_stat_activity where wait_event_type = 'Lock'").await.is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        other.commit().await.unwrap();
    };
    let one = Moving { rows: vec![("entities", "id", heidi)], ..Moving::default() };
    let (moved, ()) = tokio::join!(move_between(&own, &family, &family, &one), in_the_way);
    moved.unwrap();
    assert_eq!(all(&own, names).await, [r#"{"name": "The shop"}"#]);
    engine.stop().await.unwrap();
}
