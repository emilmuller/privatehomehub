//! Taking everything out of a database, and bringing it into one of another hub.

mod common;

use std::collections::HashMap;

use common::{BOOKS, Hub, all, has, hub, must};
use hub_home::{Doer, bring, rename, shared::EVERYBODY, take};
use hub_postgres::Database;
use hub_protocol::{Audience, data::DataCopy};
use sqlx::{AssertSqlSafe, PgPool};
use uuid::Uuid;

const EMIL: Uuid = Uuid::from_u128(1);
const LEO: Uuid = Uuid::from_u128(2);
const EMIL_THERE: Uuid = Uuid::from_u128(3);

#[tokio::test]
async fn a_database_comes_along_to_another_hub() {
    let folder = tempfile::tempdir().unwrap();
    let (here, there) = (hub(&folder.path().join("here"), "").await, hub(&folder.path().join("there"), "").await);
    let (old_family, new_family) =
        (here.rooms.seen_by(EVERYBODY).await.unwrap(), there.rooms.seen_by(EVERYBODY).await.unwrap());
    old_family.ensure_person(EMIL, "Emil").await.unwrap();
    old_family.ensure_person(LEO, "Leo").await.unwrap();
    new_family.ensure_person(EMIL_THERE, "Emil M").await.unwrap();
    let (old_home, new_home) =
        (here.rooms.seen_by(EMIL).await.unwrap(), there.rooms.seen_by(EMIL_THERE).await.unwrap());
    let (old, new) = (old_home.room().await.unwrap(), new_home.room().await.unwrap());
    must(&old, BOOKS).await;
    let [momo, heidi, letter] = [11, 12, 13].map(Uuid::from_u128);
    must(&old,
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
             insert into links (from_id, relation, to_id) values ('{momo}', 'is like', '{heidi}'), ('{heidi}', 'is from', '{letter}')",
        ),
    )
    .await;

    // The letters stay, with everything that only makes sense together with them.
    let copy = take(&old_home, EMIL, Audience::Private, &["letters"]).await.unwrap();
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
    let brought = doer.does(bring(&new_home, &copy)).await.unwrap();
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
    assert_eq!(all(&new, "select name from entities where kind = 'person' order by 1").await.len(), 2);
    assert!(!has(&new, "letters").await);

    // Doing it again changes nothing, also not what somebody did with it meanwhile.
    must(&new, "update entities set name = 'Momo!' where kind = 'book' and name = 'Momo'").await;
    let again = bring(&new_home, &copy).await.unwrap();
    assert_eq!((again.new, again.left_out), (0, vec![]));
    assert_eq!(all(&new, "select from entities where name = 'Momo!'").await.len(), 1);

    // All of it is one thing that somebody did, and numbers go on.
    let deeds = "select deed from hub.changes where person is not null group by 1";
    assert_eq!(all(&new_home, deeds).await.len(), 1);
    must(&new, "insert into shelves (name) values ('New')").await;
    assert_eq!(all(&new, "select id from shelves where name = 'New'").await, [r#"{"id": 3}"#]);

    // Another shelf has the number that one of theirs had, which is said.
    must(&new, "delete from shelves; insert into shelves (id, name) overriding system value values (1, 'Mine')").await;
    let mixed = bring(&new_home, &copy).await.unwrap();
    assert_eq!((mixed.new, mixed.left_out.len()), (1, 1), "{mixed:?}");

    // Somebody else can bring the same copy. It gets ids of its own, and nothing changes for the first one.
    let before = all(&new, "select * from entities order by id").await;
    let others = there.rooms.seen_by(Uuid::now_v7()).await.unwrap();
    let brought = bring(&others, &copy).await.unwrap();
    assert_eq!(brought.left_out, Vec::<String>::new());
    let others = others.room().await.unwrap();
    let after = "select b.id, a.name from books b join entities e on e.id = b.id join entities a on a.id = b.after";
    let theirs = all(&others, after).await;
    assert!(theirs.len() == 1 && theirs[0].contains("Momo") && !theirs[0].contains(&heidi.to_string()), "{theirs:?}");
    assert_eq!(all(&new, "select * from entities order by id").await, before);
    here.engine.stop().await.unwrap();
    there.engine.stop().await.unwrap();
}

/// Before the first public version, the family and each person had a database of their own.
#[tokio::test]
async fn what_people_had_before_comes_along() {
    let folder = tempfile::tempdir().unwrap();
    // What each of them has noted about somebody, in both ways.
    let noted = "
        create table opened (kind text, id text, primary key (kind, id));
        create table known (id uuid, word text, seen_by uuid not null default hub.writes(), primary key (seen_by, id))";
    let Hub { engine, rooms, .. } = hub(&folder.path().join("postgres"), noted).await;
    let administrator = PgPool::connect_with(engine.admin().clone()).await.unwrap();
    let former = async |name: &'static str, rows: &'static str| {
        const TABLES: &str = "
            create table entities (id uuid primary key, kind text not null, name text not null);
            create table people (id uuid primary key references entities, birthday date, at_home boolean not null default false,
                stands_in boolean not null default false);
            create table opened (kind text, id text, primary key (kind, id));
            create table known (id uuid primary key, word text);
            create table _sqlx_migrations (version bigint primary key);
            create schema hub;
            create table hub.origins (id bigint generated always as identity, tab text, key jsonb, says jsonb, source uuid,
                quote text, deed uuid, person uuid, by_assistant boolean, at timestamptz default now());";
        let database = Database { name, role: name, password: "former", max_connections: 5 };
        database.ensure(&administrator).await.unwrap();
        let pool = database.pool(engine.admin());
        sqlx::raw_sql(AssertSqlSafe(format!("{TABLES}{rows}"))).execute(&pool).await.unwrap();
        pool
    };
    let family = former(
        "home",
        "insert into entities values ('00000000-0000-0000-0000-000000000001', 'person', 'Emil Berg'),
             ('00000000-0000-0000-0000-000000000002', 'person', 'Leo');
         insert into people values ('00000000-0000-0000-0000-000000000001', '1990-05-03', true),
             ('00000000-0000-0000-0000-000000000002', '2019-08-09', true);
         insert into opened values ('person', '00000000-0000-0000-0000-000000000002');
         insert into known values ('00000000-0000-0000-0000-000000000002', 'our son')",
    );
    let own = former(
        "private_1",
        "insert into entities values ('00000000-0000-0000-0000-000000000002', 'person', 'Leo'),
             ('00000000-0000-0000-0000-000000000004', 'person', 'Kim');
         insert into people values ('00000000-0000-0000-0000-000000000002', null, false, true),
             ('00000000-0000-0000-0000-000000000004', '1980-01-02', false, false);
         insert into opened values ('person', '00000000-0000-0000-0000-000000000002');
         insert into known values ('00000000-0000-0000-0000-000000000002', 'my brother');
         create table presents (id serial primary key, who uuid references entities, what text);
         insert into presents (who, what) values ('00000000-0000-0000-0000-000000000002', 'A kite');
         create view dear as select what from presents where who is not null;
         insert into hub.origins (tab, key, says, source, quote, deed, by_assistant) values ('presents', '{\"id\": 1}',
             '{\"what\": \"A kite\"}', '00000000-0000-0000-0000-000000000005', 'A kite!', gen_random_uuid(), true)",
    );
    let (family, own) = (family.await, own.await);
    for again in [false, true] {
        let brought = rooms.bring_former(&family, EVERYBODY, &[]).await.unwrap();
        assert_eq!((brought.new > 0, brought.left_out), (!again, vec![]));
        let brought = rooms.bring_former(&own, EMIL, &[]).await.unwrap();
        assert_eq!((brought.new > 0, brought.left_out), (!again, vec![]));
    }

    let names = "select e.name, p.birthday from entities e join people p using (id) where e.seen_by = hub.writes()";
    let (home, own) = (rooms.seen_by(EVERYBODY).await.unwrap(), rooms.seen_by(EMIL).await.unwrap());
    // Nobody has a second Leo.
    assert_eq!(
        all(&home, names).await,
        [r#"{"name": "Emil Berg", "birthday": "1990-05-03"}"#, r#"{"name": "Leo", "birthday": "2019-08-09"}"#]
    );
    assert_eq!(all(&own, names).await, [r#"{"name": "Kim", "birthday": "1980-01-02"}"#]);
    // Both have noted something about Leo, and it is still about him.
    for (home, word) in [(&home, "our son"), (&own, "my brother")] {
        let noted = "select k.id::text = o.id as is_same, word from known k, opened o where k.seen_by = hub.writes()";
        assert_eq!(all(home, noted).await, [format!(r#"{{"word": "{word}", "is_same": true}}"#)]);
        let known = "select id from known where seen_by = hub.writes()";
        assert_eq!(all(home, known).await, [format!(r#"{{"id": "{LEO}"}}"#)]);
    }
    let room = own.room().await.unwrap();
    let presents = "select e.name, p.what, d.what as dear from presents p join entities e on e.id = p.who, dear d";
    assert_eq!(all(&room, presents).await, [r#"{"dear": "A kite", "name": "Leo", "what": "A kite"}"#]);
    assert!(!has(&home.room().await.unwrap(), "presents").await);
    // The hub still knows who said so.
    let source = Uuid::from_u128(5);
    assert_eq!(own.tables_resting_on(&[source]).await.unwrap(), [(source, "presents".to_owned())]);
    let known = own.origins("presents", r#"{"id": 1, "what": "A kite"}"#).await.unwrap();
    let known: Vec<_> =
        known.iter().map(|one| (one.rests_on.as_ref().unwrap().quote.as_str(), one.by_assistant)).collect();
    assert_eq!(known, [("A kite!", true)]);
    engine.stop().await.unwrap();
}
