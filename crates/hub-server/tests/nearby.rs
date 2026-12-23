//! Finding a hub without knowing its address. Needs a network, like the devices of a home.

mod common;

use std::{pin::pin, time::Duration};

use common::TestHub;
use futures::StreamExt;
use hub_client::{Hub, KnownHub, nearby};

#[tokio::test(flavor = "multi_thread")]
async fn a_hub_is_found_and_followed_to_a_new_address() {
    let hub = TestHub::start_on("0.0.0.0:0").await;
    let key = hub.running.key;

    let mut hubs = pin!(nearby().filter(|found| std::future::ready(found.key() == key)));
    let found = tokio::time::timeout(Duration::from_secs(10), hubs.next()).await.expect("found in time").unwrap();
    assert!(!found.info().claimed);

    // Somebody who was here before only knows where it used to be.
    let known = KnownHub { addresses: vec!["127.0.0.1:1".into()], ..found.known() };
    let again = Hub::find_again(&known, None).await.unwrap();
    assert!(again.address().is_some_and(|address| address != "127.0.0.1:1"));
}
