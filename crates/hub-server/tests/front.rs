//! What is on Home, for two people who share a home but not everything.

mod common;

use std::{convert::Infallible, sync::Arc, time::Duration};

use axum::{
    Json, Router,
    extract::State,
    response::sse::{Event as Said, Sse},
    routing::post,
};
use common::{TestHub, family, hears};
use hub_client::{
    Session,
    protocol::{
        ai::{AiModel, AiProtocol, AiProvider, AiSettings},
        front::{ChosenBy, HOME_PAGE, HomeKind, HomePage, HomePlaced, HomeSize, HomeThing, HomeWish, Wish},
    },
};
use serde_json::{Value, json};
use tokio::sync::Mutex;

async fn page(session: &Session) -> HomePage {
    session.home_page(true).await.unwrap()
}

fn find(page: &HomePage, kind: HomeKind) -> Option<&HomePlaced> {
    page.things.iter().find(|placed| placed.thing.kind == kind)
}

/// Without a warning that the disk of the computer that runs this test is nearly full.
fn kinds(page: &HomePage) -> Vec<HomeKind> {
    let things = page.things.iter().map(|placed| &placed.thing);
    things.filter(|thing| !thing.id.starts_with("space:")).map(|thing| thing.kind).collect()
}

/// What is on it, without the picture behind everything.
fn cards(page: &HomePage) -> Vec<&HomePlaced> {
    page.things.iter().filter(|placed| placed.size != HomeSize::Background).collect()
}

fn wish(kind: HomeKind, wish: Wish) -> HomeWish {
    HomeWish { thing: kind.into(), wish }
}

#[tokio::test(flavor = "multi_thread")]
async fn everybody_decides_what_is_on_their_own_home() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let plain = page(&emil).await;
    assert!(plain.automatic);
    assert_eq!(plain.things[0].thing.kind, HomeKind::Day, "{plain:#?}");
    assert_eq!(plain.things[0].by, ChosenBy::Rules);
    // Only who is in charge can set things up.
    let location = HomeThing::new(HomeKind::Notice, "set-up:location");
    assert!(plain.things.iter().any(|placed| placed.thing == location), "{plain:#?}");
    assert!(find(&page(&anna).await, HomeKind::Notice).is_none());

    let never = wish(HomeKind::Day, Wish { show: Some(false), ..Wish::default() });
    let before = emil.want_on_home(&never).await.unwrap();
    assert_eq!(before.wish, Wish::default());
    let without = page(&emil).await;
    assert!(find(&without, HomeKind::Day).is_none());
    assert!(without.others.iter().any(|other| other.thing.kind == HomeKind::Day && other.wish == never.wish));
    assert!(find(&page(&anna).await, HomeKind::Day).is_some());
    assert_eq!(emil.want_on_home(&before).await.unwrap(), never);
    assert_eq!(page(&emil).await, plain);

    // A page that somebody has hidden has nothing there either.
    let hide = serde_json::from_value(json!({ "pages": { "calendar": { "hidden": true } } })).unwrap();
    let has_events = |page: &HomePage| {
        let others = page.others.iter().map(|other| other.thing.kind);
        others.chain(kinds(page)).any(|kind| kind == HomeKind::Upcoming)
    };
    assert!(has_events(&plain));
    let hidden = emil.customize(&hide).await.unwrap();
    assert!(!has_events(&page(&emil).await));
    assert!(has_events(&page(&anna).await));
    emil.undo_customization(hidden.id).await.unwrap();
    assert_eq!(page(&emil).await, plain);

    // The background is behind everything, until they say otherwise.
    let behind = |page: &HomePage| find(page, HomeKind::Background).map(|placed| placed.wish.show);
    assert_eq!(behind(&plain), Some(None));
    emil.want_on_home(&wish(HomeKind::Background, Wish { show: Some(false), ..Wish::default() })).await.unwrap();
    assert_eq!(behind(&page(&emil).await), None);
    emil.want_on_home(&wish(HomeKind::Background, Wish::default())).await.unwrap();
    assert_eq!(page(&emil).await, plain);

    // They choose how large something is, too, and it stays that way until they change it.
    let small = Wish { show: Some(true), size: Some(HomeSize::Small) };
    emil.want_on_home(&wish(HomeKind::Upcoming, small)).await.unwrap();
    let placed = page(&emil).await;
    let placed = find(&placed, HomeKind::Upcoming).unwrap();
    assert_eq!((placed.size, placed.wish), (HomeSize::Small, small));
    assert_eq!(emil.want_on_home(&wish(HomeKind::Upcoming, Wish::default())).await.unwrap().wish, small);
    assert_eq!(page(&emil).await, plain);

    // It stays as it is, although there is something else to show.
    emil.set_home_automatic(false).await.unwrap();
    let at = hub_client::protocol::Location {
        address: "Karl Johans gate 1, Oslo".into(),
        latitude: 59.911,
        longitude: 10.747,
        country: Some("NO".into()),
    };
    emil.set_location(&at).await.unwrap();
    emil.add_person("Leo").await.unwrap();
    let kept = page(&emil).await;
    assert!(!kept.automatic);
    let left: Vec<HomeKind> = kinds(&plain).into_iter().filter(|kind| *kind != HomeKind::Notice).collect();
    assert_eq!(kinds(&kept), left);
    assert_eq!(kept.things[0].by, ChosenBy::Person);
    emil.set_home_automatic(true).await.unwrap();
    assert!(page(&emil).await.automatic);
}

