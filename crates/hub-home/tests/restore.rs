//! Going back to an earlier moment, for one person and for the family.

mod common;

use common::{Hub, all, does, has, hub, run};
use hub_home::{Doer, Home, HomeError, RestorePoints, shared::EVERYBODY};
use hub_live::Live;
use hub_protocol::RestorePointReason;
use uuid::Uuid;

const TABLES: &str = "
    create table lists (id uuid primary key references entities on delete cascade, kind text not null default 'tasks');
    create table steps (id uuid primary key default uuidv7(), list uuid not null references lists on delete cascade,
                        after uuid references steps on delete set null, name text not null, loud text generated always as (upper(name)) stored);
    create table looks (kind text primary key, size int not null);
    create table notes (id uuid primary key default uuidv7(), about uuid references entities on delete set null, words text not null);";

const LISTS: &str = "select e.name as list, s.name, s.loud, (select name from steps a where a.id = s.after) as after
    from steps s join lists l on l.id = s.list join entities e on e.id = l.id";

/// A list with two steps, the first one after the second one.
fn list(name: &str) -> String {
    format!(
        "with made as (insert into entities (kind, name) values ('list', '{name}') returning id),
              listed as (insert into lists (id) select id from made returning id),
              last as (insert into steps (list, name) select id, '{name} 2' from listed returning id, list)
         insert into steps (list, name, after) select list, '{name} 1', id from last"
    )
}

async fn state(home: &Home) -> [Vec<String>; 4] {
    let notes = "select n.words, e.name from notes n left join entities e on e.id = n.about";
    [
        all(home, LISTS).await,
        all(home, "select kind, size from looks").await,
        all(home, notes).await,
        all(home, "select name from entities where kind <> 'person'").await,
    ]
}

