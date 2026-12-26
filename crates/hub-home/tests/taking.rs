//! Taking everything out of a database, and bringing it into one of another hub.

mod common;

use std::{collections::HashMap, path::PathBuf};

use common::{BOOKS, all, has, open, run};
use hub_home::{Doer, bring, rename, take};
use hub_postgres::Engine;
use hub_protocol::{Audience, data::DataCopy};
use uuid::Uuid;

const EMIL: Uuid = Uuid::from_u128(1);
const LEO: Uuid = Uuid::from_u128(2);
const EMIL_THERE: Uuid = Uuid::from_u128(3);

#[tokio::test]
async fn a_database_comes_along_to_another_hub() {
    let folder = tempfile::tempdir().unwrap();
    let programs = std::env::var_os("HOMEHUB_POSTGRES_PROGRAMS").map(PathBuf::from);
    let engine = Engine::start(&folder.path().join("postgres"), programs.as_deref(), "admin").await.unwrap();
    let (old, new) = (open(engine.admin(), "old").await, open(engine.admin(), "new").await);
    old.ensure_person(EMIL, "Emil").await.unwrap();
    old.ensure_person(LEO, "Leo").await.unwrap();
    new.ensure_person(EMIL_THERE, "Emil M").await.unwrap();
    run(&old, BOOKS).await;
    let [momo, heidi, letter] = [11, 12, 13].map(Uuid::from_u128);
    run(
        &old,
        &format!(
            "insert into shelves (name) values ('Top'), ('Low');
             insert into entities (id, kind, name) values ('{momo}', 'book', 'Momo'), ('{heidi}', 'book', 'Heidi'),
                 ('{letter}', 'letter', 'From the bank');
             create table letters (id uuid primary key references entities on delete cascade, words text);
             insert into letters values ('{letter}', 'Dear Emil');
             insert into books (id, shelf, reader, gift_of, mood, price, read_at, cover) values
                 ('{momo}', 2, '{EMIL}', '{letter}', 'funny ''ha''', 1.23456789012345678901, '2026-02-03 04:05:06.789012+05', '\\x00ff');
             insert into books (id, reader, after) values ('{heidi}', '{LEO}', '{momo}');
             insert into \"Reading notes\" (book, words) values ('{momo}', 'Time, \"slow\"'), ('{momo}', e'two\\nlines');
             insert into links (from_id, relation, to_id) values ('{momo}', 'is like', '{heidi}'), ('{heidi}', 'is from', '{letter}');
             alter table people add column shoes int",
        ),
    )
    .await;

    // The letters stay, with everything that only makes sense together with them.
    let copy = take(&old, EMIL, Audience::Private, &["letters"]).await.unwrap();
    assert!(copy.tables.iter().all(|table| table.name != "letters" && !table.name.starts_with('_')));
    let written = serde_json::to_vec(&copy).unwrap();
    assert!(!String::from_utf8_lossy(&written).contains("From the bank"));
    let mut copy: DataCopy = serde_json::from_slice(&written).unwrap();
    rename(&mut copy, &HashMap::from([(EMIL, EMIL_THERE)]));
    // Nobody lives there with this name, and whoever brings it does not add people.
    for table in copy.tables.iter_mut().filter(|table| table.name == "people") {
        table.rows.retain(|row| !row.get().contains(&LEO.to_string()));
    }

    let doer = Doer::new(Some(EMIL_THERE), false);
    let brought = doer.does(bring(&new, &copy)).await.unwrap();
    assert_eq!(brought.left_out, Vec::<String>::new());
    let looks = [
        "select id, shelf, mood, price, read_at, cover, after, loud, added_at from books",
        "select * from \"Reading notes\"",
        "select * from shelves",
        "select dearest()",
        "select col_description('books'::regclass, 7) as two",
        "select indexdef from pg_indexes where tablename in ('books', 'shelves', 'Reading notes')",
        "select from_id, relation, to_id from links where relation = 'is like'",
    ];
    for look in looks {
        assert_eq!(all(&new, look).await, all(&old, look).await, "{look}");
    }
    let refers = "select reader, gift_of from books where reader is not null or gift_of is not null";
    assert_eq!(all(&new, refers).await, [format!("{{\"reader\": \"{EMIL_THERE}\", \"gift_of\": null}}")]);
    assert_eq!(all(&new, "select from links").await.len(), 1);
    assert!(all(&new, "select * from people").await[0].contains("shoes"));
    assert_eq!(all(&new, "select name from entities where kind = 'person' order by 1").await.len(), 2);
    assert!(!has(&new, "letters").await);

    // Doing it again changes nothing, also not what somebody did with it meanwhile.
    run(&new, "update entities set name = 'Momo!' where kind = 'book' and name = 'Momo'").await;
    let again = bring(&new, &copy).await.unwrap();
    assert_eq!((again.new, again.left_out), (0, vec![]));
    assert_eq!(all(&new, "select from entities where name = 'Momo!'").await.len(), 1);

    // All of it is one thing that somebody did, and numbers go on.
    let deeds = "select deed from hub.changes where person is not null group by 1";
    assert_eq!(all(&new, deeds).await.len(), 1);
    run(&new, "insert into shelves (name) values ('New')").await;
    assert_eq!(all(&new, "select id from shelves where name = 'New'").await, [r#"{"id": 3}"#]);

    // Another shelf has the number that one of theirs had, which is said.
    run(&new, "delete from shelves; insert into shelves (id, name) overriding system value values (1, 'Mine')").await;
    let mixed = bring(&new, &copy).await.unwrap();
    assert_eq!((mixed.new, mixed.left_out.len()), (1, 1), "{mixed:?}");
    engine.stop().await.unwrap();
}
