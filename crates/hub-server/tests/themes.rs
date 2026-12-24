//! How the apps look, for two people who share a home.

mod common;

use common::{TestHub, family};
use hub_client::Error;
use hub_themes::{Choice, Holiday, Scene, Theme, Themes, Tones, When, builtin};

/// A theme for the birthday of a child, on every first of June.
fn birthday() -> Theme {
    Theme {
        id: String::new(),
        name: "Ada\u{2019}s birthday".into(),
        about: "Pink clouds".into(),
        tones: Some(Tones {
            night: "#201018".parse().unwrap(),
            day: "#fbeef4".parse().unwrap(),
            accent: "#c04080".parse().unwrap(),
        }),
        scene: Scene::Mars,
        when: Some(When::Holiday(Holiday { day: "06-01".into(), before: 0, after: 0 })),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn everybody_chooses_for_themselves_and_shares_what_they_make() {
    let hub = TestHub::start().await;
    let (bob, alice) = family(&hub).await;

    let Themes { all, choice, days } = bob.themes().await.unwrap();
    assert_eq!(all, builtin());
    assert_eq!(choice, Choice::default());
    assert!(days.iter().any(|days| days.theme == "diwali"), "{days:?}");

    let made = alice.make_theme(&birthday()).await.unwrap();
    let choice = Choice { theme: made.id.clone(), holidays: true, without: vec!["easter".into()], ..Choice::default() };
    bob.choose_theme(&choice).await.unwrap();
    let seen = bob.themes().await.unwrap();
    assert_eq!((&seen.choice, seen.get(&made.id)), (&choice, Some(&made)));
    assert!(seen.days.iter().any(|days| days.theme == made.id && days.day.month() == 6), "{:?}", seen.days);
    assert_eq!(alice.themes().await.unwrap().choice, Choice::default());

    // It is the theme of Alice, but Bob owns the hub.
    let ours = bob.make_theme(&Theme { name: "Ours".into(), ..birthday() }).await.unwrap();
    assert!(matches!(alice.delete_theme(&ours.id).await, Err(Error::Refused(_))));
    bob.change_theme(&Theme { name: "Pink".into(), ..made.clone() }).await.unwrap();
    assert_eq!(alice.themes().await.unwrap().get(&made.id).unwrap().name, "Pink");

    // Whoever chose one that is gone is not left without any.
    alice.delete_theme(&made.id).await.unwrap();
    let seen = bob.themes().await.unwrap();
    assert_eq!(seen.on("2026-08-01".parse().unwrap(), 60.).unwrap().id, "earth");
    assert!(bob.choose_theme(&choice).await.is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_theme_that_nobody_could_use_is_refused() {
    let hub = TestHub::start().await;
    let (bob, _) = family(&hub).await;
    let someday = When::Holiday(Holiday { day: "someday".into(), before: 0, after: 0 });
    assert!(bob.make_theme(&Theme { when: Some(someday), ..birthday() }).await.is_err());
    assert!(bob.make_theme(&Theme { name: " ".into(), ..birthday() }).await.is_err());
}