#[tokio::test]
async fn going_back_is_only_about_what_somebody_sees() {
    let folder = tempfile::tempdir().unwrap();
    let Hub { engine, rooms, .. } = hub(&folder.path().join("postgres"), TABLES).await;
    let live = Live::default();
    let family = rooms.seen_by(EVERYBODY).await.unwrap();
    let annas = rooms.seen_by(Uuid::now_v7()).await.unwrap();
    let person = family.ensure_person(Uuid::now_v7(), "Anna").await.unwrap();
    let [points, private] = [&family, &annas].map(|home| RestorePoints::new(home, &live));
    run(&family, &list("Trip")).await;
    run(&annas, &list("Gifts")).await;
    run(&annas, "insert into looks values ('a', 1), ('b', 2)").await;
    // Something private about something of the family.
    let about = all(&family, "select id from entities where name = 'Trip'").await[0].clone();
    let trip = &about[8..44];
    run(&annas, &format!("insert into notes (about, words) values ('{trip}', 'A surprise')")).await;

    let before = state(&annas).await;
    let point = private.create("Before: Add the surprise trip", RestorePointReason::BeforeAiChange).await.unwrap();
    assert_eq!(private.list().await.unwrap(), [point.clone()]);
    // Nobody else hears of it.
    assert!(points.list().await.unwrap().is_empty());
    assert!(matches!(points.restore(point.id).await, Err(HomeError::NoSuchRestorePoint)));
    // Nothing is new, so there is nothing to go back to.
    assert_eq!(private.create_before_ai_change("Again").await.unwrap(), None);
    assert_eq!(private.create_if_due(jiff::SignedDuration::ZERO).await.unwrap(), None);

    // All kinds of changes, by somebody and by the hub.
    let doer = Doer::new(Some(person.id), true);
    let changes = [
        list("New"),
        "delete from steps where name = 'Gifts 2'".into(),
        "update steps set name = 'Changed'; update steps set name = 'Changed again'".into(),
        "update looks set size = 5 where kind = 'a'; update looks set kind = 'c' where kind = 'b'; insert into looks values ('b', 9)".into(),
        "update notes set words = 'Not any more'".into(),
        "delete from entities where name = 'Gifts'".into(),
    ];
    for change in &changes[..3] {
        run(&annas, change).await;
    }
    doer.clone()
        .does(async {
            for change in &changes[3..] {
                run(&annas, change).await;
            }
        })
        .await;
    run(&family, "update steps set name = 'Go home' where name = 'Trip 1'").await;
    let families = state(&family).await;
    let after = state(&annas).await;
    assert_ne!(after, before);
    assert!(annas.deed(doer.deed).await.unwrap().unwrap().undone.is_none());

    let replaced = private.restore(point.id).await.unwrap();
    assert_eq!(state(&annas).await, before);
    assert_eq!(state(&family).await, families, "the family's things have changed");
    assert_eq!(replaced.label, "Before restoring “Before: Add the surprise trip”");
    assert!(annas.deed(doer.deed).await.unwrap().unwrap().undone.is_some());

    // And there again, with the restore point that it left behind.
    let again = private.restore(replaced.id).await.unwrap();
    assert_eq!(state(&annas).await, after);
    assert!(annas.deed(doer.deed).await.unwrap().unwrap().undone.is_none());
    private.restore(again.id).await.unwrap();
    assert_eq!(state(&annas).await, before);
    private.delete(again.id).await.unwrap();
    assert!(private.list().await.unwrap().iter().all(|point| point.id != again.id));

    // The family goes back to before the trip was there, and what somebody has noted about it lets go of it.
    let old = points.create("Old", RestorePointReason::Manual).await.unwrap();
    run(&family, &list("Party")).await;
    let party = all(&family, "select id from entities where name = 'Party'").await[0].clone();
    run(&annas, &format!("insert into notes (about, words) values ('{}', 'What to wear')", &party[8..44])).await;
    let mine = private.create("With the party", RestorePointReason::Manual).await.unwrap();
    points.restore(old.id).await.unwrap();
    assert_eq!(state(&family).await, families);
    let notes = [r#"{"name": null, "words": "A surprise"}"#, r#"{"name": null, "words": "What to wear"}"#];
    assert_eq!(state(&annas).await[2], notes);
    // It is gone for good when she goes back as well.
    private.restore(mine.id).await.unwrap();
    assert_eq!(state(&annas).await[2], notes);

    drop((family, annas, points, private, rooms));
    engine.stop().await.unwrap();
}

/// What an assistant has made is as it was, too.
#[tokio::test]
async fn tables_of_an_assistant_go_back_as_well() {
    let folder = tempfile::tempdir().unwrap();
    let Hub { engine, rooms, .. } = hub(&folder.path().join("postgres"), TABLES).await;
    let home = rooms.seen_by(Uuid::now_v7()).await.unwrap();
    let points = RestorePoints::new(&home, &Live::default());
    let room = home.room().await.unwrap();
    const MADE: &str = "create table shelves (id int generated always as identity primary key, name text);
        create table loose (words text);
        insert into shelves (name) values ('Top'), ('Low'); insert into loose values ('same'), ('same'), ('other')";
    let empty = points.create("Empty", RestorePointReason::Manual).await.unwrap();
    assert!(does(&room, MADE).await.unwrap());
    let look = async || {
        let room = home.room().await.unwrap();
        [all(&room, "select * from shelves").await, all(&room, "select * from loose").await]
    };
    let before = look().await;
    let point = points.create("Made", RestorePointReason::Manual).await.unwrap();
    for change in [
        "update shelves set name = 'Lowest' where name = 'Low'; insert into shelves (name) values ('New')",
        "delete from loose where words = 'same'",
        "alter table shelves add column color text default 'red'; drop table loose",
    ] {
        assert!(does(&room, change).await.unwrap(), "{change}");
    }
    let last = points.restore(point.id).await.unwrap();
    assert_eq!(look().await, before);
    points.restore(last.id).await.unwrap();
    assert_eq!(all(&room, "select name, color from shelves").await.len(), 3);
    assert!(!has(&room, "loose").await);
    points.restore(empty.id).await.unwrap();
    assert!(!has(&room, "shelves").await);

    drop((home, room, points, rooms));
    engine.stop().await.unwrap();
}

/// Going back does not turn on a lamp.
#[tokio::test]
async fn what_only_follows_something_else_stays_as_it_is() {
    let folder = tempfile::tempdir().unwrap();
    let Hub { engine, owner, rooms } = hub(&folder.path().join("postgres"), TABLES).await;
    let family = rooms.seen_by(EVERYBODY).await.unwrap();
    sqlx::raw_sql("insert into hub.from_elsewhere (seen_by, tab, kind) values
        ('00000000-0000-0000-0000-000000000000', 'looks', ''), ('00000000-0000-0000-0000-000000000000', 'entities', 'lamp')")
        .execute(&owner)
        .await
        .unwrap();
    let points = RestorePoints::new(&family, &Live::default());
    run(&family, "insert into looks values ('lamp', 0); insert into entities (kind, name) values ('lamp', 'Hall')")
        .await;
    let point = points.create("Before", RestorePointReason::Manual).await.unwrap();
    run(&family, &list("Party")).await;
    run(&family, "update looks set size = 100; insert into looks values ('door', 1)").await;
    run(&family, "insert into entities (kind, name) values ('lamp', 'Kitchen')").await;
    points.restore(point.id).await.unwrap();
    let [steps, looks, _, things] = state(&family).await;
    assert!(steps.is_empty());
    assert_eq!(looks, [r#"{"kind": "door", "size": 1}"#, r#"{"kind": "lamp", "size": 100}"#]);
    assert_eq!(things, [r#"{"name": "Hall"}"#, r#"{"name": "Kitchen"}"#]);
    // Nobody finds in the history what a lamp or another home has said.
    assert!(all(&family, "select from hub.changes where tab = 'looks'").await.is_empty());

    drop((family, points, owner, rooms));
    engine.stop().await.unwrap();
}
