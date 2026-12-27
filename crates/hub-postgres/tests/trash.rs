//! What somebody deletes comes back with everything that belonged to it.

use std::path::PathBuf;

use hub_postgres::{
    Engine,
    trash::{self, By, Unwanted, Which},
};
use serde_json::json;
use sqlx::{AssertSqlSafe, Connection, PgConnection};
use uuid::Uuid;

/// Chats with messages in branches, tasks that refer to chats and the other way around, and all kinds of values.
const TABLES: &str = "
    create type mood as enum ('sad', 'funny');
    create table chats (
        id uuid primary key,
        above uuid references chats on delete cascade,
        name text not null,
        shown text generated always as (upper(name)) stored
    );
    create table folders (id int primary key, name text not null);
    create table \"All messages\" (
        n bigint generated always as identity primary key,
        chat uuid not null references chats on delete cascade,
        \"after\" bigint,
        folder int references folders on delete cascade,
        body json not null,
        picture bytea,
        mood mood,
        price numeric(30, 20),
        at timestamptz not null default now()
    );
    create table hearts (message bigint not null references \"All messages\" on delete cascade, who text not null);
    create table tasks (id uuid primary key, chat uuid not null references chats on delete cascade, name text not null);
    alter table chats add task uuid references tasks on delete set null;
    create table notes (id int primary key, about uuid references chats on delete set null, text text not null);
    insert into folders values (1, 'Home'), (2, 'Work');
    insert into chats (id, above, name) values
        ('00000000-0000-0000-0000-000000000001', null, 'Holiday'),
        ('00000000-0000-0000-0000-000000000002', '00000000-0000-0000-0000-000000000001', 'Flights'),
        ('00000000-0000-0000-0000-000000000003', null, 'Other');
    insert into tasks values
        ('00000000-0000-0000-0000-00000000000a', '00000000-0000-0000-0000-000000000001', 'Look for flights');
    update chats set task = '00000000-0000-0000-0000-00000000000a' where name <> 'Holiday';
    insert into \"All messages\" (chat, \"after\", folder, body, picture, mood, price) values
        ('00000000-0000-0000-0000-000000000001', null, 1, '{\"z\": 1,  \"a\": \"“1”\"}', '\\x00ff', 'funny', 1.12345678901234567890),
        ('00000000-0000-0000-0000-000000000001', 1, 2, '[]', null, null, null),
        ('00000000-0000-0000-0000-000000000002', null, null, '{}', null, null, null),
        ('00000000-0000-0000-0000-000000000003', null, null, '{}', null, null, null);
    insert into hearts values (1, 'Anna'), (1, 'Anna'), (3, 'Leo'), (4, 'Leo');
    insert into notes values (1, '00000000-0000-0000-0000-000000000001', 'a'), (2, null, 'b');";

/// Every row of these tables.
async fn all(db: &mut PgConnection) -> Vec<String> {
    let mut all = Vec::new();
    for table in ["chats", "\"All messages\"", "hearts", "tasks", "notes"] {
        let rows = format!("select concat('{table}', row_to_json(t)::text) from {table} t order by 1");
        all.extend(sqlx::query_scalar::<_, String>(AssertSqlSafe(rows)).fetch_all(&mut *db).await.unwrap());
    }
    all
}

async fn run(db: &mut PgConnection, sql: &'static str) {
    sqlx::raw_sql(sql).execute(db).await.unwrap();
}

#[tokio::test]
async fn it_comes_back_with_everything() {
    let folder = tempfile::tempdir().unwrap();
    let programs = std::env::var_os("HOMEHUB_POSTGRES_PROGRAMS").map(PathBuf::from);
    let engine = Engine::start(folder.path(), programs.as_deref(), "secret").await.unwrap();
    let mut db = PgConnection::connect_with(engine.admin()).await.unwrap();
    let db = &mut db;
    for tables in [TABLES, trash::TABLES, trash::TABLES] {
        run(db, tables).await;
    }
    let (holiday, emil, anna) = (Uuid::from_u128(1), Uuid::now_v7(), Uuid::now_v7());
    let deed = Uuid::now_v7();
    let by = By { deed, person: emil, by_assistant: false, seen_by: None };
    let unwanted =
        Unwanted { table: Some("chats"), id: holiday, kind: "chat", name: "Holiday", about: &json!({ "homes": 2 }) };
    let before = all(db).await;

    assert!(trash::throw_away(db, by, unwanted).await.unwrap());
    let left = all(db).await;
    assert_eq!(left.len(), 5, "the other chat, its message, its heart, and the notes: {left:#?}");
    assert!(
        !trash::throw_away(db, by, Unwanted { id: Uuid::now_v7(), ..unwanted }).await.unwrap(),
        "there is no such chat"
    );
    let newest = Which::Newest { before: None, most: 10 };
    let thrown = trash::thrown(&mut *db, emil, &[], newest).await.unwrap();
    assert_eq!((thrown.len(), thrown[0].id, &*thrown[0].name, thrown[0].restored_at), (1, holiday, "Holiday", None));
    let home = Uuid::nil();
    assert_eq!(trash::thrown(&mut *db, anna, &[home], newest).await.unwrap(), []);

    assert_eq!(trash::restore(db, holiday, emil).await.unwrap().unwrap().about["homes"], 2);
    assert_eq!(all(db).await, before);
    assert!(trash::restore(db, holiday, emil).await.unwrap().is_none(), "once is enough");
    let thrown = trash::thrown(&mut *db, emil, &[], Which::Deeds(&[deed])).await.unwrap();
    assert_eq!(thrown[0].restored_by, Some(emil));

    // Things that somebody deletes one right after the other are one deed, which always comes as a whole.
    let one = Unwanted { table: None, id: Uuid::from_u128(2), kind: "photo", name: "One", about: &json!(null) };
    let first = By { deed: Uuid::now_v7(), ..by }.at_once(db).await.unwrap();
    assert_ne!(first.deed, deed, "that one is restored");
    trash::throw_away(db, first, one).await.unwrap();
    let again = By { deed: Uuid::now_v7(), ..by };
    assert_eq!(again.at_once(db).await.unwrap().deed, first.deed);
    let shared = By { seen_by: Some(home), ..first };
    trash::throw_away(db, shared, Unwanted { id: Uuid::from_u128(3), name: "Two", ..one }).await.unwrap();
    assert_eq!(first.at_once(db).await.unwrap().deed, first.deed);
    let theirs = By { person: anna, ..again };
    assert_eq!(theirs.at_once(db).await.unwrap().deed, again.deed);
    let assistants = By { by_assistant: true, ..again };
    assert_eq!(assistants.at_once(db).await.unwrap().deed, again.deed);
    let last = Which::Newest { before: None, most: 1 };
    let thrown = trash::thrown(&mut *db, emil, &[], last).await.unwrap();
    assert_eq!(thrown.iter().map(|one| &*one.name).collect::<Vec<_>>(), ["Two", "One"]);
    // Others only see the part that was theirs as well.
    let thrown_for_anna = trash::thrown(&mut *db, anna, &[home], last).await.unwrap();
    assert_eq!(thrown_for_anna.iter().map(|one| &*one.name).collect::<Vec<_>>(), ["Two"]);
    assert_eq!(trash::thrown(&mut *db, anna, &[], last).await.unwrap(), []);
    let earlier = Which::Newest { before: Some(thrown[0].at.to_jiff()), most: 1 };
    let thrown = trash::thrown(&mut *db, emil, &[], earlier).await.unwrap();
    assert_eq!(thrown.iter().map(|one| &*one.name).collect::<Vec<_>>(), ["Holiday"]);
    run(db, "update trash set at = at - interval '1 minute'").await;
    assert_eq!(again.at_once(db).await.unwrap().deed, again.deed);
    trash::lose(&mut *db, &[Uuid::from_u128(2), Uuid::from_u128(3)]).await.unwrap();

    // Once more, and meanwhile the hub gets a newer version and something goes that a message belonged to.
    assert!(trash::throw_away(db, by, unwanted).await.unwrap());
    run(
        db,
        "alter table chats add pinned bool not null default false, drop above; delete from folders where id = 2;
             drop table hearts; create table hearts (message bigint, who text)",
    )
    .await;
    assert!(trash::restore(db, holiday, emil).await.unwrap().is_some());
    let texts =
        "select concat(c.name, m.n, m.body) from chats c left join \"All messages\" m on m.chat = c.id order by 1";
    let texts: Vec<String> = sqlx::query_scalar(texts).fetch_all(&mut *db).await.unwrap();
    assert_eq!(texts, ["Flights3{}", "Holiday1{\"z\": 1,  \"a\": \"“1”\"}", "Other4{}"]);

    // After a while it is gone.
    assert!(trash::throw_away(db, by, unwanted).await.unwrap());
    assert_eq!(trash::forget(&mut *db).await.unwrap(), []);
    run(db, "update trash set at = at - interval '31 days'").await;
    assert_eq!(trash::forget(&mut *db).await.unwrap().len(), 1);
    assert!(trash::restore(db, holiday, emil).await.unwrap().is_none());
    let rows: i64 = sqlx::query_scalar("select count(*) from trash_rows").fetch_one(&mut *db).await.unwrap();
    assert_eq!(rows, 0);
    engine.stop().await.unwrap();
}
