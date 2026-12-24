//! What one person changes shows up on everybody else's screen, and nowhere it does not belong.

mod common;

use std::time::Duration;

use common::{TestHub, family, hears};
use futures::StreamExt;
use hub_client::protocol::{
    Changed,
    apps::{Access, Allowed},
};
use sqlx::Executor;

#[tokio::test]
async fn everybody_hears_what_changes() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let mut annas = anna.changes();
    assert_eq!(annas.next().await, Some(Changed::EVERYTHING));

    emil.add_person("Leo").await.unwrap();
    assert!(hears(&mut annas, "people").await);

    // The AI makes a table of its own, and from then on that speaks for itself.
    let mut home = hub.home().await;
    let told = "create trigger hub_rows_added after insert on wishes referencing new table as new_rows
                for each statement execute function hub.tell_rows()";
    home.execute("create table wishes (wish text)").await.unwrap();
    home.execute(told).await.unwrap();
    home.execute("insert into wishes values ('a kite'), ('a dog')").await.unwrap();
    assert!(hears(&mut annas, "wishes").await);
    // A statement that changes nothing is no news. The next thing that she hears of is the one after it.
    home.execute("insert into wishes select 'a pony' where false").await.unwrap();
    home.execute("update entities set name = name").await.unwrap();
    emil.add_person("Kari").await.unwrap();
    let next = annas.next().await.unwrap();
    assert!(next.concerns(&["people"]) && !next.concerns(&["wishes"]), "{next:?}");
    drop(home);

    // Everything may be different after going back.
    let before = emil.create_restore_point("Before").await.unwrap();
    emil.go_back_to(before.id).await.unwrap();
    let everything = async { while annas.next().await != Some(Changed::EVERYTHING) {} };
    tokio::time::timeout(Duration::from_secs(5), everything).await.unwrap();
    tokio::time::sleep(Duration::from_secs(1)).await;
    emil.add_person("Grandma").await.unwrap();
    assert!(hears(&mut annas, "people").await);

    // Signing out ends it.
    let device = anna.devices().await.unwrap().into_iter().find(|device| device.current).unwrap();
    anna.sign_out_device(device.id).await.unwrap();
    let ends = async { while annas.next().await.is_some() {} };
    tokio::time::timeout(Duration::from_secs(5), ends).await.unwrap();
    hub.running.stop().await.unwrap();
}

#[tokio::test]
async fn private_things_stay_private() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let (mut emils, mut annas) = (emil.changes(), anna.changes());
    assert_eq!((emils.next().await, annas.next().await), (Some(Changed::EVERYTHING), Some(Changed::EVERYTHING)));

    let mine = hub.running.private_homes().open(emil.me().await.unwrap().user_id).await.unwrap();
    mine.home.ensure_person(uuid::Uuid::now_v7(), "A secret friend").await.unwrap();
    assert!(hears(&mut emils, "people").await);

    // What everybody may know comes later, so a leak would be heard first.
    emil.add_person("Leo").await.unwrap();
    let mut heard = 0;
    while let Ok(Some(changed)) = tokio::time::timeout(Duration::from_millis(500), annas.next()).await {
        heard += usize::from(changed.concerns(&["people"]));
    }
    assert_eq!(heard, 1);
    hub.running.stop().await.unwrap();
}

#[tokio::test]
async fn connected_apps_show_what_they_do() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let (mut emils, mut annas) = (emil.changes(), anna.changes());
    assert_eq!((emils.next().await, annas.next().await), (Some(Changed::EVERYTHING), Some(Changed::EVERYTHING)));

    let calendars = Allowed { areas: [("calendar".to_owned(), Access::Read)].into(), private: false };
    let tablet = emil.connect_app("Tablet", calendars.clone()).await.unwrap();
    assert!(hears(&mut emils, "apps").await);
    let feed = format!("http://{}/calendar.ics", hub.running.apps_address);
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let reply = http.get(feed).basic_auth(&tablet.username, Some(&tablet.password)).send().await.unwrap();
    assert!(reply.status().is_success());
    assert!(hears(&mut emils, "apps").await);
    emil.change_app(tablet.app.id, &Allowed { private: true, ..calendars }).await.unwrap();
    assert!(hears(&mut emils, "apps").await);
    emil.disconnect_app(tablet.app.id).await.unwrap();
    assert!(hears(&mut emils, "apps").await);

    while let Ok(Some(changed)) = tokio::time::timeout(Duration::from_millis(500), annas.next()).await {
        assert!(!changed.concerns(&["apps"]), "Anna heard of an app of Emil");
    }
    hub.running.stop().await.unwrap();
}
