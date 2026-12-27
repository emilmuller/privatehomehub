//! The page To-do in a room: as fast and as fresh as in the hub's own database.

use std::{path::PathBuf, time::Instant};

use hub_home::{Home, rooms::Rooms, shared::EVERYBODY};
use hub_live::Live;
use hub_postgres::Engine;
use hub_protocol::{Audience, screens::Doing};
use hub_screens::{Ran, Reach, Task, Viewer, list, run, run_watched};
use jiff::tz::TimeZone;
use serde_json::{Map, Value, json};
use sqlx::AssertSqlSafe;
use uuid::Uuid;

async fn sql(home: &Home, sql: String) {
    sqlx::raw_sql(AssertSqlSafe(sql)).execute(&mut *home.connection().await.unwrap()).await.unwrap();
}

async fn furnish(home: Home) -> anyhow::Result<()> {
    hub_to_dos::furnish(&home).await?;
    hub_calendar::furnish(&home).await?;
    Ok(hub_screens::furnish(&home).await?)
}

fn act(action: &str, values: Value) -> Task {
    let values = values.as_object().unwrap().clone();
    Task::Act(Doing { action: action.into(), with: Map::new(), values, of: None, at: None })
}

/// Half of the times are below the first one.
fn usual(mut times: Vec<f64>) -> String {
    times.sort_by(f64::total_cmp);
    format!("{:.1} ms, at most {:.1}", times[times.len() / 2], times[times.len() - 1])
}

const LIST: &str = "with made as (insert into entities (kind, name) values ('list', 'Tasks') returning id)
    insert into to_do_lists (id) select id from made";

#[tokio::test(flavor = "multi_thread")]
async fn a_page_works_in_a_room() {
    let folder = tempfile::tempdir().unwrap();
    let programs = std::env::var_os("HOMEHUB_POSTGRES_PROGRAMS").map(PathBuf::from);
    let engine = Engine::start(&folder.path().join("postgres"), programs.as_deref(), "admin").await.unwrap();
    let rooms = Rooms::open(engine.admin(), |_| Ok("secret".into()), &Live::default(), "test", furnish).await.unwrap();
    let bobs = Uuid::now_v7();
    let (everybody, bob) = (rooms.seen_by(EVERYBODY).await.unwrap(), rooms.seen_by(bobs).await.unwrap());
    let person = everybody.ensure_person(Uuid::now_v7(), "Bob").await.unwrap();
    for (home, whose) in [(&everybody, Audience::Home), (&bob, Audience::Private)] {
        for _ in 0..2 {
            hub_screens::move_in(home, whose).await.unwrap();
        }
        assert_eq!(list(home).await.unwrap().len(), 1, "a page more than once");
    }
    let code = list(&everybody).await.unwrap().into_iter().find(|row| row.name == "To-do").unwrap().code;
    for (home, count) in [(&everybody, 12_000), (&bob, 2_000)] {
        let many = format!(
            "with calendar as (insert into entities (kind, name) values ('calendar', 'Many') returning id),
                  listed as (insert into calendars (id) select id from calendar returning id),
                  made as (insert into entities (kind, name) select 'event', 'Event ' || n
                           from generate_series(1, {count}) n returning id),
                  days as (select id, now()::timestamp + random() * interval '700 days' - interval '350 days' as day from made)
             insert into events (id, calendar_id, starts, ends)
             select days.id, listed.id, day, day + interval '1 hour' from days, listed"
        );
        sql(home, many).await;
    }

    let began = Instant::now();
    for home in [&bob, &everybody] {
        drop(home.room().await.unwrap().connection().await.unwrap());
    }
    println!("two rooms made and filled in {:.0?}", began.elapsed());

    let viewer = Viewer { id: person.id, name: "Bob".into(), zone: TimeZone::UTC };
    let does = async |task: Task| -> (Ran, f64) {
        let began = Instant::now();
        let ran = run(Reach::new(Audience::Private, &bob, &everybody, None), &code, &viewer, Map::new(), task).await;
        (ran.unwrap(), began.elapsed().as_secs_f64() * 1000.0)
    };
    let shows = |ran: &Ran, words: &str| serde_json::to_string(&ran.looks[0]).unwrap().contains(words);
    let count = async |home: &Home, name: &str| -> i64 {
        let query = "select count(*) from to_dos where name = $1";
        sqlx::query_scalar(query).bind(name).fetch_one(&mut *home.connection().await.unwrap()).await.unwrap()
    };

    let (mut looks, mut acts, mut news) = (vec![], vec![], vec![]);
    for n in 0..25 {
        looks.push(does(Task::Look).await.1);
        let name = format!("Task {n}");
        let (ran, time) = does(act("add", json!({ "name": name }))).await;
        assert!(shows(&ran, &name), "Bob does not see what they have added");
        assert_eq!(count(&bob, &name).await, 1, "it is not in the hub");
        assert_eq!(count(&everybody, &name).await, 0, "others see it");
        acts.push(time);
        // It changes elsewhere, such as in another app.
        let other = format!("Changed {n}");
        sql(&bob, format!("update to_dos set name = '{other}' where name = '{name}'")).await;
        let (ran, time) = does(Task::Look).await;
        assert!(shows(&ran, &other), "the page is out of date");
        news.push(time);
    }
    // Another home only sees a page as long as it uses nothing but what somebody has agreed to.
    let reach = Reach::new(Audience::Private, &bob, &everybody, None);
    let counts = "const view = () => text(sql`select count(*) as n from calendars`[0].n)";
    for (code, tables) in [(&code[..], &["to_dos", "events"][..]), (counts, &["calendars"])] {
        let ran = run_watched(reach, code, &viewer, Map::new(), Task::Look).await.unwrap();
        println!("it uses {:?}", ran.used);
        assert!(tables.iter().all(|table| ran.used.contains(*table)), "{:?}", ran.used);
        assert!(!ran.used.iter().any(|table| table.contains('.')), "{:?}", ran.used);
    }
    let (looks, acts, news) = (usual(looks), usual(acts), usual(news));
    println!("look {looks}. Add a task {acts}. Look after a change elsewhere {news}");

    // Nothing of others is in the rooms.
    let others = rooms.seen_by(Uuid::now_v7()).await.unwrap();
    sql(&others, LIST.replace("'Tasks'", "'Surprise for Bob'")).await;
    for home in [&bob, &everybody] {
        let query = "select count(*) from entities where name like 'Surprise%'";
        let mut connection = home.room().await.unwrap().connection().await.unwrap();
        let found: i64 = sqlx::query_scalar(query).fetch_one(&mut *connection).await.unwrap();
        assert_eq!(found, 0);
    }
    drop((bob, everybody, others, rooms));
    engine.stop().await.unwrap();
}