type Heard = Arc<Mutex<Vec<String>>>;

/// A small model that thinks the next events are all that anybody needs.
async fn model(
    State(heard): State<Heard>,
    Json(request): Json<Value>,
) -> Sse<impl futures::Stream<Item = Result<Said, Infallible>>> {
    let text = request.to_string();
    let answer = if text.contains("You arrange the home screen") {
        let number = (1..20).find(|number| text.contains(&format!("\\n{number}. Upcoming events ("))).unwrap();
        let answer = format!("{number}, large: Nothing else is on\n99, small: There is no such thing");
        heard.lock().await.push(text);
        answer
    } else {
        "-".into()
    };
    let events = [
        json!({ "choices": [{ "delta": { "content": answer } }] }),
        json!({ "choices": [{ "delta": {}, "finish_reason": "stop" }] }),
    ];
    Sse::new(futures::stream::iter(events.map(|event| Ok(Said::default().data(event.to_string())))))
}

#[tokio::test(flavor = "multi_thread")]
async fn the_assistant_chooses_once_for_each_situation() {
    let hub = TestHub::start().await;
    let (emil, _) = family(&hub).await;
    let plain = page(&emil).await;

    let heard = Heard::default();
    let app = Router::new().route("/v1/chat/completions", post(model)).with_state(heard.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}/v1", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let provider = AiProvider {
        name: "Test".into(),
        protocol: AiProtocol::OpenAiChat,
        address: Some(address),
        key: None,
        has_key: false,
        account: None,
        passes_on: false,
    };
    let model = AiModel {
        name: "Fake".into(),
        provider: "Test".into(),
        model: "fake".into(),
        context_window: 100_000,
        max_output: 4000,
        effort: Default::default(),
        web_search: false,
        price: None,
    };
    let settings = AiSettings { providers: vec![provider], models: vec![model], ..AiSettings::default() };
    emil.ai().change_settings(&settings).await.unwrap();

    // Nobody waits for it, and the app hears when it has chosen.
    let mut changes = Box::pin(emil.changes());
    assert_eq!(kinds(&page(&emil).await), kinds(&plain));
    assert!(hears(&mut changes, HOME_PAGE).await);
    let chosen = page(&emil).await;
    let [only] = cards(&chosen)[..] else { panic!("{chosen:#?}") };
    assert_eq!((only.thing.kind, only.size, only.by), (HomeKind::Upcoming, HomeSize::Large, ChosenBy::Assistant));
    assert_eq!(only.why, "Nothing else is on");
    page(&emil).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(heard.lock().await.len(), 1, "it is asked once");

    // What somebody asks for is there at once, and nothing else moves.
    emil.want_on_home(&wish(HomeKind::Day, Wish { show: Some(true), ..Wish::default() })).await.unwrap();
    let asked = page(&emil).await;
    let asked: Vec<_> = cards(&asked).into_iter().map(|placed| (placed.thing.kind, placed.by)).collect();
    assert_eq!(asked, [(HomeKind::Upcoming, ChosenBy::Assistant), (HomeKind::Day, ChosenBy::Person)]);
}
