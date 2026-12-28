//! Moving what the AI made from one database to another.

mod common;

use std::time::Duration;

use common::{BOOKS, Hub, all, does, has, hub, must, whole};
use hub_home::{
    Doer, HomeError, Moving, Someone, forget_about, move_between, own_tables, rooms::Crossing, shared::EVERYBODY,
};
use hub_protocol::contacts::Is;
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
    let Hub { engine, rooms, owner } = hub(&folder.path().join("postgres"), "").await;
    let (family, own) = (rooms.seen_by(EVERYBODY).await.unwrap(), rooms.seen_by(Uuid::from_u128(3)).await.unwrap());
    let (family_room, own_room) = (family.room().await.unwrap(), own.room().await.unwrap());
    family.ensure_person(LEO, "Leo").await.unwrap();
    own.ensure_person(LEO, "Leo").await.unwrap();
    // Somebody that only one person knows.
    must(&own_room, &format!("insert into entities (id, kind, name) values ('{FRIEND}', 'person', 'A secret friend'); insert into people values ('{FRIEND}')")).await;
    must(&own_room, BOOKS).await;
    must(&own_room,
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
    let before = futures::future::join_all(looks.iter().map(|look| all(&own_room, look))).await;
    let what = || Moving { tables: tables.clone(), rows: vec![], code: PAGE, ..Moving::default() };
    move_between(&own, &family, &what()).await.unwrap();

    for (look, before) in looks.iter().zip(&before) {
        assert_eq!(&all(&family_room, look).await, before, "{look}");
    }
    // Who is not known here stays unknown, and so does what does not belong to it.
    let refers = "select reader, gift_of from books where reader is not null or gift_of is not null";
    assert_eq!(all(&family_room, refers).await, [format!("{{\"reader\": \"{LEO}\", \"gift_of\": null}}")]);
    let names = "select name from entities where kind <> 'person'";
    assert_eq!(all(&family_room, names).await, [r#"{"name": "Heidi"}"#, r#"{"name": "Momo"}"#]);
    assert_eq!(family.people().await.unwrap().len(), 1);
    // It works as before: numbers go on, and so does what happens by itself.
    must(&family_room, "insert into shelves (name) values ('New'); insert into \"Reading notes\" (book, words) select id, 'x' from books where shelf = 2")
        .await;
    assert_eq!(
        all(&family_room, "select id, name from shelves where id > 1").await,
        [r#"{"id": 2, "name": "Low+++"}"#, r#"{"id": 3, "name": "New"}"#]
    );
    let mut left = all(&own_room, names).await;
    left.extend(all(&own_room, "select proname from pg_proc where pronamespace = 'public'::regnamespace and proname in ('dearest', 'count_notes')").await);
    assert_eq!(left, [r#"{"name": "The shop"}"#]);
    for table in ["books", "\"Reading notes\"", "shelves", "long_books"] {
        assert!(!has(&own_room, table).await, "{table}");
    }
    // Nobody reads there that somebody has deleted all of it.
    assert_eq!(all(&own, "select from hub.changes where became is null").await.len(), 0);

    // It can go back, but not to where something has the same name, or without what else is made of it.
    must(&own_room, "create table shelves (id int)").await;
    assert!(why(move_between(&family, &own, &what()).await).contains("same name"));
    must(&own_room, "drop table shelves").await;
    must(&family_room, "create view calendar_books as select id, 'x' as title from books").await;
    assert!(why(move_between(&family, &own, &what()).await).contains("Something else uses"));
    assert!(has(&family_room, "books").await && !has(&own_room, "books").await);
    must(&family_room, "drop view calendar_books").await;
    move_between(&family, &own, &what()).await.unwrap();
    assert_eq!(all(&own_room, "select dearest()").await, [r#"{"dearest": "Heidi"}"#]);

    // A single thing takes along what belongs to it, and leaves the others.
    let momo = Uuid::from_u128(11);
    let one = Moving { rows: vec![("entities", "id", momo)], ..Moving::default() };
    assert!(why(move_between(&own, &family, &one).await).contains("Something else uses"), "Heidi comes after it");
    must(
        &own_room,
        "update books set after = null; alter table books add column stars int; update books set stars = 5",
    )
    .await;
    move_between(&own, &family, &one).await.unwrap();
    let there = all(
        &family_room,
        "select e.name, b.stars, b.shelf, count(n) as notes from books b join entities e using (id)
        left join \"Reading notes\" n on n.book = b.id group by 1, 2, 3",
    )
    .await;
    assert_eq!(there, [r#"{"name": "Momo", "notes": 3, "shelf": null, "stars": 5}"#]);
    assert_eq!(all(&own_room, names).await, [r#"{"name": "Heidi"}"#, r#"{"name": "The shop"}"#]);

    // When something else changes the same at that moment, it begins again.
    let heidi = Uuid::from_u128(12);
    let mut other = own.connection().await.unwrap();
    let mut other = other.begin().await.unwrap();
    let change = format!("update entities set name = 'Heidi!' where id = '{heidi}'");
    sqlx::raw_sql(sqlx::AssertSqlSafe(change)).execute(&mut *other).await.unwrap();
    let in_the_way = async {
        while whole(&owner, "select from pg_stat_activity where wait_event_type = 'Lock'").await.is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        other.commit().await.unwrap();
    };
    let one = Moving { rows: vec![("entities", "id", heidi)], ..Moving::default() };
    let (moved, ()) = tokio::join!(move_between(&own, &family, &one), in_the_way);
    moved.unwrap();
    assert_eq!(all(&own_room, names).await, [r#"{"name": "The shop"}"#]);
    assert!(all(&family, names).await.contains(&r#"{"name": "Heidi!"}"#.to_owned()));
    engine.stop().await.unwrap();
}

/// Somebody whom Nora knows and who doesn't belong to this home.
const TEACHER: Uuid = Uuid::from_u128(21);

#[tokio::test]
async fn what_somebody_wrote_about_a_person_stays_when_others_get_to_know_that_person() {
    let folder = tempfile::tempdir().unwrap();
    let Hub { engine, rooms, owner } = hub(&folder.path().join("postgres"), "").await;
    let seen = async |by: u128| rooms.seen_by(Uuid::from_u128(by)).await.unwrap();
    let (family, nora, emil) = (rooms.seen_by(EVERYBODY).await.unwrap(), seen(3).await, seen(4).await);
    let (family_room, nora_room) = (family.room().await.unwrap(), nora.room().await.unwrap());
    family.ensure_person(LEO, "Leo").await.unwrap();
    must(
        &nora_room,
        &format!(
            "create table secrets (person uuid not null references people on delete cascade, words text);
             insert into entities (id, kind, name, attributes) values ('{TEACHER}', 'person', 'Kim', '{{\"a\": 1}}');
             insert into people (id, birthday, about) values ('{TEACHER}', '1990-05-04', 'Leo''s teacher');
             insert into secrets values ('{TEACHER}', 'Is looking for another job'), ('{LEO}', 'Gets a bike')"
        ),
    )
    .await;
    let who = "select e.name, e.kind, e.attributes, p.about, p.birthday, p.stands_in, p.at_home
        from people p join entities e using (id) where not p.at_home";
    let there = all(&nora_room, who).await;
    assert_eq!(all(&family_room, who).await.len(), 0);

    // Everyone at home gets to know the teacher, and only Nora what is between them.
    let alone = || Moving {
        rows: vec![("entities", "id", TEACHER), ("people", "id", TEACHER)],
        alone: true,
        ..Moving::default()
    };
    move_between(&nora, &family, &alone()).await.unwrap();
    assert_eq!(all(&family_room, who).await, there);
    assert!(!has(&family_room, "secrets").await);
    let left = r#"{"kind": "person", "name": "Kim", "about": "", "at_home": false, "birthday": null, "stands_in": true, "attributes": {}}"#;
    assert_eq!(all(&nora_room, who).await, [left]);
    assert_eq!(all(&nora_room, "select words from secrets").await.len(), 2);
    let known = nora.known(None).await.unwrap();
    assert_eq!(known, [Someone::at_home(LEO, "Leo")], "Whoever only stands in belongs to others");

    // They stand in for whatever the teacher becomes.
    must(&family_room, &format!("update entities set name = 'Kim Berg' where id = '{TEACHER}'")).await;
    assert!(family.set_at_home(TEACHER, true).await.unwrap());
    assert_eq!(nora.people().await.unwrap(), family.people().await.unwrap());
    assert!(all(&nora_room, who).await.is_empty());
    assert!(family.set_at_home(TEACHER, false).await.unwrap());
    assert_eq!(all(&nora_room, who).await, [left.replace("Kim", "Kim Berg")]);

    // Hidden again, the teacher takes along everything that others added, and nobody else sees any of it. But what somebody
    // has noted only for themselves is still theirs.
    must(&family_room, &format!("create table shoes (id uuid primary key references people on delete cascade, size int); insert into shoes values ('{TEACHER}', 41)")).await;
    let emil_room = emil.room().await.unwrap();
    must(&emil_room, &format!("create table wishes (id uuid primary key references people on delete cascade, words text); insert into wishes values ('{TEACHER}', 'Tea')")).await;
    let one = Moving { rows: vec![("entities", "id", TEACHER)], ..Moving::default() };
    move_between(&family, &nora, &one).await.unwrap();
    assert_eq!(all(&nora_room, who).await, [there[0].replace("Kim", "Kim Berg")]);
    assert_eq!(all(&nora_room, "select size from shoes").await, [r#"{"size": 41}"#]);
    assert_eq!(all(&nora_room, "select words from secrets").await.len(), 2);
    for others in [&family, &emil] {
        assert_eq!(all(others, "select from entities where kind = 'person'").await.len(), 1);
        assert_eq!(all(&others.room().await.unwrap(), "select from entities where kind = 'person'").await.len(), 1);
        assert_eq!(all(others, "select from hub.changes where became::text like '%Kim%'").await.len(), 0);
    }
    let shoes = "select from hub.changes where tab = 'hub.made_rows' and coalesce(became, was) ->> 'tab' = 'shoes'";
    assert!(all(&family, shoes).await.is_empty(), "Nobody finds out from the changes what belonged to the teacher");
    assert_eq!(whole(&owner, "select row ->> 'words' as words from hub.made_rows where tab = 'wishes'").await.len(), 1);

    // Everyone may know the teacher again, and then they find what they had. So they do after somebody has undone that the
    // teacher was deleted.
    move_between(&nora, &family, &alone()).await.unwrap();
    let wishes = "select words from wishes join people using (id)";
    assert_eq!(all(&emil_room, wishes).await, [r#"{"words": "Tea"}"#]);
    let deletes = Doer::new(Some(LEO), false);
    assert!(deletes.does(does(&family_room, &format!("delete from entities where id = '{TEACHER}'"))).await.unwrap());
    assert!(all(&emil_room, wishes).await.is_empty());
    assert_eq!(deletes.does(family.undo_deed(deletes.deed)).await.unwrap(), Some(0));
    assert_eq!(all(&emil_room, wishes).await, [r#"{"words": "Tea"}"#]);
    engine.stop().await.unwrap();
}

#[tokio::test]
async fn somebody_can_turn_out_to_be_an_organization() {
    let folder = tempfile::tempdir().unwrap();
    let Hub { engine, rooms, .. } = hub(&folder.path().join("postgres"), "").await;
    let family = rooms.seen_by(EVERYBODY).await.unwrap().room().await.unwrap();
    must(
        &family,
        &format!(
            "create table people_details (id uuid primary key references entities on delete cascade, number text, since date, size int);
             comment on column people_details.number is 'On every letter';
             create table organizations_details (id uuid primary key references entities on delete cascade, since text);
             insert into entities (id, kind, name) values ('{TEACHER}', 'person', 'City Clinic');
             insert into people (id, about, phones) values ('{TEACHER}', 'Dentist', '[\"1\"]');
             insert into people_details values ('{TEACHER}', 'A-17', '2026-03-04');"
        ),
    )
    .await;
    let nora = rooms.seen_by(Uuid::from_u128(3)).await.unwrap().room().await.unwrap();
    must(&nora, &format!("create table people_details (id uuid primary key references people on delete cascade, words text); insert into people_details values ('{TEACHER}', 'Loud music')")).await;
    family.turn_into(TEACHER, Is::Organization).await.unwrap();
    let now = "select e.kind, o.about, o.phones, d.number, d.since, exists (select from people) as is_person
        from organizations o join entities e using (id) join organizations_details d using (id)";
    let as_expected = r#"{"kind": "organization", "about": "Dentist", "since": "2026-03-04", "number": "A-17", "phones": ["1"], "is_person": false}"#;
    assert_eq!(all(&family, now).await, [as_expected]);
    assert!(all(&family, "select from people_details").await.is_empty());
    let own = "select e.name, d.words from organizations_details d join entities e using (id)";
    assert_eq!(all(&nora, own).await, [r#"{"name": "City Clinic", "words": "Loud music"}"#]);
    let about =
        "select col_description('organizations_details'::regclass, 3) as about, to_jsonb(d) ? 'size' as has_size
        from organizations_details d";
    assert_eq!(all(&family, about).await, [r#"{"about": "On every letter", "has_size": false}"#]);
    must(
        &family,
        "create table visits (at uuid references organizations); insert into visits select id from organizations",
    )
    .await;
    assert!(why(family.turn_into(TEACHER, Is::Person).await).contains("Something else uses"));
    assert_eq!(all(&family, now).await, [as_expected]);
    engine.stop().await.unwrap();
}

#[tokio::test]
async fn somebody_whom_a_few_know_can_be_private_again() {
    let folder = tempfile::tempdir().unwrap();
    let Hub { engine, rooms, owner } = hub(&folder.path().join("postgres"), "").await;
    let (emils, few) = (Uuid::from_u128(3), Uuid::from_u128(5));
    let (emil, circle) = (rooms.seen_by(emils).await.unwrap(), rooms.seen_by(few).await.unwrap());
    let is_in = "update hub.logins set knows = $2 where writes = $1";
    sqlx::query(is_in).bind(emils).bind(vec![EVERYBODY, few]).execute(&owner).await.unwrap();
    let room = emil.room().await.unwrap();
    let teacher = format!(
        "insert into entities (id, kind, name) values ('{TEACHER}', 'person', 'Kim');
         insert into people (id, birthday) values ('{TEACHER}', '1990-05-04')"
    );
    must(&room, &teacher).await;
    let who = "select e.name, p.birthday, p.stands_in from people p join entities e using (id)";
    let there = all(&room, who).await;
    let alone =
        Moving { rows: vec![("entities", "id", TEACHER), ("people", "id", TEACHER)], alone: true, ..Moving::default() };
    move_between(&emil, &circle, &alone).await.unwrap();
    assert_eq!(all(&circle.room().await.unwrap(), who).await, there);
    assert_eq!(all(&room, who).await, [r#"{"name": "Kim", "birthday": null, "stands_in": true}"#]);
    let one = Moving { rows: vec![("entities", "id", TEACHER)], ..Moving::default() };
    move_between(&circle, &emil, &one).await.unwrap();
    assert_eq!(all(&room, who).await, there);
    assert!(all(&circle.room().await.unwrap(), who).await.is_empty());
    engine.stop().await.unwrap();
}

#[tokio::test]
async fn what_the_ai_noted_about_something_goes_with_it() {
    let folder = tempfile::tempdir().unwrap();
    let Hub { engine, rooms, .. } = hub(&folder.path().join("postgres"), "").await;
    let (family, emil) = (rooms.seen_by(EVERYBODY).await.unwrap(), rooms.seen_by(Uuid::from_u128(3)).await.unwrap());
    let room = family.room().await.unwrap();
    let [party, trip] = [Uuid::from_u128(21), Uuid::from_u128(22)];
    must(
        &room,
        &format!(
            "create table plans (id int primary key, event uuid references entities on delete cascade, words text);
             insert into entities (id, kind, name) values ('{party}', 'event', 'Party'), ('{trip}', 'event', 'Trip');
             insert into plans values (1, '{party}', 'A cake'), (2, '{trip}', 'A tent')"
        ),
    )
    .await;
    must(&room, "update plans set words = words || ' from Oslo'").await;

    // One of them is a surprise from now on, and somebody deletes the other one.
    let mut tx = Crossing::begin(&family, &emil).await.unwrap();
    sqlx::query("delete from entities where id = $1").bind(party).execute(&mut *tx).await.unwrap();
    forget_about(&mut tx, &[party]).await.unwrap();
    tx.end().await.unwrap();
    must(&family, &format!("delete from entities where id = '{trip}'")).await;
    // Not even he has it any more after that, and both can forget it.
    forget_about(&mut emil.connection().await.unwrap(), &[party]).await.unwrap();
    for home in [&family, &emil] {
        assert_eq!(home.forgotten(&[party, trip]).await.unwrap(), [party]);
    }

    assert!(all(&room, "select from plans").await.is_empty());
    let known = async |words: &str| {
        all(&family, &format!("select from hub.changes where concat(was, became) like '%{words}%'")).await.len()
    };
    assert_eq!((known("A cake").await, known("A tent").await), (0, 3));
    engine.stop().await.unwrap();
}
