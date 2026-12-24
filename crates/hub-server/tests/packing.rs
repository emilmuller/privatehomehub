//! What to take along on a trip: together, and each for themselves.

mod common;

use common::{TestHub, family};
use hub_client::{
    Error, Session,
    protocol::{
        calendar::{Audience, EventDetails, EventStatus, When},
        screens::{Act, Doing, Item, Look, Part, Touch},
    },
};
use jiff::{ToSpan, ZonedDateTime};
use serde_json::{Map, Value, json};
use uuid::Uuid;

async fn act(session: &Session, screen: Uuid, state: &Map<String, Value>, action: &str, with: Value) -> Look {
    let doing = Doing { action: action.into(), with: serde_json::from_value(with).unwrap(), values: Map::new() };
    session.screen(screen, &Touch { state: state.clone(), act: Some(doing), ..Touch::default() }).await.unwrap()
}

async fn look(session: &Session, screen: Uuid) -> Look {
    session.screen(screen, &Touch::default()).await.unwrap()
}

fn items(look: &Look) -> Vec<&Item> {
    let lists = look.parts.iter().filter_map(|part| match part {
        Part::List { items, .. } => Some(items),
        _ => None,
    });
    lists.flatten().collect()
}

fn titles(look: &Look) -> Vec<&str> {
    items(look).into_iter().map(|item| item.title.as_str()).collect()
}

fn with(act: Option<&Act>) -> Value {
    match act {
        Some(Act::Run { with, .. }) => with.clone().into(),
        other => panic!("{other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn each_trip_has_a_list() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let packing = emil.screens().await.unwrap().into_iter().find(|screen| screen.name == "Packing").unwrap();
    let screen = packing.id;
    assert!(!packing.private && packing.mine.is_some(), "the shared one and the own one are one place: {packing:?}");
    let nothing = Map::new();
    let today = ZonedDateTime::now().date();
    let on = |days: i32| today.saturating_add(days.days());

    // Several things at once, some of them for somebody.
    let made =
        act(&emil, screen, &nothing, "create", json!({ "name": "Lisbon", "starts": on(5), "ends": on(9) })).await;
    let lisbon = made.state;
    let add = |name: &str, who: Option<Uuid>| json!({ "list": lisbon["list"], "name": name, "who": who });
    act(&emil, screen, &lisbon, "add", add("Passports, sun cream; Passports", None)).await;
    let person = anna.me().await.unwrap().person.id;
    let seen = act(&anna, screen, &lisbon, "add", add("Passports", Some(person))).await;
    assert_eq!(titles(&seen), ["Passports", "Sun cream", "Passports"]);
    assert_eq!(items(&seen)[2].person.as_deref(), Some(anna.me().await.unwrap().person.name.as_str()));
    let again = Doing {
        action: "add".into(),
        with: Map::new(),
        values: serde_json::from_value(add("PASSPORTS", None)).unwrap(),
    };
    let again = anna.screen(screen, &Touch { act: Some(again), ..Touch::default() }).await.unwrap_err();
    assert!(matches!(&again, Error::Refused(problem) if problem.title == "That is on the list already"), "{again:?}");
    act(&anna, screen, &lisbon, "tick", with(items(&seen)[1].check.as_ref())).await;
    let glance = &emil.glances().await.unwrap()[&screen];
    assert_eq!((glance.big.as_str(), glance.small.as_str()), ("2 to pack", "Lisbon"));

    // The next trip begins with the things of this one, and nothing is packed yet.
    let again = json!({ "name": "Kyoto", "starts": on(60), "ends": null, "like": lisbon["list"] });
    let kyoto = act(&emil, screen, &nothing, "create", again).await;
    assert_eq!(items(&kyoto).iter().filter(|item| item.checked == Some(false)).count(), 3);
    assert_eq!(titles(&look(&anna, screen).await), ["Lisbon", "Kyoto"]);

    // A trip in the calendar offers itself, and its list moves with it.
    let home = emil.calendars().await.unwrap();
    let home = home.into_iter().find(|calendar| calendar.audience == Audience::Family).unwrap().id;
    let mut trip = EventDetails {
        calendar: home,
        title: "Skiing".into(),
        when: When::Days { first: on(20), last: on(26) },
        repeat: None,
        location: "Hemsedal".into(),
        notes: String::new(),
        color: None,
        icon: None,
        busy: true,
        status: EventStatus::Confirmed,
        reminders: vec![],
        people: vec![],
        about: vec![],
    };
    emil.add_event(&trip).await.unwrap();
    trip.title = "Dinner".into();
    trip.when = When::Days { first: on(3), last: on(3) };
    emil.add_event(&trip).await.unwrap();
    let offered = look(&anna, screen).await;
    assert_eq!(titles(&offered), ["Lisbon", "Kyoto", "Skiing"], "a dinner is not a trip");
    let begin = with(items(&offered)[2].press.as_ref());
    act(&anna, screen, &nothing, "begin", begin.clone()).await;
    let skiing = act(&emil, screen, &nothing, "begin", begin.clone()).await.state;
    let both = json!({ "list": skiing["list"], "like": kyoto.state["list"] });
    assert_eq!(titles(&act(&emil, screen, &skiing, "copy", both).await), ["Passports", "Sun cream", "Passports"]);
    let seen = look(&emil, screen).await;
    assert_eq!(titles(&seen), ["Lisbon", "Skiing", "Kyoto"], "one list for each trip, the next one first");
    assert!(items(&seen)[1].text.as_ref().is_some_and(|text| text.ends_with("Hemsedal")), "{seen:?}");

    // What only Anna takes along for the same trip stays with Anna.
    let mine = |session: &Session| {
        let session = session.clone();
        async move {
            let screens = session.screens().await.unwrap();
            screens.into_iter().find(|screen| screen.name == "Packing").unwrap().mine.unwrap()
        }
    };
    let (hers, his) = (mine(&anna).await, mine(&emil).await);
    assert_ne!(hers, his);
    let own = act(&anna, hers, &nothing, "begin", begin).await.state;
    act(&anna, hers, &own, "add", json!({ "list": own["list"], "name": "A present for Emil" })).await;
    assert_eq!(titles(&look(&anna, hers).await)[0], "Skiing");
    assert!(items(&look(&emil, his).await).iter().all(|item| item.end.as_deref() == Some("Make a list")));
    assert!(emil.screen(hers, &Touch::default()).await.is_err(), "nobody else gets there");
    let seen = act(&emil, screen, &own, "add", add("Umbrella", None)).await;
    assert!(!format!("{seen:?}").contains("present"));

    // Deleting a list takes its things along.
    let gone = json!({ "id": lisbon["list"] });
    let left = act(&emil, screen, &lisbon, "drop", gone).await;
    assert_eq!(titles(&left), ["Skiing", "Kyoto"]);
}
