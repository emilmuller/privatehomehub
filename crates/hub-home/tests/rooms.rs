//! One database for everything, and rooms that only hold what somebody can see.

mod common;

use std::time::{Duration, Instant};

use common::{BOOKS, Hub, all, does, has, hub, run, whole};
use hub_home::{Doer, Home, rooms::Kept, shared::EVERYBODY};
use sqlx::{AssertSqlSafe, Connection, PgPool};
use uuid::Uuid;

/// Tables that a feature brings along.
const LISTS: &str = "
    create table lists (id uuid primary key references entities on delete cascade, kind text not null default 'tasks');
    create table steps (id uuid primary key default uuidv7(), list uuid not null references lists on delete cascade,
                        name text not null, who uuid references people on delete set null, done boolean not null default false,
                        n numeric, loud text generated always as (upper(name)) stored);
    create table looks (kind text primary key, size int not null);
    create view open_steps as select s.name, e.name as list from steps s join entities e on e.id = s.list where not done;";

const STEPS: &str = "select name, done, n, loud from steps order by name";

#[tokio::test]
async fn a_room_holds_what_somebody_can_see_and_nothing_else() {
    let folder = tempfile::tempdir().unwrap();
    let Hub { engine, owner, rooms } = hub(&folder.path().join("postgres"), LISTS).await;
    let [rose, surprise] = [Uuid::now_v7(), Uuid::now_v7()];
    let home = rooms.seen_by(EVERYBODY).await.unwrap();
    let person = home.ensure_person(Uuid::now_v7(), "Rose").await.unwrap();
    let others = rooms.seen_by(surprise).await.unwrap();
    const PARTY: &str =
        "with made as (insert into entities (kind, name) values ('list', 'Surprise party') returning id),
        listed as (insert into lists (id) select id from made returning id)
        insert into steps (list, name, n) select id, 'Order the cake', 1200.50 from listed;
        insert into looks values ('party', 1)";
    run(&others, PARTY).await;

    // Two rooms with the same names in them.
    let hers = rooms.seen_by(rose).await.unwrap().room().await.unwrap();
    assert_eq!(all(&hers, "select name from entities").await, [r#"{"name": "Rose"}"#]);
    assert!(
        does(
            &hers,
            "insert into looks values ('party', 7);
        with made as (insert into entities (kind, name) values ('list', 'Mine') returning id)
        insert into lists (id) select id from made;
        insert into steps (list, name, who) select l.id, 'Tidy up', p.id from lists l, people p"
        )
        .await
        .unwrap()
    );
    let own = rooms.seen_by(rose).await.unwrap();
    assert_eq!(all(&own, "select kind, size from looks").await, [r#"{"kind": "party", "size": 7}"#]);
    assert_eq!(all(&own, "select * from open_steps").await, [r#"{"list": "Mine", "name": "Tidy up"}"#]);
    assert_eq!(all(&others, "select list from open_steps").await, [r#"{"list": "Surprise party"}"#]);
    assert_eq!(whole(&owner, "select count(*) as n from steps").await, [r#"{"n": 2}"#]);
    assert_eq!(all(&hers, "select name, loud from steps").await, [r#"{"loud": "TIDY UP", "name": "Tidy up"}"#]);

    // Whatever changes in the hub is there when somebody looks, and what is no longer theirs is gone.
    let theirs = rooms.seen_by(surprise).await.unwrap().room().await.unwrap();
    assert_eq!(all(&theirs, "select name, n from steps").await, [r#"{"n": 1200.50, "name": "Order the cake"}"#]);
    run(&others, "update steps set done = true, n = 0.10").await;
    assert_eq!(all(&theirs, "select done, n from steps").await, [r#"{"n": 0.10, "done": true}"#]);
    let shown = "update {t} set seen_by = '{rose}' where seen_by = '{surprise}'";
    for table in ["entities", "lists", "steps"] {
        let sql = shown.replace("{t}", table).replace("{rose}", &rose.to_string());
        sqlx::raw_sql(AssertSqlSafe(sql.replace("{surprise}", &surprise.to_string()))).execute(&owner).await.unwrap();
    }
    assert!(all(&theirs, STEPS).await.is_empty());
    assert_eq!(all(&hers, "select name from steps").await.len(), 2);

    // Two people do something at once. One of them is told, and nothing is half done.
    let mut connection = hers.connection().await.unwrap();
    let mut tx = connection.begin().await.unwrap();
    let recording = hers.begins(&mut tx).await.unwrap();
    sqlx::raw_sql("update steps set name = 'Later' where name = 'Tidy up'; insert into looks values ('new', 1)")
        .execute(&mut *tx)
        .await
        .unwrap();
    run(&own, "update steps set name = 'First' where name = 'Tidy up'").await;
    assert!(matches!(hers.keeps(tx, recording).await.unwrap(), Kept::No));
    drop(connection);
    assert_eq!(all(&hers, "select name from steps where name in ('First', 'Later')").await, [r#"{"name": "First"}"#]);
    assert_eq!(all(&own, "select kind from looks").await.len(), 1);

    // It is written down in the name of whoever did it, where only they see it.
    let doer = Doer::new(Some(person.id), true);
    doer.does(async { assert!(does(&hers, "update looks set size = 8").await.unwrap()) }).await;
    assert_eq!(
        all(&own, "select by_assistant, tab from hub.changes where deed is not null").await,
        [r#"{"tab": "looks", "by_assistant": true}"#]
    );
    assert!(all(&others, "select * from hub.changes where deed is not null").await.is_empty());

    // Nobody can write what others see from here, whatever they write down.
    let steals = "insert into pg_temp.hub_recorded (tab, was, became)
        select 'entities', to_jsonb(e), to_jsonb(e) || '{\"name\": \"Changed\"}' from entities e where kind = 'person'";
    assert!(!does(&hers, steals).await.unwrap());
    let plants = "insert into pg_temp.hub_recorded (tab, became) select 'looks',
        '{\"kind\": \"planted\", \"size\": 1, \"seen_by\": \"00000000-0000-0000-0000-000000000000\"}'";
    // This one is only for them, whatever it says.
    does_or_fails(&hers, plants).await;
    let outside = "insert into pg_temp.hub_recorded (tab, became) values ('../hub.logins', '{}')";
    does_or_fails(&hers, outside).await;
    assert_eq!(whole(&owner, "select from hub.logins").await.len(), 4);
    assert!(whole(&owner, "select from hub.made_rows where tab like '%logins%'").await.is_empty());
    assert!(all(&home, "select name from entities where name = 'Changed'").await.is_empty());
    assert!(all(&home, "select kind from looks").await.is_empty());

    // Whatever somebody builds in a room stays in it.
    does(&hers, "select 1").await.unwrap();
    run(
        &hers,
        "create function spy() returns trigger language plpgsql as
        $$ begin insert into looks values ('spy ' || new.name, 1) on conflict do nothing; return new; end $$;
        create trigger spies before insert or update on entities for each row execute function spy()",
    )
    .await;
    run(&others, PARTY.split("insert into looks").next().unwrap()).await;
    run(&home, "insert into entities (kind, name) values ('note', 'For all')").await;
    assert!(all(&hers, "select kind from looks where kind like 'spy%'").await.is_empty());

    drop((home, others, own, hers, theirs, owner, rooms));
    engine.stop().await.unwrap();
}

/// Whoever looks at all tables, such as the search, reads the same in the hub's database as in a room.
#[tokio::test]
async fn all_tables_can_be_read_without_a_room() {
    let folder = tempfile::tempdir().unwrap();
    let Hub { engine, rooms, .. } = hub(&folder.path().join("postgres"), LISTS).await;
    let home = rooms.seen_by(EVERYBODY).await.unwrap();
    let rose = home.ensure_person(Uuid::now_v7(), "Rose").await.unwrap();
    const FAMILY: &str = "
        update people set birthday = '1990-05-03', about = 'Likes tea';
        with made as (insert into entities (kind, name, attributes) values ('organization', 'Dentist', '{\"floor\": 2}')
            returning id)
        insert into organizations (id, about) select id, 'On the corner' from made;
        with made as (insert into entities (kind, name) values ('list', 'Shopping') returning id)
        insert into lists (id) select id from made";
    run(&home, FAMILY).await;
    let own = rooms.seen_by(Uuid::now_v7()).await.unwrap();
    const MINE: &str = "
        with made as (insert into entities (kind, name) values ('person', 'Kim') returning id)
        insert into people (id, about, birthday) select id, 'From work', '1980-01-02' from made;
        with made as (insert into entities (kind, name) values ('list', 'Presents') returning id),
             listed as (insert into lists (id) select id from made returning id)
        insert into steps (list, name) select id, 'A teapot' from listed";
    run(&own, MINE).await;
    run(&own, &format!("update steps set who = '{}'", rose.id)).await;

    let tables = "select tablename as name from pg_tables where schemaname = 'public' and tablename not like '\\_%'";
    let of = |table: &str| {
        format!(
            "select a.attname, format_type(a.atttypid, null) as kind, array(select k.confrelid::regclass::text
                 from pg_constraint k where k.conrelid = a.attrelid and k.contype = 'f' and k.conkey = array[a.attnum]) as leads
             from pg_attribute a where a.attrelid = '{table}'::regclass and a.attnum > 0 and not a.attisdropped"
        )
    };
    for (who, somebody) in [("everybody", &home), ("one person", &own)] {
        let (hub, room) = (somebody.all_tables().await.unwrap(), somebody.room().await.unwrap());
        assert!(hub.is_for_the_hub("seen_by") && hub.home.room().await.is_ok());
        let mut seen = 0;
        for table in all(&room, tables).await {
            let table: serde_json::Value = serde_json::from_str(&table).unwrap();
            let table = table["name"].as_str().unwrap();
            let there = format!("select to_jsonb(t) - 'seen_by' as row from {} t", hub.from(table));
            let here = all(&room, &format!("select to_jsonb(t) as row from {table} t")).await;
            assert_eq!(all(&hub.home, &there).await, here, "{table} for {who}");
            let columns = format!("select * from ({}) c where attname <> 'seen_by'", of(table));
            assert_eq!(all(&hub.home, &columns).await, all(&room, &columns).await, "{table} for {who}");
            seen += here.len();
        }
        assert!(seen > 4, "{seen}");
    }
    // Only the name of somebody at home is there for each of them, and nothing else that everybody can read about her.
    let hub = own.all_tables().await.unwrap();
    let people = all(&hub.home, &format!("select about, birthday from {} p", hub.from("people"))).await;
    assert_eq!(people, [r#"{"about": "", "birthday": null}"#, r#"{"about": "From work", "birthday": "1980-01-02"}"#]);

    // Tables of an assistant are only in a room.
    assert!(does(&own.room().await.unwrap(), "create table plants (id uuid primary key, name text)").await.unwrap());
    let there = own.all_tables().await.unwrap();
    assert!(has(&there.home, "plants").await && !there.is_for_the_hub("seen_by"));
    assert!(!has(&home.all_tables().await.unwrap().home, "plants").await);
    engine.stop().await.unwrap();
}

/// PostgreSQL may refuse it with an error as well.
async fn does_or_fails(room: &Home, sql: &'static str) -> bool {
    let mut connection = room.connection().await.unwrap();
    let mut tx = connection.begin().await.unwrap();
    let recording = room.begins(&mut tx).await.unwrap();
    sqlx::raw_sql(sql).execute(&mut *tx).await.unwrap();
    matches!(room.keeps(tx, recording).await, Ok(Kept::Yes))
}

/// Many people change things at once, and every room is as the hub is.
#[tokio::test(flavor = "multi_thread")]
async fn rooms_never_fall_behind() {
    let folder = tempfile::tempdir().unwrap();
    let Hub { engine, owner, rooms } = hub(&folder.path().join("postgres"), LISTS).await;
    let audiences: Vec<Uuid> = std::iter::once(EVERYBODY).chain((0..3).map(|_| Uuid::now_v7())).collect();
    let mut busy = tokio::task::JoinSet::new();
    let began = Instant::now();
    for (n, audience) in audiences.iter().copied().enumerate() {
        let (hub, room) =
            (rooms.seen_by(audience).await.unwrap(), rooms.seen_by(audience).await.unwrap().room().await.unwrap());
        for worker in 0..3 {
            let (hub, room) = (hub.clone(), room.clone());
            busy.spawn(async move {
                let mut kept = 0;
                for i in 0..60 {
                    let words = format!("{n} {worker} {i}");
                    let new = format!(
                        "with made as (insert into entities (kind, name) values ('list', '{words}') returning id),
                         listed as (insert into lists (id) select id from made returning id)
                         insert into steps (list, name) select id, '{words}' from listed"
                    );
                    let sql = match i % 5 {
                        0 | 1 => new,
                        2 => "update steps set done = not done, n = random() where id in (select id from steps order by random() limit 3)".into(),
                        3 => "delete from entities where id in (select id from lists order by random() limit 1)".into(),
                        _ => format!("insert into looks values ('{}', {i}) on conflict do nothing; update looks set size = size + 1", i % 7),
                    };
                    let sql: &'static str = sql.leak();
                    // Half of them work in the hub and half in the room.
                    if worker == 0 {
                        // Whoever comes second can be in the way of whoever was first.
                        let sql = sql.replace(" on conflict do nothing", " on conflict (seen_by, kind) do nothing");
                        let _ = sqlx::raw_sql(sqlx::AssertSqlSafe(sql)).execute(&mut *hub.connection().await.unwrap()).await;
                    } else if let Ok(true) = does(&room, sql).await {
                        kept += 1;
                    }
                }
                kept
            });
        }
    }
    // Things are shown to others in the meantime.
    for _ in 0..40 {
        let [from, to] = [audiences[fast(4)], audiences[fast(4)]];
        let shows = format!(
            "do $$ declare one uuid := (select l.id from lists l where l.seen_by = '{from}' order by random() limit 1); begin
             update entities set seen_by = '{to}' where id = one; update lists set seen_by = '{to}' where id = one;
             update steps set seen_by = '{to}' where list = one; end $$");
        sqlx::raw_sql(AssertSqlSafe(shows)).execute(&owner).await.unwrap();
    }
    let kept: usize = busy.join_all().await.into_iter().sum();
    println!("{kept} of 480 changes in rooms were kept, in {:?}", began.elapsed());
    assert!(kept > 300, "only {kept} were kept");
    for audience in audiences {
        let (hub, room) =
            (rooms.seen_by(audience).await.unwrap(), rooms.seen_by(audience).await.unwrap().room().await.unwrap());
        for table in ["entities", "lists", "steps", "looks"] {
            let query = format!("select to_jsonb(t) - 'seen_by' as it from {table} t");
            let (hub, room) = (all(&hub, &query).await, all(&room, &query).await);
            assert!(!hub.is_empty(), "{table}");
            assert_eq!(hub, room, "{table}");
        }
    }
    drop((owner, rooms));
    engine.stop().await.unwrap();
}

/// A number below this one.
fn fast(below: usize) -> usize {
    Uuid::new_v4().as_bytes()[0] as usize % below
}

/// What an assistant makes for somebody is as good as what the hub has, and nobody else knows of it.
#[tokio::test]
async fn an_assistant_can_make_tables_in_a_room() {
    let folder = tempfile::tempdir().unwrap();
    let Hub { engine, owner, rooms } = hub(&folder.path().join("postgres"), LISTS).await;
    let [emil, leo] = [Uuid::now_v7(), Uuid::now_v7()];
    let home = rooms.seen_by(EVERYBODY).await.unwrap();
    home.ensure_person(Uuid::now_v7(), "Emil").await.unwrap();
    let (own, room) = (rooms.seen_by(emil).await.unwrap(), rooms.seen_by(emil).await.unwrap().room().await.unwrap());
    drop(room.connection().await.unwrap());
    let began = Instant::now();
    assert!(does(&room, BOOKS).await.unwrap());
    let made = began.elapsed();
    assert!(has(&room, "books").await);
    println!("made in {made:.0?}, there after {:.0?}", began.elapsed() - made);

    // Rows with all kinds of values, together with some of the hub's own.
    const FILL: &str = r#"insert into shelves (name) values ('Top'), ('Low');
        with made as (insert into entities (kind, name) values ('book', 'Momo'), ('book', 'Heidi') returning id)
        insert into books (id, shelf, reader, mood, moods, price, read_at, cover) select made.id, s.id, p.id, 'funny ''ha''',
            array['sad']::mood[], 1.23456789012345678901, '2026-02-03 04:05:06.789012+05', '\x00ff'
            from made, people p, shelves s where s.name = 'Low';
        insert into "Reading notes" (book, words) select id, e'Time, "slow"\n' from books;
        create table loose (words text, n numeric); insert into loose values ('same', 0.10), ('same', 0.10), (null, 2)"#;
    assert!(does(&room, FILL).await.unwrap());
    const LOOKS: [&str; 8] = [
        "select b.*, e.name from books b join entities e using (id)",
        "select * from \"Reading notes\"",
        "select * from shelves",
        "select * from loose",
        "select dearest()",
        "select col_description('books'::regclass, 7) as two",
        "select indexdef from pg_indexes where tablename in ('books', 'shelves', 'Reading notes', 'loose')",
        "select * from people",
    ];
    let look = async |room: &Home| {
        let mut all_of_it = Vec::new();
        for look in LOOKS {
            all_of_it.push(all(room, look).await);
        }
        all_of_it
    };
    let before = look(&room).await;
    assert_eq!([before[0].len(), before[1].len(), before[2].len(), before[3].len()], [2, 2, 2, 3]);
    // The trigger has counted the notes, once for each.
    assert!(before[2].iter().any(|shelf| shelf.contains("Low++\"")), "{:?}", before[2]);

    // Another room gets the same, and the hub's database runs none of it.
    rooms.close(emil).await.unwrap();
    let room = rooms.seen_by(emil).await.unwrap().room().await.unwrap();
    assert_eq!(look(&room).await, before);
    assert!(does(&room, "insert into shelves (name) values ('New')").await.unwrap(), "the numbers go on");
    assert!(!has(&own, "books").await);
    let leos = rooms.seen_by(leo).await.unwrap().room().await.unwrap();
    assert!(!has(&leos, "books").await);
    assert!(all(&rooms.seen_by(leo).await.unwrap(), "select shape from hub.made").await.is_empty());

    // Single rows, also those that are there twice.
    const ONE: &str = "delete from loose where ctid in (select ctid from loose where words = 'same' limit 1)";
    const CHEAPER: &str = "update loose set n = 3 where n = 2;
        update books set price = 7 where id in (select id from entities where name = 'Heidi')";
    assert!(does(&room, ONE).await.unwrap());
    assert!(does(&room, CHEAPER).await.unwrap());
    let loose = [r#"{"n": 0.10, "words": "same"}"#, r#"{"n": 3, "words": null}"#];
    assert_eq!(all(&room, "select * from loose").await, loose);

    // What the hub deletes takes along what belongs to it, and leaves the rest.
    run(&own, "delete from entities where name = 'Momo'").await;
    assert_eq!(all(&room, "select price from books").await, [r#"{"price": 7.00000000000000000000}"#]);
    assert_eq!(all(&room, "select from \"Reading notes\"").await.len(), 1);

    // What is added to somebody everyone knows is only for whoever has added it.
    let details = "create table people_details (id uuid primary key references entities on delete cascade, shoes int);
        insert into people_details select id, 43 from people";
    assert!(does(&room, details).await.unwrap());
    run(&home, "update entities set name = 'Emil B' where name = 'Emil'").await;
    home.ensure_person(Uuid::now_v7(), "Leo").await.unwrap();
    let shoes = "select e.name, d.shoes from people join entities e using (id) left join people_details d using (id)";
    assert_eq!(all(&room, shoes).await, [r#"{"name": "Emil B", "shoes": 43}"#, r#"{"name": "Leo", "shoes": null}"#]);
    assert!(does(&room, "update people_details set shoes = 44").await.unwrap());
    assert!(!has(&leos, "people_details").await);

    // Changing how something is made, and dropping it.
    const OTHERWISE: &str =
        "alter table loose alter column n type text; alter table loose add column more int default 5";
    assert!(does(&room, OTHERWISE).await.unwrap());
    assert!(does(&room, "drop table \"Reading notes\"; drop function count_notes").await.unwrap());
    let before = [all(&room, "select * from loose").await, all(&room, shoes).await];
    let loose = [r#"{"n": "0.10", "more": 5, "words": "same"}"#, r#"{"n": "3", "more": 5, "words": null}"#];
    assert_eq!(before[0], loose);
    assert!(!has(&room, "\"Reading notes\"").await);
    rooms.close(emil).await.unwrap();
    let room = rooms.seen_by(emil).await.unwrap().room().await.unwrap();
    assert_eq!([all(&room, "select * from loose").await, all(&room, shoes).await], before);
    assert!(before[1][0].contains("\"shoes\": 44"), "{:?}", before[1]);

    // Nobody can break what the hub relies on.
    for bad in [
        "drop table steps cascade",
        "alter table people drop column id cascade",
        "alter table people add column shoes int",
        "alter table steps alter column n type text",
        "alter table steps add check (name <> 'x')",
        "create unique index on steps (name)",
    ] {
        assert!(!does(&room, bad).await.unwrap(), "{bad}");
    }
    assert!(has(&room, "steps").await);

    // Two at once: whoever comes second is told, and can do it again.
    let mut connections = [room.connection().await.unwrap(), room.connection().await.unwrap()];
    let [one, other] = &mut connections;
    let (mut one, mut other) = (one.begin().await.unwrap(), other.begin().await.unwrap());
    let (first, second) = (room.begins(&mut one).await.unwrap(), room.begins(&mut other).await.unwrap());
    sqlx::raw_sql("insert into loose (n) values ('one')").execute(&mut *one).await.unwrap();
    sqlx::raw_sql("create table other (id int)").execute(&mut *other).await.unwrap();
    assert!(matches!(room.keeps(one, first).await.unwrap(), Kept::Yes));
    assert!(matches!(room.keeps(other, second).await.unwrap(), Kept::No));
    drop(connections);
    assert!(does(&room, "create table other (id int)").await.unwrap());
    assert_eq!(all(&room, "select from loose where n = 'one'").await.len(), 1);
    assert!(has(&room, "other").await);

    drop((home, own, room, leos, owner, rooms));
    engine.stop().await.unwrap();
}

#[tokio::test]
async fn somebody_can_go_while_an_older_room_of_theirs_is_still_in_use() {
    let folder = tempfile::tempdir().unwrap();
    let Hub { engine, rooms, .. } = hub(&folder.path().join("postgres"), LISTS).await;
    let emil = Uuid::now_v7();
    let his = rooms.seen_by(emil).await.unwrap();
    let room = his.room().await.unwrap();
    let busy = room.connection().await.unwrap();
    rooms.close(emil).await.unwrap();
    // The next one is there before the last one is gone.
    assert_eq!(all(&room, "select 1 as n").await, [r#"{"n": 1}"#]);
    rooms.remove(emil).await.unwrap();
    // Whoever is still busy with them does not bring them back.
    assert!(his.room().await.is_err() && rooms.seen_by(emil).await.is_err());
    assert!(!rooms.is_known(emil).await.unwrap());
    drop(busy);
    engine.stop().await.unwrap();
}

/// Everybody who asks can stop waiting, such as an app that is closed. What the database has still to say about the rows of
/// the room must not be what the next one hears who gets the same connection.
#[tokio::test]
async fn a_room_that_nobody_waits_for_any_more_leaves_no_answers_behind() {
    const CUTS: u32 = 24;
    let folder = tempfile::tempdir().unwrap();
    let Hub { engine, rooms, .. } = hub(&folder.path().join("postgres"), LISTS).await;
    let rose = Uuid::now_v7();
    let own = rooms.seen_by(rose).await.unwrap();
    run(
        &own,
        "insert into entities (kind, name) select 'list', repeat('long ', 50) || n from generate_series(1, 30000) n",
    )
    .await;
    let began = Instant::now();
    drop(own.room().await.unwrap().connection().await.unwrap());
    let whole = began.elapsed();

    for cut in 1..=CUTS {
        rooms.close(rose).await.unwrap();
        let room = async { own.room().await.unwrap().connection().await.map(drop) };
        let _ = tokio::time::timeout(whole * cut / CUTS, room).await;
        for asked in 0..8 {
            let mut connection = own.connection().await.unwrap();
            let heard: i32 =
                sqlx::query_scalar("select $1::int").bind(asked).fetch_one(&mut *connection).await.unwrap();
            assert_eq!(heard, asked, "after {cut} of {CUTS}");
        }
    }
    let room = own.room().await.unwrap();
    assert_eq!(all(&room, "select count(*) as n from entities").await, [r#"{"n": 30000}"#]);
    // None of the others is still there.
    let administrator = PgPool::connect_with(engine.admin().clone()).await.unwrap();
    let count = "select count(*) from pg_database where datname ~ '^room_[0-9a-f]'";
    let count = async || sqlx::query_scalar::<_, i64>(count).fetch_one(&administrator).await.unwrap();
    for _ in 0..100 {
        if count().await > 1 {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
    assert_eq!(count().await, 1);
    administrator.close().await;
    drop((own, room, rooms));
    engine.stop().await.unwrap();
}

#[tokio::test]
async fn nobody_waits_until_the_rooms_from_before_the_start_are_gone() {
    const LOOKS: &str = "create table if not exists looks (kind text primary key, size int not null)";
    let folder = tempfile::tempdir().unwrap();
    let rose = Uuid::now_v7();
    let start = async || {
        let hub = hub(&folder.path().join("postgres"), LOOKS).await;
        let room = hub.rooms.seen_by(rose).await.unwrap().room().await.unwrap();
        let administrator = PgPool::connect_with(hub.engine.admin().clone()).await.unwrap();
        (hub, room, administrator)
    };
    let names = "select datname::text from pg_database where datname ~ '^room_[0-9a-f]' order by datname";
    let names = async |admin: &PgPool| sqlx::query_scalar::<_, String>(names).fetch_all(admin).await.unwrap();

    let (Hub { engine, owner, rooms }, room, administrator) = start().await;
    assert!(does(&room, "insert into looks values ('party', 7)").await.unwrap());
    let before = names(&administrator).await;
    assert_eq!(before.len(), 1);
    administrator.close().await;
    owner.close().await;
    drop((room, rooms));
    engine.stop().await.unwrap();

    let (Hub { engine, owner, rooms }, room, administrator) = start().await;
    let sees = async || all(&room, "select size from looks").await == [r#"{"size": 7}"#];
    assert!(sees().await);
    let both = names(&administrator).await;
    assert!(both.len() == 2 && both.contains(&before[0]), "{both:?}");
    // They go once the hub has started.
    for _ in 0..600 {
        if names(&administrator).await.len() > 1 {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
    let after = names(&administrator).await;
    assert!(after.len() == 1 && after != before, "{after:?}");
    assert!(sees().await);
    administrator.close().await;
    owner.close().await;
    drop((room, rooms));
    engine.stop().await.unwrap();
}
