//! How the apps look, for two people who share a home.

mod common;

use common::{TestHub, family};
use hub_themes::Choice;

#[tokio::test(flavor = "multi_thread")]
async fn everybody_chooses_for_themselves() {
    let hub = TestHub::start().await;
    let (bob, alice) = family(&hub).await;

    let first = bob.themes().await.unwrap();
    assert_eq!(first.choice, Choice::default());
    assert!(first.days.iter().any(|days| days.theme == "diwali"), "{:?}", first.days);

    let choice =
        Choice { theme: "mars".into(), holidays: true, without: vec!["christmas".into()], ..Choice::default() };
    bob.choose_theme(&choice).await.unwrap();
    assert_eq!(bob.themes().await.unwrap().choice, choice);
    assert_eq!(alice.themes().await.unwrap().choice, Choice::default());

    assert!(bob.choose_theme(&Choice { theme: "nowhere".into(), ..Choice::default() }).await.is_err());
    assert_eq!(bob.themes().await.unwrap().choice, choice);
}
