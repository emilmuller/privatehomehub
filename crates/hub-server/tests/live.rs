//! What one person changes shows up on everybody else's screen, and nowhere it does not belong.

mod common;

use std::time::Duration;

use common::{TestHub, family};
use futures::{Stream, StreamExt};
use hub_client::protocol::Changed;
use sqlx::Executor;

/// Waits for a change that concerns `topic` and does not just say that everything may be new.
async fn hears(changes: &mut (impl Stream<Item = Changed> + Unpin), topic: &str) -> bool {
    let heard = async {
        while let Some(changed) = changes.next().await {
            if changed.topics.is_some() && changed.concerns(&[topic]) {
                return true;
            }
        }
        false
    };
    tokio::time::timeout(Duration::from_secs(5), heard).await.unwrap_or(false)
}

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
    let told = "create trigger hub_tell after insert or update or delete or truncate on wishes
                for each statement execute function hub.tell()";
    home.execute("create table wishes (wish text)").await.unwrap();
    home.execute(told).await.unwrap();
    home.execute("insert into wishes values ('a kite'), ('a dog')").await.unwrap();
    assert!(hears(&mut annas, "wishes").await);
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
