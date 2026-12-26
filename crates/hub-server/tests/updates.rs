//! What a new version does with a home before it lets anybody in. How one takes the place of another is tested in
//! `hub-keeper`.

mod common;

use common::{TestHub, family};
use sqlx::Executor;

#[tokio::test]
async fn a_new_version_looks_at_everything_with_the_eyes_of_everybody() {
    let hub = TestHub::start().await;
    assert_eq!(hub.running.troubles().await.unwrap(), []);
    family(&hub).await;
    assert_eq!(hub.running.troubles().await.unwrap(), []);
    // It has to work for the home as it is after a while as well.
    let hub = hub.restart().await;
    assert_eq!(hub.running.troubles().await.unwrap(), []);

    hub.home().await.execute("drop table calendars cascade").await.unwrap();
    let troubles = hub.running.troubles().await.unwrap();
    assert!(troubles.iter().any(|trouble| trouble.what.contains("calendars")), "{troubles:?}");
    hub.running.stop().await.unwrap();
}
