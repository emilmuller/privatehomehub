//! What to take along on a trip: together, and each for themselves.

mod common;

use common::{TestHub, family};
use hub_client::{
    Error, Session,
    protocol::{
        Audience,
        calendar::{EventDetails, EventStatus, When},
        notices::{Does, Notice, PressNotice, TakeBack, Weight},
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
    assert!(
        packing.audience == Audience::Home && packing.mine.is_some(),
        "the shared one and the own one are one place: {packing:?}"
    );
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
    assert!(matches!(&again, Error::Refused(problem) if problem.title == "This is already on the list"), "{again:?}");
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
    let home = home.into_iter().find(|calendar| calendar.audience == Audience::Home).unwrap().id;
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
        meeting: None,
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
    assert!(items(&look(&emil, his).await).iter().all(|item| item.end.as_deref() == Some("Create list")));
    assert!(emil.screen(hers, &Touch::default()).await.is_err(), "nobody else gets there");
    let seen = act(&emil, screen, &own, "add", add("Umbrella", None)).await;
    assert!(!format!("{seen:?}").contains("present"));

    // Deleting a list takes its things along.
    let gone = json!({ "id": lisbon["list"] });
    let left = act(&emil, screen, &lisbon, "drop", gone).await;
    assert_eq!(titles(&left), ["Skiing", "Kyoto"]);
}

/// What the hub noticed about trips.
async fn leaving(session: &Session) -> Vec<Notice> {
    let all = session.notices().await.unwrap();
    all.into_iter().filter(|notice| notice.kind.ends_with(":leaving")).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn it_says_what_is_left_to_pack_the_day_before() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let packing = emil.screens().await.unwrap().into_iter().find(|screen| screen.name == "Packing").unwrap();
    let today = ZonedDateTime::now().date();
    let trip = async |screen: Uuid, name: &str, days: i32, things: &str| {
        let starts = today.saturating_add(days.days());
        let made = act(&emil, screen, &Map::new(), "create", json!({ "name": name, "starts": starts })).await.state;
        if !things.is_empty() {
            act(&emil, screen, &made, "add", json!({ "list": made["list"], "name": things })).await;
        }
    };
    trip(packing.id, "Kyoto", 9, "Passports").await;
    trip(packing.id, "A picnic", 1, "").await;
    assert!(leaving(&emil).await.is_empty(), "one is far away, and the other has nothing on its list");
    trip(packing.id, "Lisbon", 1, "Passports, Sun cream, Chargers, Books, Umbrella").await;

    let hers = leaving(&anna).await;
    let [lisbon] = &hers[..] else { panic!("{hers:?}") };
    assert_eq!((lisbon.title.as_str(), lisbon.weight), ("Lisbon is tomorrow", Weight::Matters));
    assert_eq!(lisbon.text, "5 items are not packed: Passports, Sun cream, Chargers and 2 more");
    let press = lisbon.presses.iter().find(|press| press.label == "All packed").unwrap();
    let Does::Touch(with) = &press.does else { panic!("{press:?}") };
    let press = PressNotice { id: lisbon.id.clone(), with: Some(with.clone()) };
    let done = anna.press_notice(&press).await.unwrap();
    assert!(leaving(&emil).await.is_empty());
    anna.take_back_press(&TakeBack { id: lisbon.id.clone(), with: done.back.unwrap() }).await.unwrap();
    assert_eq!(leaving(&emil).await.len(), 1);

    // Waving it off is only for oneself, and what is on somebody's own list is only said to them.
    emil.wave_off_notice(&lisbon.id).await.unwrap();
    trip(packing.mine.unwrap(), "Secret trip", 0, "Ring").await;
    let his = leaving(&emil).await;
    assert_eq!((his.len(), his[0].title.as_str(), his[0].weight), (1, "Secret trip is today", Weight::Urgent));
    assert_eq!(his[0].text, "1 item on your private list is not packed: Ring");
    assert_eq!(leaving(&anna).await, hers);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_newer_hub_brings_better_screens_unless_somebody_changed_them() {
    let hub = TestHub::start().await;
    let emil = common::owner(&hub).await;
    let mut home = hub.home().await;
    // As if an older hub had made both, and the family had changed one of them since.
    sqlx::raw_sql(
        "update screens set code = 'const view = () => [''old'']';
         insert into screens (screen, name, icon, about, code, why)
         select screen, name, icon, about, 'const view = () => [''ours'']', 'We like it better' from screens where name = 'Chores'",
    )
    .execute(&mut home)
    .await
    .unwrap();
    drop(home);
    let hub = hub.restart().await;
    let shows = async |name: &str| {
        let screens = emil.screens().await.unwrap();
        let same: Vec<_> = screens.iter().filter(|screen| screen.name == name).collect();
        assert_eq!(same.len(), 1, "{screens:?}");
        format!("{:?}", look(&emil, same[0].id).await.parts)
    };
    assert!(shows("Chores").await.contains("ours"));
    assert!(shows("Packing").await.contains("No packing lists"));
    drop(hub);
}
