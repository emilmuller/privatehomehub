//! Lists of what to do, buy and pack: together, and each for themselves.

mod common;

use common::{TestHub, family, model::model, refusal};
use hub_client::{
    Error, Session,
    protocol::{
        Audience, ProblemCode,
        calendar::{self, AgendaRequest, EventDetails, EventStatus, TaskRepeat, When},
        notices::{Does, Notice, PressNotice, TakeBack, Thing, ThingKind, Weight},
        screens::{Act, Doing, Form, Item, Look, Part, Screen, Touch, Widget},
        to_dos::{Listed, NewList, NewListKind, NewTask, Source, TaskList},
    },
};
use jiff::{ToSpan, ZonedDateTime, civil::Time};
use serde_json::{Map, Value, json};
use uuid::Uuid;

async fn act(session: &Session, screen: Uuid, state: &Map<String, Value>, action: &str, with: Value) -> Look {
    let doing = Doing { action: action.into(), with: serde_json::from_value(with).unwrap(), ..Doing::default() };
    session.screen(screen, &Touch { state: state.clone(), act: Some(doing), ..Touch::default() }).await.unwrap()
}

async fn look(session: &Session, screen: Uuid) -> Look {
    session.screen(screen, &Touch::default()).await.unwrap()
}

async fn to_do(session: &Session) -> Screen {
    session.screens().await.unwrap().into_iter().find(|screen| screen.name == "To-do").unwrap()
}

/// The items with a title over them.
fn below<'a>(look: &'a Look, over: &str) -> Vec<&'a Item> {
    let mut lists = look.parts.iter().filter_map(|part| match part {
        Part::List { items, title } if title.as_deref() == Some(over) => Some(items),
        _ => None,
    });
    lists.next().into_iter().flatten().collect()
}

fn names<'a>(items: &[&'a Item]) -> Vec<&'a str> {
    items.iter().map(|item| item.title.as_str()).collect()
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
    let page = to_do(&emil).await;
    let screen = page.id;
    assert!(
        page.audience == Audience::Home && page.mine().is_some(),
        "the shared one and the own one are one place: {page:?}"
    );
    let nothing = Map::new();
    let today = ZonedDateTime::now().date();
    let on = |days: i32| today.saturating_add(days.days());

    // Several things at once, some of them for somebody.
    let made = act(
        &emil,
        screen,
        &nothing,
        "create",
        json!({ "name": "Lisbon", "kind": "packing", "starts": on(5), "ends": on(9) }),
    );
    let made = made.await;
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
        ..Doing::default()
    };
    let again = anna.screen(screen, &Touch { act: Some(again), ..Touch::default() }).await.unwrap_err();
    assert!(matches!(&again, Error::Refused(problem) if problem.title == "This is already on the list"), "{again:?}");
    act(&anna, screen, &lisbon, "tick", with(items(&seen)[1].check.as_ref())).await;
    let glance = &emil.glances().await.unwrap()[&screen];
    assert_eq!((glance.big.as_str(), glance.small.as_str()), ("2 to pack for Lisbon", ""));

    // The next trip begins with the things of this one, and nothing is packed yet.
    let again = json!({ "name": "Kyoto", "kind": "packing", "starts": on(60), "ends": null, "like": lisbon["list"] });
    let kyoto = act(&emil, screen, &nothing, "create", again).await;
    assert_eq!(items(&kyoto).iter().filter(|item| item.checked == Some(false)).count(), 3);
    assert_eq!(names(&below(&look(&anna, screen).await, "Trips")), ["Lisbon", "Kyoto"]);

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
        guests: None,
        meeting: None,
    };
    emil.add_event(&trip).await.unwrap();
    trip.title = "Dinner".into();
    trip.when = When::Days { first: on(3), last: on(3) };
    emil.add_event(&trip).await.unwrap();
    let offered = look(&anna, screen).await;
    let trips = below(&offered, "Trips");
    assert_eq!(names(&trips), ["Lisbon", "Skiing", "Kyoto"], "a dinner is not a trip");
    assert_eq!(trips[1].end.as_deref(), Some("No packing list"));
    // Looking at it changes nothing. The first thing that somebody adds begins the list.
    let Some(Act::Set { to: opened, .. }) = trips[1].press.clone() else { panic!("{trips:?}") };
    let skiing = opened["trip"].clone();
    for _ in 0..2 {
        let seen = emil.screen(screen, &Touch { state: opened.clone(), ..Touch::default() }).await.unwrap();
        assert!(items(&seen).is_empty() && format!("{:?}", seen.parts).contains("Skiing"), "{seen:?}");
    }
    assert_eq!(below(&look(&anna, screen).await, "Trips")[1].end.as_deref(), Some("No packing list"));
    let both = json!({ "event": skiing, "like": kyoto.state["list"] });
    assert_eq!(titles(&act(&emil, screen, &opened, "copy", both).await), ["Passports", "Sun cream", "Passports"]);
    let seen = act(&anna, screen, &opened, "add", json!({ "event": skiing, "name": "Skis" })).await;
    assert_eq!(items(&seen).len(), 4, "the same list, also for whoever had the trip open without one: {seen:?}");
    let seen = look(&emil, screen).await;
    let trips = below(&seen, "Trips");
    assert_eq!(names(&trips), ["Lisbon", "Skiing", "Kyoto"], "one list for each trip, the next one first");
    assert!(trips[1].text.as_ref().is_some_and(|text| text.ends_with("Hemsedal")), "{seen:?}");

    // What only Anna takes along for the same trip stays with Anna.
    let mine = async |session: &Session| to_do(session).await.mine().unwrap();
    let (hers, his) = (mine(&anna).await, mine(&emil).await);
    assert_ne!(hers, his);
    let own = act(&anna, hers, &nothing, "add", json!({ "event": skiing, "name": "A present for Emil" })).await.state;
    assert!(own["list"].is_string(), "{own:?}");
    let with_whom = |look: &Look, over: &str| -> Vec<String> {
        let line = |item: &&Item| format!("{}: {}", item.title, item.text.clone().unwrap_or_default());
        below(look, over).iter().map(line).collect()
    };
    let all = with_whom(&look(&anna, hers).await, "Trips");
    assert!(
        all.len() == 4 && all.iter().any(|line| line.starts_with("Skiing") && line.ends_with("Private")),
        "{all:?}"
    );
    let own_lists = look(&emil, his).await;
    let lists = ["Tasks: Private", "Chores: Everyone at home", "Shopping: Everyone at home"];
    assert_eq!((with_whom(&own_lists, "Lists"), below(&own_lists, "Trips").len()), (lists.map(String::from).into(), 3));
    assert!(emil.screen(hers, &Touch::default()).await.is_err(), "nobody else gets there");
    let seen = act(&emil, screen, &own, "add", add("Umbrella", None)).await;
    assert!(!format!("{seen:?}").contains("present"));

    // Deleting a list takes its things along.
    let gone = json!({ "id": lisbon["list"] });
    let left = act(&emil, screen, &lisbon, "drop", gone).await;
    assert_eq!(names(&below(&left, "Trips")), ["Skiing", "Kyoto"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn one_page_has_everything_that_somebody_has_to_do() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let page = to_do(&emil).await;
    let (home, own) = (page.id, page.mine().unwrap());
    let everything = page.everything.unwrap();
    assert_eq!((everything.id, everything.name.as_str()), (own, "My tasks"));
    let nothing = Map::new();
    let today = ZonedDateTime::now().date();
    let annas = anna.me().await.unwrap().person.id;
    act(&anna, home, &nothing, "add", json!({ "name": "Fix the fence", "due": today })).await;
    act(&anna, home, &nothing, "add", json!({ "name": "Water the plants", "due": today, "who": annas })).await;
    let added = json!({ "name": "Buy a present for Anna", "due": today.tomorrow().unwrap() });
    act(&emil, own, &nothing, "add", added).await;
    let seen = look(&emil, own).await;
    assert_eq!(names(&below(&seen, "Today")), ["Fix the fence"], "Anna does the plants herself");
    assert_eq!(names(&below(&seen, "Next 7 days")), ["Buy a present for Anna"]);
    let fence = below(&seen, "Today")[0].text.clone();
    assert_eq!(fence.as_deref(), Some("Chores · Everyone at home · Not assigned to anyone"));

    // Presses the way an app does, so everything happens where the task is.
    let press = async |act: &Act| {
        let Act::Run { action, with, at, shares: None, .. } = act else { panic!("{act:?}") };
        let doing = Doing { action: action.clone(), with: with.clone(), at: *at, ..Doing::default() };
        emil.screen(own, &Touch { act: Some(doing), ..Touch::default() }).await.unwrap()
    };
    let fence = below(&seen, "Today")[0].clone();
    let seen = press(fence.check.as_ref().unwrap()).await;
    assert_eq!(below(&seen, "Today")[0].checked, Some(true));
    let done = "select e.name from to_dos t join entities e on e.id = t.done_by where t.name = 'Fix the fence'";
    let done: String = sqlx::query_scalar(done).fetch_one(&mut hub.home().await).await.unwrap();
    assert_eq!(done, emil.me().await.unwrap().person.name);
    let delete = fence.buttons.iter().find(|button| button.label == "Delete").unwrap();
    let seen = press(&delete.press).await;
    assert!(below(&seen, "Today").is_empty() && seen.say.as_deref() == Some("“Fix the fence” deleted"), "{seen:?}");
    let seen = press(delete.undo.as_ref().unwrap()).await;
    assert_eq!(names(&below(&seen, "Today")), ["Fix the fence"]);

    // Whoever picks a list picks who sees it.
    let form = seen.parts.iter().find_map(|part| match part {
        Part::Form(form) => Some(form),
        _ => None,
    });
    let lists = &form.unwrap().fields.iter().find(|field| field.name == "list").unwrap().options;
    let lists: Vec<_> = lists.iter().map(|list| (list.label.as_str(), list.at, list.value.clone())).collect();
    let [("Tasks (Private)", None, mine), ("Chores (Everyone at home)", Some(Audience::Home), chores), _] = &lists[..]
    else {
        panic!("{lists:?}")
    };
    // A new task can go there from the private list as well, and which list that is, is nothing for others.
    let state = json!({ "list": mine }).as_object().unwrap().clone();
    let on_list = emil.screen(own, &Touch { state, ..Touch::default() }).await.unwrap();
    let adds = |part: &Part| matches!(part, Part::Form(Form { done: Act::Run { with, .. }, .. }) if with.is_empty());
    assert!(on_list.parts.iter().any(adds), "{on_list:?}");
    let values = json!({ "name": "Call the plumber", "list": chores, "due": today });
    let add = Doing {
        action: "add".into(),
        values: serde_json::from_value(values).unwrap(),
        at: Some(Audience::Home),
        ..Doing::default()
    };
    emil.screen(own, &Touch { act: Some(add), ..Touch::default() }).await.unwrap();
    let seen = look(&anna, home).await;
    assert_eq!(names(&below(&seen, "Today")), ["Fix the fence", "Water the plants", "Call the plumber"]);
    assert!(!format!("{seen:?}").contains("present"));
    // A new list opens right away, wherever it is.
    let made = json!({ "name": "Party", "kind": "shopping", "seen_by": "home" });
    let doing = Doing {
        action: "create".into(),
        values: serde_json::from_value(made).unwrap(),
        at: Some(Audience::Home),
        ..Doing::default()
    };
    let seen = emil.screen(own, &Touch { act: Some(doing), ..Touch::default() }).await.unwrap();
    assert!(seen.state["list"].is_string() && format!("{:?}", seen.parts).contains("Party"), "{seen:?}");
    assert_eq!(names(&below(&look(&anna, home).await, "Lists")), ["Chores", "Shopping", "Party"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_task_leads_back_to_what_it_is_about() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let page = to_do(&emil).await;
    let (home, own) = (page.id, page.mine().unwrap());
    let today = ZonedDateTime::now().date();
    let lists = emil.task_lists().await.unwrap();
    let named: Vec<_> = lists.iter().map(|list| (list.name.as_str(), list.audience)).collect();
    assert_eq!(named, [("Tasks", Audience::Private), ("Chores", Audience::Home), ("Shopping", Audience::Home)]);

    // The photo is only Emil's, so the family sees what to do and not why.
    let me = emil.me().await.unwrap().person;
    let photo = Thing::new(ThingKind::File, Uuid::now_v7());
    let source = |audience| Some(Source { thing: photo.clone(), title: "Broken gate.jpg".into(), audience });
    let gate = NewTask {
        name: " Fix the gate ".into(),
        due: Some(today.checked_add(30.days()).unwrap()),
        notes: "The hinge is 40 mm".into(),
        list: Some(lists[1].id),
        who: Some(me.id),
        source: source(Audience::Private),
        ..NewTask::default()
    };
    let id = emil.add_task(&gate).await.unwrap();
    let [listed] = &emil.tasks_of(&photo).await.unwrap()[..] else { panic!("one") };
    assert_eq!((listed.id, listed.task.name.as_str(), listed.list.as_str()), (id, "Fix the gate", "Chores"));
    assert_eq!((listed.audience, listed.is_found), (Audience::Home, false));
    assert_eq!(anna.tasks_of(&photo).await.unwrap(), []);
    let count = "select count(*) from to_do_sources";
    assert_eq!(sqlx::query_scalar::<_, i64>(count).fetch_one(&mut hub.home().await).await.unwrap(), 0);

    // What everyone can open, everyone sees at the task. Nobody else hears of what is on a private list.
    let hinge = NewTask { name: "Buy a hinge".into(), source: source(Audience::Home), ..NewTask::default() };
    let paint = NewTask { name: "Paint the gate".into(), list: Some(lists[1].id), ..hinge.clone() };
    emil.add_task(&hinge).await.unwrap();
    emil.add_task(&paint).await.unwrap();
    let names_of = |tasks: Vec<Listed>| tasks.into_iter().map(|one| one.task.name).collect::<Vec<_>>();
    assert_eq!(names_of(anna.tasks_of(&photo).await.unwrap()), ["Paint the gate"]);
    assert_eq!(names_of(emil.tasks_of(&photo).await.unwrap()).len(), 3);

    // On somebody's own page it is there although nothing of it is due soon, with the way back.
    let seen = look(&emil, own).await;
    let (later, undated) = (below(&seen, "Later"), below(&seen, "No date"));
    assert!(names(&undated).contains(&"Buy a hinge"), "{:?}", names(&undated));
    let tag = undated.iter().find(|item| item.title == "Buy a hinge").unwrap().tags.first().unwrap();
    assert_eq!((tag.text.as_str(), tag.press.is_some()), ("Broken gate.jpg", true));
    let gate = later.iter().find(|item| item.title == "Fix the gate").unwrap();
    assert_eq!(gate.person, None, "what is there is for whoever looks at it");
    let paint = undated.iter().find(|item| item.title == "Paint the gate").unwrap();
    let text = paint.text.as_deref().unwrap_or_default();
    assert!(text.contains("Not assigned to anyone"), "{text}");

    // What somebody adds without a day is there as well, but not what anyone at home could do some day.
    emil.add_task(&NewTask { name: "Buy a kettle".into(), ..NewTask::default() }).await.unwrap();
    let cellar = NewTask { name: "Tidy up the cellar".into(), list: Some(lists[1].id), ..NewTask::default() };
    emil.add_task(&cellar).await.unwrap();
    let undated = names(&below(&look(&emil, own).await, "No date")).join(", ");
    assert_eq!(undated, "Buy a kettle, Paint the gate, Buy a hinge");
    assert!(names(&below(&look(&emil, home).await, "No date")).contains(&"Tidy up the cellar"));

    // Only those who see a task can change it.
    let secret = emil.tasks_of(&photo).await.unwrap().into_iter().find(|one| one.audience == Audience::Private);
    let secret = secret.unwrap().id;
    assert_eq!(refusal(anna.tick_task(secret, true).await.unwrap_err()), ProblemCode::NotFound);
    assert_eq!(refusal(anna.take_back_task(secret).await.unwrap_err()), ProblemCode::NotFound);
    anna.tick_task(id, true).await.unwrap();
    let done: Vec<_> = emil.tasks_of(&photo).await.unwrap().into_iter().filter(|one| one.task.is_done).collect();
    assert_eq!(names_of(done), ["Fix the gate"]);
    assert_eq!(names_of(emil.tasks_of(&photo).await.unwrap()).len(), 3);
    let stranger = NewTask { list: Some(Uuid::now_v7()), ..hinge };
    assert_eq!(refusal(emil.add_task(&stranger).await.unwrap_err()), ProblemCode::NotFound);
    hub.running.stop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn tasks_repeat_and_shopping_comes_back() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let screen = to_do(&emil).await.id;
    let nothing = Map::new();
    let today = ZonedDateTime::now().date();
    let on = |days: i32| today.saturating_add(days.days());
    let first = look(&anna, screen).await;
    let lists = below(&first, "Lists");
    assert_eq!(names(&lists), ["Chores", "Shopping"]);
    let list = |place: usize| match &lists[place].press {
        Some(Act::Set { to, .. }) => to["list"].clone(),
        other => panic!("{other:?}"),
    };
    let (chores, shopping) = (list(0), list(1));
    let in_chores: Map<_, _> = [("list".to_owned(), chores.clone())].into_iter().collect();
    let in_shopping: Map<_, _> = [("list".to_owned(), shopping.clone())].into_iter().collect();

    // The bins go out every week since three weeks and a day ago. They were missed four times, and are due once.
    let bins = json!({ "list": chores, "name": "Take out the bins", "due": on(-22), "repeat": every("WEEKLY") });
    let seen = act(&emil, screen, &in_chores, "add", bins).await;
    let mut bins = with(items(&seen)[0].check.as_ref());
    bins.as_object_mut().unwrap().remove("due");
    let id = bins["id"].clone();
    assert!(items(&seen)[0].text.as_ref().unwrap().starts_with("Every "), "{seen:?}");
    let day_of = async || -> Vec<(String, bool)> {
        let query = "select due::text, done_at is not null from to_dos where name like 'Take%' order by due";
        sqlx::query_as(query).fetch_all(&mut hub.home().await).await.unwrap()
    };
    assert_eq!(day_of().await, [(on(-1).to_string(), false)]);
    let seen = act(&anna, screen, &in_chores, "tick", with(items(&seen)[0].check.as_ref())).await;
    assert_eq!(names(&below(&seen, "Upcoming")), ["Take out the bins"]);
    assert_eq!(names(&below(&seen, "Done")), ["Take out the bins"]);
    assert_eq!(below(&seen, "Done")[0].person, Some(anna.me().await.unwrap().person.name));
    assert_eq!(day_of().await, [(on(-1).to_string(), true), (on(6).to_string(), false)]);
    // Somebody else has checked it off at the same time.
    act(&emil, screen, &in_chores, "tick", json!({ "id": id, "done": true, "due": on(-1) })).await;
    assert_eq!(day_of().await.len(), 2);
    // Moving it is only for this time.
    act(&anna, screen, &in_chores, "move", json!({ "id": id, "day": on(7) })).await;
    act(&anna, screen, &in_chores, "tick", bins.clone()).await;
    assert_eq!(day_of().await[2], (on(13).to_string(), false));
    // Taking the tick away takes back that it has moved on, from the done one and from the one that goes on.
    bins["done"] = json!(false);
    act(&anna, screen, &in_chores, "tick", bins.clone()).await;
    assert_eq!(day_of().await, [(on(-1).to_string(), true), (on(7).to_string(), false)]);
    // Skipping leaves nothing in the history.
    let seen = look(&anna, screen).await;
    let skip =
        items(&seen).into_iter().flat_map(|item| item.buttons.clone()).find(|button| button.label == "Skip").unwrap();
    let skipped = act(&anna, screen, &in_chores, "skip", with(Some(&skip.press))).await;
    assert!(skipped.say.unwrap().starts_with("“Take out the bins” skipped until "));
    assert_eq!(day_of().await, [(on(-1).to_string(), true), (on(13).to_string(), false)]);
    act(&anna, screen, &in_chores, "restore", with(skip.undo.as_ref())).await;
    let seen = look(&emil, screen).await;
    assert_eq!(names(&below(&seen, "Today")), ["Take out the bins"]);
    assert_eq!(names(&below(&seen, "Next 7 days")), ["Take out the bins"]);
    act(&emil, screen, &nothing, "tick", with(below(&seen, "Today")[0].check.as_ref())).await;
    assert_eq!(day_of().await, [(on(-1).to_string(), false)]);

    // Several things at once. What was bought before is needed again, and what is still on the list is not added twice.
    let add = |what: &str| json!({ "list": shopping, "name": what });
    let seen = act(&emil, screen, &in_shopping, "add", add("milk, Eggs")).await;
    assert_eq!(titles(&seen), ["Milk", "Eggs"]);
    act(&anna, screen, &in_shopping, "tick", with(items(&seen)[0].check.as_ref())).await;
    let seen = act(&anna, screen, &in_shopping, "add", add("Milk, eggs, Bread")).await;
    assert_eq!(
        items(&seen).iter().map(|item| (item.title.as_str(), item.checked)).collect::<Vec<_>>(),
        [("Eggs", Some(false)), ("Milk", Some(false)), ("Bread", Some(false)),]
    );
    let glance = &emil.glances().await.unwrap()[&screen];
    assert_eq!((glance.big.as_str(), glance.small.as_str()), ("1 to do", "3 to buy"));
}

/// What a widget shows, after doing something there.
async fn on_widget(session: &Session, widget: &Widget, act: Option<Doing>) -> Look {
    let touch = Touch { act, widget: Some(widget.id.clone()), ..Touch::default() };
    session.screen(widget.screen, &touch).await.unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn every_list_is_a_widget() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let page = to_do(&emil).await;
    let (screen, own) = (page.id, page.mine().unwrap());
    let nothing = Map::new();
    let today = ZonedDateTime::now().date();
    let on = |days: i32| today.saturating_add(days.days());
    let trip = json!({ "name": "Lisbon", "kind": "packing", "starts": on(20), "ends": on(24) });
    act(&anna, screen, &nothing, "create", trip).await;
    let past = json!({ "name": "Oslo", "kind": "packing", "starts": on(-20), "ends": on(-18) });
    act(&anna, screen, &nothing, "create", past).await;

    // The shared ones first, then what is only their own. A trip that is over needs none.
    let widgets = emil.widgets().await.unwrap();
    let known: Vec<_> = widgets.iter().map(|one| (one.name.as_str(), one.screen, one.audience)).collect();
    let (home, private) = (Audience::Home, Audience::Private);
    let expected = [
        ("Shopping", screen, home),
        ("Chores", screen, home),
        ("Lisbon", screen, home),
        ("My tasks", own, private),
        ("Tasks", own, private),
    ];
    assert_eq!(known, expected);
    let [shopping, chores, _, mine, _] = &*widgets else { unreachable!() };
    assert_eq!((shopping.icon.as_str(), &shopping.open["list"]), ("cart", &json!(shopping.id)));
    assert!(shopping.about.ends_with("Everyone at home can see this list."), "{}", shopping.about);
    assert_eq!(anna.widgets().await.unwrap()[3].screen, to_do(&anna).await.mine().unwrap(), "she has her own");

    // Adding and checking off happens right there.
    let empty = on_widget(&emil, shopping, None).await;
    assert!(matches!(&empty.parts[0], Part::Empty { title, .. } if title == "No items"), "{empty:?}");
    let adds = |look: &Look, name: &str| {
        let form = look.parts.iter().find_map(|part| if let Part::Form(form) = part { Some(form) } else { None });
        let Some(Act::Run { action, with, .. }) = form.map(|form| form.done.clone()) else { panic!("{look:?}") };
        let values = Map::from_iter([("name".to_owned(), name.into())]);
        Some(Doing { action, with, values, ..Doing::default() })
    };
    let runs = |act: Option<&Act>| match act {
        Some(Act::Run { action, with, at, .. }) => {
            Some(Doing { action: action.clone(), with: with.clone(), at: *at, ..Doing::default() })
        }
        other => panic!("{other:?}"),
    };
    let two = on_widget(&emil, shopping, adds(&empty, "milk, eggs")).await;
    assert_eq!(titles(&two), ["Milk", "Eggs"]);
    let milk = items(&two)[0].clone();
    let one = on_widget(&anna, shopping, runs(milk.check.as_ref())).await;
    assert_eq!(titles(&one), ["Eggs"], "what is bought is gone");
    let two = on_widget(&anna, shopping, runs(milk.uncheck.as_ref())).await;
    assert_eq!(titles(&two), ["Milk", "Eggs"], "and it comes back where it was");

    // What repeats moves on, and back.
    let bins = json!({ "list": chores.id, "name": "Bins", "due": today, "repeat": every("WEEKLY") });
    act(&emil, screen, &nothing, "add", bins).await;
    act(&emil, screen, &nothing, "add", json!({ "list": chores.id, "name": "Fix the bike" })).await;
    let before = on_widget(&emil, chores, None).await;
    assert_eq!(titles(&before), ["Bins", "Fix the bike"]);
    let bins = items(&before)[0].clone();
    let after = on_widget(&emil, chores, runs(bins.check.as_ref())).await;
    assert_eq!(titles(&after), ["Fix the bike", "Bins"], "nobody has to do it before next week");
    let again = on_widget(&emil, chores, runs(bins.uncheck.as_ref())).await;
    assert_eq!(items(&again), items(&before));

    // Everything that somebody has to do, wherever it is, and what they add there is on their own list.
    let all = on_widget(&emil, mine, None).await;
    assert_eq!(titles(&all), ["Bins"]);
    let all = on_widget(&emil, mine, adds(&all, "Call the bank")).await;
    assert_eq!(titles(&all), ["Bins", "Call the bank"]);
    let bins = items(&all)[0].clone();
    let all = on_widget(&emil, mine, runs(bins.check.as_ref())).await;
    assert_eq!(titles(&all), ["Bins", "Call the bank"]);
    assert_ne!(items(&all)[0].tags, bins.tags, "it is due next week now");
    assert_eq!(titles(&on_widget(&anna, &anna.widgets().await.unwrap()[3], None).await), ["Bins"]);

    // Once the list is gone, there is nothing to see, and nothing to choose.
    act(&emil, screen, &nothing, "drop", json!({ "id": shopping.id })).await;
    assert_eq!(on_widget(&emil, shopping, None).await.parts, []);
    assert!(!emil.widgets().await.unwrap().iter().any(|one| one.name == "Shopping"));
}

fn every(often: &str) -> Value {
    json!({ "type": "rule", "rule": format!("FREQ={often}") })
}

/// Waits until the page Activity says this.
async fn is_in_activity(hub: &TestHub, title: &str) {
    let is_there = "select exists (select from hub.activity where entry ->> 'title' = $1)";
    for _ in 0..100 {
        let mut home = hub.home().await;
        if sqlx::query_scalar::<_, bool>(is_there).bind(title).fetch_one(&mut home).await.unwrap() {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    panic!("Activity does not say “{title}”");
}

#[tokio::test(flavor = "multi_thread")]
async fn people_take_turns() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let screen = to_do(&emil).await.id;
    let nothing = Map::new();
    let today = ZonedDateTime::now().date();
    let on = |days: i32| today.saturating_add(days.days());
    let (his, hers) = (emil.me().await.unwrap().person, anna.me().await.unwrap().person);

    // It was due two days ago. When it is due again depends on when it is done, so it stays overdue.
    let mut repeat = every("WEEKLY;INTERVAL=2");
    repeat["after_done"] = json!(true);
    let toilet = json!({ "name": "Clean the toilet", "due": on(-2), "repeat": repeat });
    let seen = act(&emil, screen, &nothing, "add", toilet.clone()).await;
    let toilet_now = async || -> (String, Option<Uuid>) {
        let query = "select due::text, who from to_dos where name like 'Clean%' and done_at is null";
        sqlx::query_as(query).fetch_one(&mut hub.home().await).await.unwrap()
    };
    assert_eq!(toilet_now().await, (on(-2).to_string(), None));
    let item = &below(&seen, "Today")[0];
    assert_eq!(item.text.as_deref(), Some("2 weeks after completion"));
    let id = with(item.check.as_ref())["id"].clone();
    let mut changed = toilet;
    changed["id"] = id.clone();
    changed["people"] = json!([his.id, hers.id]);
    let seen = act(&emil, screen, &nothing, "change", changed.clone()).await;
    let item = &below(&seen, "Today")[0];
    assert_eq!(item.person.as_ref(), Some(&his.name), "whose turn it is");
    assert!(item.text.as_ref().unwrap().ends_with("Next time: Anna"), "{item:?}");

    // Whoever did it the longest ago is next, also after somebody has stepped in.
    let tick = async |session: &Session| {
        act(session, screen, &nothing, "tick", json!({ "id": id, "done": true })).await;
        toilet_now().await
    };
    assert_eq!(tick(&emil).await, (on(14).to_string(), Some(hers.id)));
    act(&emil, screen, &nothing, "take", json!({ "id": id, "who": his.id })).await;
    assert_eq!(tick(&emil).await.1, Some(hers.id));
    assert_eq!(tick(&anna).await.1, Some(his.id));
    act(&anna, screen, &nothing, "tick", json!({ "id": id, "done": false })).await;
    assert_eq!(toilet_now().await.1, Some(hers.id));

    // The assistant does not have to know how it goes on.
    let done = "update to_dos set done_at = now() where name like 'Clean%' and done_at is null";
    sqlx::raw_sql(done).execute(&mut hub.home().await).await.unwrap();
    let is_open = "select exists (select from to_dos where name like 'Clean%' and done_at is null)";
    while !sqlx::query_scalar::<_, bool>(is_open).fetch_one(&mut hub.home().await).await.unwrap() {
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert_eq!(toilet_now().await, (on(14).to_string(), Some(his.id)));
    is_in_activity(&hub, "Updated the due date or assignee of Clean the toilet").await;
    // What is missed on its day moves on without anybody, and everybody can see that it did.
    let bins = "insert into to_dos (list, name, due, repeat)
        select list, 'Bins', current_date - 8, '{\"type\": \"rule\", \"rule\": \"FREQ=WEEKLY\"}' from to_dos limit 1";
    sqlx::raw_sql(bins).execute(&mut hub.home().await).await.unwrap();
    is_in_activity(&hub, "Rescheduled a missed task: Bins").await;

    // Only the name is new, so it stays as it is.
    let (due, who) = toilet_now().await;
    changed["name"] = json!("Clean the bathroom");
    changed["due"] = json!(due);
    act(&emil, screen, &nothing, "change", changed).await;
    assert_eq!(toilet_now().await, (due, who));

    // Who did what.
    let chores = below(&look(&emil, screen).await, "Lists")[0].press.clone();
    let Some(Act::Set { to: mut state, .. }) = chores else { panic!("{chores:?}") };
    state.insert("past".into(), json!(true));
    let past = emil.screen(screen, &Touch { state, ..Touch::default() }).await.unwrap();
    assert_eq!(
        items(&past).iter().map(|item| item.person.clone().unwrap()).collect::<Vec<_>>(),
        [&*hers.name, &*his.name, &*his.name]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_task_has_a_time_and_a_reminder() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let page = to_do(&emil).await;
    let (screen, own) = (page.id, page.mine().unwrap());
    let nothing = Map::new();
    let today = ZonedDateTime::now().date();
    let tomorrow = today.saturating_add(1.day());
    let (his, hers) = (emil.me().await.unwrap().person, anna.me().await.unwrap().person);
    let lists = emil.task_lists().await.unwrap();
    let on = |name: &str| lists.iter().find(|list| list.name == name).unwrap();
    let pages: Vec<_> = lists.iter().map(|list| list.page).collect();
    assert_eq!(pages, [Some(own), Some(screen), Some(screen)]);

    // Only whoever has to do it sees it, and hears of it at that time.
    let nine = Time::constant(9, 0, 0, 0);
    let dentist =
        NewTask { name: "Call the dentist".into(), due: Some(tomorrow), time: Some(nine), ..NewTask::default() };
    let id = emil.add_task(&dentist).await.unwrap();
    let task = async || {
        let seen = look(&emil, own).await;
        below(&seen, "Next 7 days").into_iter().find(|item| item.title.starts_with("Call")).unwrap().clone()
    };
    assert_eq!((task().await.tags[0].text.as_str(), task().await.tags[0].time), ("Tomorrow", Some(nine)));
    let to_dos = async |session: &Session, audience| {
        let calendars = session.calendars().await.unwrap();
        let plans = calendars.iter().find(|one| one.details.name == "To-do" && one.audience == audience).unwrap();
        let time_zone = hub_client::time_zone();
        let to = today.saturating_add(21.days());
        let request = AgendaRequest { from: today, to, time_zone, calendars: vec![plans.id] };
        session.agenda(&request).await.unwrap().occurrences
    };
    let agenda = to_dos(&emil, Audience::Private).await;
    let [once] = &agenda[..] else { panic!("{agenda:?}") };
    let starts = once.starts_at.in_tz(&hub_client::time_zone()).unwrap();
    assert_eq!((starts.date(), starts.time(), &once.reminders[..]), (tomorrow, nine, &[0][..]));

    // Without the time, nobody is reminded.
    let change = json!({ "id": id, "name": "Call the clinic", "due": tomorrow, "time": null });
    act(&emil, own, &nothing, "change", change).await;
    assert_eq!((task().await.title.as_str(), task().await.tags[0].time), ("Call the clinic", None));
    let agenda = to_dos(&emil, Audience::Private).await;
    assert!(agenda[0].reminders.is_empty(), "{agenda:?}");

    // Several people take turns, also with something that was not added on the page.
    let bins = NewTask {
        name: "Take out the bins".into(),
        due: Some(tomorrow),
        repeat: Some(TaskRepeat { repeat: calendar::Repeat::Rule { rule: "FREQ=WEEKLY".into() }, after_done: false }),
        people: vec![hers.id, his.id],
        list: Some(on("Chores").id),
        ..NewTask::default()
    };
    emil.add_task(&bins).await.unwrap();
    let seen = look(&anna, screen).await;
    let bins = below(&seen, "Next 7 days").into_iter().find(|item| item.title == "Take out the bins").unwrap();
    assert_eq!(bins.person.as_ref(), Some(&hers.name));
    assert!(bins.text.as_ref().unwrap().ends_with("Next time: Emil"), "{bins:?}");

    // What is on the list is not added again, and what was bought is.
    let shopping = on("Shopping").id;
    let milk = NewTask { name: "Oat milk".into(), list: Some(shopping), ..NewTask::default() };
    let first = emil.add_task(&milk).await.unwrap();
    let again = NewTask { name: "oat milk".into(), ..milk };
    assert_eq!(refusal(anna.add_task(&again).await.unwrap_err()), ProblemCode::BadRequest);
    anna.tick_task(first, true).await.unwrap();
    let second = anna.add_task(&again).await.unwrap();
    let all = "select id, done_at is not null from to_dos where lower(name) = 'oat milk'";
    let all: Vec<(Uuid, bool)> = sqlx::query_as(all).fetch_all(&mut hub.home().await).await.unwrap();
    assert_eq!(all, [(second, false)]);
    let lists = emil.task_lists().await.unwrap();
    let words = &lists.iter().find(|list| list.id == shopping).unwrap().words;
    assert!(["buy ", "milk", "oat milk"].iter().all(|word| words.iter().any(|known| known == word)));

    // Every list knows what was on it, so that the same task goes there again. Nobody hears that of a list that they
    // can't see.
    let has = |lists: &[TaskList], name: &str| {
        let on = |names: &[String]| names.iter().any(|known| known == name);
        let list = lists.iter().find(|list| on(&list.tasks) || on(&list.words))?;
        Some((list.name.clone(), on(&list.open)))
    };
    emil.tick_task(id, true).await.unwrap();
    let (his, hers) = (emil.task_lists().await.unwrap(), anna.task_lists().await.unwrap());
    assert_eq!((has(&his, "call the clinic"), has(&hers, "call the clinic")), (Some(("Tasks".into(), false)), None));
    assert_eq!(has(&hers, "oat milk"), Some(("Shopping".into(), true)));
    hub.running.stop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn people_share_a_task_the_way_they_choose() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let page = to_do(&emil).await;
    let (screen, own) = (page.id, page.mine().unwrap());
    let nothing = Map::new();
    let today = ZonedDateTime::now().date();
    let on = |days: i32| today.saturating_add(days.days());
    let (his, hers) = (emil.me().await.unwrap().person, anna.me().await.unwrap().person);
    let now = async |name: &str| -> (String, Option<Uuid>, Uuid) {
        let query = "select coalesce(due::text, ''), who, id from to_dos where name = $1 and repeat_of is null";
        sqlx::query_as(query).bind(name).fetch_one(&mut hub.home().await).await.unwrap()
    };

    // From somebody's own page, everything about a task is said where it is added, and it goes where the others see it.
    let form = |look: &Look| {
        let form =
            look.parts.iter().find_map(|part| if let Part::Form(form) = part { Some(form.clone()) } else { None });
        form.unwrap()
    };
    let adding = form(&look(&emil, own).await);
    let kinds: Vec<_> = adding.fields.iter().map(|field| field.name.as_str()).collect();
    assert_eq!(kinds, ["name", "list", "people", "turns", "due", "time", "repeat"]);
    let people = &adding.fields[2].options;
    assert_eq!((people[0].label.as_str(), people[0].at), (his.name.as_str(), None), "whoever adds it comes first");
    assert_eq!((people[1].label.as_str(), people[1].at), (hers.name.as_str(), Some(Audience::Home)));
    let shopping = adding.fields[1].options.iter().find(|list| list.label.starts_with("Shopping")).unwrap();
    assert!(shopping.words.iter().any(|word| word == "milk"));
    let chores = adding.fields[1].options.iter().find(|list| list.label.starts_with("Chores")).unwrap();
    assert_eq!((chores.at, chores.words.len()), (Some(Audience::Home), 0));
    let add = async |name: &str, turns: &str| {
        let values = json!({
            "name": name, "list": chores.value, "people": [his.id, hers.id], "turns": turns, "due": today, "repeat": every("WEEKLY"),
        });
        let values = serde_json::from_value(values).unwrap();
        let doing = Doing { action: "add".into(), values, at: chores.at, ..Doing::default() };
        emil.screen(own, &Touch { act: Some(doing), ..Touch::default() }).await.unwrap();
        now(name).await.2
    };

    // Exactly every other week, whoever steps in.
    let bins = add("Bins", "fixed").await;
    assert_eq!(now("Bins").await.1, Some(his.id));
    act(&anna, screen, &nothing, "take", json!({ "id": bins, "who": hers.id })).await;
    act(&anna, screen, &nothing, "tick", json!({ "id": bins, "done": true })).await;
    assert_eq!(now("Bins").await, (on(7).to_string(), Some(hers.id), bins), "it was his turn, so hers is next");
    act(&anna, screen, &nothing, "skip", json!({ "id": bins })).await;
    assert_eq!(now("Bins").await, (on(14).to_string(), Some(his.id), bins), "a skipped week is somebody's week, too");
    // Two weeks that nobody did anything are two turns.
    let late = "update to_dos set due = due - 28, first_due = first_due - 28 where name = 'Bins' and repeat_of is null";
    sqlx::raw_sql(late).execute(&mut hub.home().await).await.unwrap();
    is_in_activity(&hub, "Rescheduled a missed task: Bins").await;
    assert_eq!(now("Bins").await, (today.to_string(), Some(his.id), bins));

    // Fair is whoever did it the longest ago.
    let floor = add("Floor", "fair").await;
    act(&anna, screen, &nothing, "take", json!({ "id": floor, "who": hers.id })).await;
    act(&anna, screen, &nothing, "tick", json!({ "id": floor, "done": true })).await;
    assert_eq!(now("Floor").await.1, Some(his.id));

    // Together it is everyone's each time, also for the rule that looks for what has nobody.
    let garden = add("Garden", "together").await;
    let seen = look(&emil, screen).await;
    let item = below(&seen, "Today").into_iter().find(|item| item.title == "Garden").unwrap().clone();
    assert_eq!((item.people.len(), item.person), (2, None));
    assert!(item.text.unwrap().ends_with(" together"));
    act(&anna, screen, &nothing, "tick", json!({ "id": garden, "done": true })).await;
    assert_eq!(now("Garden").await, (on(7).to_string(), None, garden));

    // Everybody can see in the calendar whose week it is.
    let calendars = emil.calendars().await.unwrap();
    let plans = calendars.iter().find(|one| one.details.name == "To-do" && one.audience == Audience::Home).unwrap();
    let time_zone = hub_client::time_zone();
    let request = AgendaRequest { from: today, to: on(21), time_zone, calendars: vec![plans.id] };
    let agenda = emil.agenda(&request).await.unwrap().occurrences;
    let whose = |name: &str| -> Vec<Vec<Uuid>> {
        let times = agenda.iter().filter(|one| one.title == name && one.look != calendar::Look::Task { done: true });
        times.map(|one| one.people.iter().map(|person| person.person).collect()).collect()
    };
    assert_eq!(whose("Bins"), [[his.id], [hers.id], [his.id]]);
    assert_eq!(whose("Garden").last().map(Vec::len), Some(2));
    let query = "select name, turns, turn_of from to_dos where repeat_of is null order by name";
    let all: Vec<(String, String, Option<Uuid>)> =
        sqlx::query_as(query).fetch_all(&mut hub.home().await).await.unwrap();
    let all: Vec<_> = all.iter().map(|(name, turns, of)| (name.as_str(), turns.as_str(), *of)).collect();
    assert_eq!(all, [("Bins", "fixed", None), ("Floor", "fair", None), ("Garden", "together", None)]);

    // The first task for everyone makes a list for it.
    let known = add("Hall", "fair").await;
    act(&emil, screen, &nothing, "drop", json!({ "id": chores.value })).await;
    let lists = form(&look(&emil, own).await).fields[1].options.clone();
    let first = lists.iter().find(|list| list.label == "Tasks (Everyone at home)").unwrap();
    let values = json!({ "name": "Windows", "list": first.value, "people": [known, hers.id] });
    let values = serde_json::from_value(values).unwrap();
    let doing = Doing { action: "add".into(), values, at: first.at, ..Doing::default() };
    emil.screen(own, &Touch { act: Some(doing), ..Touch::default() }).await.unwrap();
    assert_eq!(now("Windows").await.1, Some(hers.id), "only those who are known there");

    // What is bought is cut into its parts.
    let list = json!({ "list": shopping.value, "name": "Buy milk, eggs and bread, mac and cheese" });
    act(&emil, screen, &nothing, "add", list).await;
    let bought = "select name from to_dos where list = $1::uuid order by created_at, name";
    let bought: Vec<String> =
        sqlx::query_scalar(bought).bind(&shopping.value).fetch_all(&mut hub.home().await).await.unwrap();
    assert_eq!(bought.len(), 4, "{bought:?}");
    assert!(bought.iter().any(|name| name == "Mac and cheese") && bought.iter().any(|name| name == "Bread"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_newer_hub_keeps_how_tasks_repeat() {
    let hub = TestHub::start().await;
    let emil = common::owner(&hub).await;
    let before = "alter table to_dos drop column repeat, add column every interval;
        insert into to_dos (list, name, due, every) select id, 'Bins', current_date, '7 days' from to_do_lists where kind = 'tasks';
        insert into to_dos (list, name, due, every) select id, 'Filter', current_date, '3 months' from to_do_lists where kind = 'tasks';
        update screens set code = 'const view = () => [''old'']' where name = 'To-do'";
    sqlx::raw_sql(before).execute(&mut hub.home().await).await.unwrap();
    let hub = hub.restart().await;
    let screen = to_do(&emil).await.id;
    assert_eq!(names(&below(&look(&emil, screen).await, "Today")), ["Bins", "Filter"]);
    let rules = "select repeat->>'rule' from to_dos order by name";
    let rules: Vec<String> = sqlx::query_scalar(rules).fetch_all(&mut hub.home().await).await.unwrap();
    assert_eq!(rules, ["FREQ=WEEKLY;INTERVAL=1", "FREQ=MONTHLY;INTERVAL=3"]);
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
    let page = to_do(&emil).await;
    let today = ZonedDateTime::now().date();
    let trip = async |screen: Uuid, name: &str, days: i32, things: &str| {
        let starts = today.saturating_add(days.days());
        let made =
            act(&emil, screen, &Map::new(), "create", json!({ "name": name, "kind": "packing", "starts": starts }))
                .await
                .state;
        if !things.is_empty() {
            act(&emil, screen, &made, "add", json!({ "list": made["list"], "name": things })).await;
        }
    };
    trip(page.id, "Kyoto", 9, "Passports").await;
    trip(page.id, "A picnic", 1, "").await;
    assert!(leaving(&emil).await.is_empty(), "one is far away, and the other has nothing on its list");
    trip(page.id, "Lisbon", 1, "Passports, Sun cream, Chargers, Books, Umbrella").await;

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
    trip(page.mine().unwrap(), "Secret trip", 0, "Ring").await;
    let his = leaving(&emil).await;
    assert_eq!((his.len(), his[0].title.as_str(), his[0].weight), (1, "Secret trip is today", Weight::Urgent));
    assert_eq!(his[0].text, "1 item on your private list is not packed: Ring");
    assert_eq!(leaving(&anna).await, hers);
}

/// As if the page To-do had never been there.
const WITHOUT: &str = "
    delete from entities where kind = 'list';
    drop table to_dos, to_do_lists;
    delete from screens;";

/// The hub reads these tables at the same moment, and then the database lets one of the two try again.
async fn without_tasks(home: &mut sqlx::PgConnection) {
    const DEADLOCK: &str = "40P01";
    while let Err(error) = sqlx::raw_sql(WITHOUT).execute(&mut *home).await {
        let code = error.as_database_error().and_then(|error| error.code());
        assert_eq!(code.as_deref(), Some(DEADLOCK), "{error}");
    }
}

/// As if an older hub had made its pages, with something on them.
const BEFORE: &str = "
    create table chores (id uuid primary key references entities on delete cascade, who uuid, due date, done_at timestamptz);
    create table packing_lists (id uuid primary key references entities on delete cascade, event uuid, starts date, ends date);
    create table packing_items (
        id uuid primary key default uuidv7(), list uuid references packing_lists on delete cascade,
        name text not null default '', who uuid, packed_at timestamptz, created_at timestamptz not null default now()
    );
    with made as (insert into entities (kind, name) values ('chore', 'Water the plants') returning id)
    insert into chores (id, due) select id, '2027-05-04' from made;
    with made as (insert into entities (kind, name) values ('packing list', 'Lisbon') returning id)
    insert into packing_lists (id, starts) select id, current_date + 3 from made;
    insert into packing_items (list, name, packed_at) select id, 'Passports', now() from packing_lists;
    insert into screens (screen, name, icon, code, why, from_hub) values
        ('01900000-0000-7000-8000-000000000001', 'Chores', 'chores', 'const view = () => [''old'']', 'Included from the start', true),
        ('01900000-0000-7000-8000-000000000002', 'Packing', 'suitcase', 'const view = () => [''old'']', 'Included from the start', true);";

#[tokio::test(flavor = "multi_thread")]
async fn a_newer_hub_moves_the_former_pages_into_one() {
    let hub = TestHub::start().await;
    let emil = common::owner(&hub).await;
    without_tasks(&mut hub.home().await).await;
    sqlx::raw_sql(BEFORE).execute(&mut hub.home().await).await.unwrap();
    // The assistant has added something to them.
    let more = "alter table chores add column room text;
        update chores set room = 'Kitchen';
        create table watering (chore uuid references chores on delete cascade);
        insert into watering select id from chores;
        insert into packing_items (name) values ('On no list')";
    sqlx::raw_sql(more).execute(&mut hub.home().await).await.unwrap();
    let hub = hub.restart().await;
    let screens = emil.screens().await.unwrap();
    assert_eq!(screens.iter().map(|screen| screen.name.as_str()).collect::<Vec<_>>(), ["To-do"]);
    let id = screens[0].id;
    assert_eq!(id, "01900000-0000-7000-8000-000000000001".parse::<Uuid>().unwrap(), "it keeps its place");
    let seen = look(&emil, id).await;
    assert_eq!(names(&below(&seen, "Lists")), ["Chores", "Shopping"]);
    assert_eq!(below(&seen, "Lists")[0].end.as_deref(), Some("1"));
    assert_eq!(below(&seen, "Trips")[0].end.as_deref(), Some("1 of 1"));
    let left: Option<String> =
        sqlx::query_scalar("select coalesce(to_regclass('chores'), to_regclass('packing_items'))::text")
            .fetch_one(&mut hub.home().await)
            .await
            .unwrap();
    assert_eq!(left, None);

    // What nobody but the family knows of is kept, and goes when they delete what it belongs to.
    let kept = "select concat_ws(', ', (select string_agg(entity_name || ': ' || room, ', ') from former.chores),
        (select string_agg(name, ', ' order by name) from former.packing_items), (select count(*) from watering))";
    let kept = async || sqlx::query_scalar::<_, String>(kept).fetch_one(&mut hub.home().await).await.unwrap();
    assert_eq!(kept().await, "Water the plants: Kitchen, On no list, Passports, 1");
    let delete = "delete from to_dos where name = 'Water the plants'; delete from entities where name = 'Lisbon'";
    sqlx::raw_sql(delete).execute(&mut hub.home().await).await.unwrap();
    assert_eq!(kept().await, "On no list, 0");
}

#[tokio::test(flavor = "multi_thread")]
async fn former_pages_beside_the_new_one_move_as_well() {
    let hub = TestHub::start().await;
    let emil = common::owner(&hub).await;
    let id = to_do(&emil).await.id;
    // The first hubs worded it differently that a page came with them, so the next ones took it for a page of the family.
    sqlx::raw_sql(BEFORE).execute(&mut hub.home().await).await.unwrap();
    let as_once = "update screens set from_hub = null, why = case name
            when 'Chores' then 'Every home begins with it' when 'Packing' then 'A newer hub came with a better one' else why end";
    sqlx::raw_sql(as_once).execute(&mut hub.home().await).await.unwrap();
    let hub = hub.restart().await;
    let screens = emil.screens().await.unwrap();
    assert_eq!(screens.iter().map(|screen| (screen.id, screen.name.as_str())).collect::<Vec<_>>(), [(id, "To-do")]);
    let seen = look(&emil, id).await;
    assert_eq!(names(&below(&seen, "Lists")), ["Chores", "Shopping"]);
    assert_eq!(below(&seen, "Lists")[0].end.as_deref(), Some("1"));
    assert_eq!(below(&seen, "Trips")[0].end.as_deref(), Some("1 of 1"));
    drop(hub);
}

#[tokio::test(flavor = "multi_thread")]
async fn what_somebody_changed_stays_as_it_is() {
    let hub = TestHub::start().await;
    let emil = common::owner(&hub).await;
    // The family has changed one of the pages, and the assistant shows the lists of the other one somewhere else.
    let mut home = hub.home().await;
    without_tasks(&mut home).await;
    sqlx::raw_sql(BEFORE).execute(&mut home).await.unwrap();
    sqlx::raw_sql(
        "insert into screens (screen, name, icon, code, why)
         select screen, name, icon, 'const view = () => [''ours'']', 'We like it better' from screens where name = 'Chores';
         insert into screens (screen, name, icon, code, why) values
         (uuidv7(), 'Suitcases', 'suitcase', 'const view = () => [String(sql`select from packing_items`.length)]', 'For Emil')",
    )
    .execute(&mut home)
    .await
    .unwrap();
    let hub = hub.restart().await;
    let screens = emil.screens().await.unwrap();
    let mut all: Vec<&str> = screens.iter().map(|screen| screen.name.as_str()).collect();
    all.sort_unstable();
    assert_eq!(all, ["Chores", "Packing", "Suitcases", "To-do"]);
    let count = "select (select count(*) from chores) + (select count(*) from packing_items)";
    let kept: i64 = sqlx::query_scalar(count).fetch_one(&mut hub.home().await).await.unwrap();
    assert_eq!(kept, 2);

    // The page of the hub gets better with every version as well, until somebody changes it.
    let change = "update screens set code = 'const view = () => [''old'']' where name = 'To-do'";
    sqlx::raw_sql(change).execute(&mut hub.home().await).await.unwrap();
    let hub = hub.restart().await;
    let id = to_do(&emil).await.id;
    assert_eq!(names(&below(&look(&emil, id).await, "Lists")), ["Chores", "Shopping"]);
    let change = "insert into screens (screen, name, icon, code, why)
        select screen, name, icon, 'const view = () => [''ours'']', 'We like it better' from screens where name = 'To-do' limit 1";
    sqlx::raw_sql(change).execute(&mut hub.home().await).await.unwrap();
    let hub = hub.restart().await;
    assert!(format!("{:?}", look(&emil, id).await.parts).contains("ours"));
    drop(hub);
}

/// The search and the wiki know a task, and not its list.
/// Whoever makes a list elsewhere, such as the assistant, gets the same as on the page.
#[tokio::test(flavor = "multi_thread")]
async fn a_whole_list_is_made_at_once() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let screen = to_do(&emil).await.id;
    let today = ZonedDateTime::now().date();
    let home = emil.calendars().await.unwrap();
    let home = home.into_iter().find(|calendar| calendar.audience == Audience::Home).unwrap().id;
    let (first, last) = (today.saturating_add(20.days()), today.saturating_add(26.days()));
    let trip = EventDetails {
        calendar: home,
        title: "Skiing".into(),
        when: When::Days { first, last },
        repeat: None,
        location: "Hemsedal".into(),
        notes: String::new(),
        color: None,
        icon: None,
        busy: true,
        status: EventStatus::Confirmed,
        reminders: vec![],
        people: vec![],
        guests: None,
        meeting: None,
    };
    let trip = emil.add_event(&trip).await.unwrap().id;
    let who = anna.me().await.unwrap().person.id;
    let task = |name: &str| NewTask { name: name.into(), ..NewTask::default() };
    let new = NewList {
        audience: Audience::Home,
        name: "Skiing".into(),
        kind: NewListKind::Packing,
        tasks: vec![task("Skis"), NewTask { who: Some(who), ..task(" Sun cream ") }, task(" ")],
        event: Some(trip),
        starts: None,
        ends: None,
    };
    let list = emil.make_task_list(&new).await.unwrap();
    let there = Touch { state: json!({ "list": list }).as_object().unwrap().clone(), ..Touch::default() };
    let look = anna.screen(screen, &there).await.unwrap();
    assert_eq!(titles(&look), ["Skis", "Sun cream"]);
    assert!(items(&look)[1].person.is_some());
    let again = emil.make_task_list(&new).await.unwrap_err();
    assert!(matches!(&again, Error::Refused(problem) if problem.title.starts_with("This trip has a packing list")));
    let unknown = emil.make_task_list(&NewList { event: Some(Uuid::now_v7()), ..new.clone() }).await.unwrap_err();
    assert!(matches!(&unknown, Error::Refused(problem) if problem.title.starts_with("There is no such trip")));

    // Things can go on it later, but whatever comes up elsewhere does not belong there.
    emil.add_task(&NewTask { list: Some(list), ..task("Gloves") }).await.unwrap();
    assert_eq!(items(&anna.screen(screen, &there).await.unwrap()).len(), 3);
    assert!(emil.task_lists().await.unwrap().iter().all(|one| one.id != list));

    // What is private stays that way.
    let own = NewList { audience: Audience::Private, name: "Gifts".into(), event: None, ..new };
    let own = emil.make_task_list(&NewList { kind: NewListKind::Tasks, ..own }).await.unwrap();
    assert!(emil.task_lists().await.unwrap().iter().any(|one| one.id == own && one.open.len() == 2));
    assert!(anna.task_lists().await.unwrap().iter().all(|one| one.id != own));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_task_that_somebody_looks_for_is_on_its_list() {
    let hub = TestHub::start().await;
    let (emil, _) = family(&hub).await;
    let screen = to_do(&emil).await.id;
    let mut last = None;
    for (list, name) in [("House", "Bins"), ("Garden", "Rake")] {
        let made = act(&emil, screen, &Map::new(), "create", json!({ "name": list, "kind": "tasks" })).await;
        last = Some(act(&emil, screen, &made.state, "add", json!({ "list": made.state["list"], "name": name })).await);
    }
    let last = last.unwrap();
    let rake = with(items(&last)[0].check.as_ref())["id"].clone();
    assert_eq!(emil.screen_showing(rake.as_str().unwrap().parse().unwrap()).await.unwrap(), Some(screen));

    let at = async |state: Value| {
        let state = state.as_object().unwrap().clone();
        emil.screen(screen, &Touch { state, ..Touch::default() }).await.unwrap()
    };
    assert_eq!(at(json!({ "task": rake })).await.parts, last.parts);
    // From there they can go back to all lists.
    let all = at(json!({ "task": rake, "list": null })).await;
    assert!(titles(&all).contains(&"House"), "{all:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn what_was_deleted_can_be_put_back() {
    let hub = TestHub::start().await;
    let (emil, _) = family(&hub).await;
    let screen = to_do(&emil).await.id;
    let today = ZonedDateTime::now().date();
    let nothing = Map::new();
    let made = act(&emil, screen, &nothing, "create", json!({ "name": "House", "kind": "tasks" })).await;
    act(&emil, screen, &made.state, "add", json!({ "list": made.state["list"], "name": "Water the plants" })).await;
    let before = act(&emil, screen, &made.state, "add", json!({ "list": made.state["list"], "name": "Bins" })).await;
    let bins = items(&before).into_iter().find(|item| item.title == "Bins").unwrap();
    let weekly = json!({ "id": with(bins.check.as_ref())["id"], "name": "Bins", "due": today, "repeat": { "type": "rule", "rule": "FREQ=WEEKLY" } });
    act(&emil, screen, &made.state, "change", weekly).await;
    // What was done before is its history, and knows it again afterwards.
    let before = act(&emil, screen, &made.state, "tick", with(bins.check.as_ref())).await;

    let bins = below(&before, "Upcoming").remove(0);
    let delete = bins.buttons.last().unwrap();
    let gone = act(&emil, screen, &made.state, "remove", with(Some(&delete.press))).await;
    assert_eq!(gone.say.as_deref(), Some("“Bins” and all future dates deleted"));
    assert_eq!(titles(&gone), ["Water the plants", "Bins"]);

    let back = act(&emil, screen, &made.state, "restore", with(delete.undo.as_ref())).await;
    assert_eq!(back.parts, before.parts, "it is where it was, with its day and how often it repeats");
}

/// A task as the hub has it now: when it is due, who does it, and what being away did to it.
type Now = (Option<String>, Option<Uuid>, Option<String>);

#[tokio::test(flavor = "multi_thread")]
async fn being_away_pauses_tasks_and_passes_them_on() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let page = to_do(&emil).await;
    let (screen, own, her_own) = (page.id, page.mine().unwrap(), to_do(&anna).await.mine().unwrap());
    let nothing = Map::new();
    let today = ZonedDateTime::now().date();
    let on = |days: i32| today.saturating_add(days.days());
    let (his, hers) = (emil.me().await.unwrap().person.id, anna.me().await.unwrap().person.id);
    let leo = emil.add_person("Leo").await.unwrap().id;
    emil.look_after(leo, vec![his, hers]).await.unwrap();

    let after_done = json!({ "type": "rule", "rule": "FREQ=WEEKLY", "after_done": true });
    for (name, days, repeat, people) in [
        ("Clean the bathroom", 4, every("WEEKLY"), json!([his, hers])),
        ("Take out the bins", 5, every("WEEKLY"), json!([])),
        ("Water the plants", 6, every("WEEKLY"), json!([])),
        ("Pay the rent", 5, every("MONTHLY"), json!([his])),
        ("Vacuum", 3, after_done, json!([])),
        ("Tidy the room", 4, every("WEEKLY"), json!([leo])),
    ] {
        let task = json!({ "name": name, "due": on(days), "repeat": repeat, "people": people });
        act(&emil, screen, &nothing, "add", task).await;
    }
    // There is only one of each of these, and only one says what kind of task it is.
    for (name, days) in [("Clean the oven", 7), ("Clear out the attic", 8)] {
        act(&emil, screen, &nothing, "add", json!({ "name": name, "due": on(days) })).await;
    }
    act(&emil, own, &nothing, "add", json!({ "name": "Water my orchid", "due": on(5), "repeat": every("WEEKLY") }))
        .await;

    let now = async |name: &str| -> Now {
        let query = "select due::text, who, away->>'did' from to_dos where name = $1 and done_at is null";
        sqlx::query_as(query).bind(name).fetch_optional(&mut hub.home().await).await.unwrap().unwrap_or_default()
    };
    // The hub looks at the calendar by itself, so it takes a moment.
    let settles = async |name: &str, due: i32, who: Option<Uuid>, did: Option<&str>| {
        let wanted: Now = (Some(on(due).to_string()), who, did.map(str::to_owned));
        for _ in 0..100 {
            if now(name).await == wanted {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        let known = "select string_agg(concat_ws(' ', title, starts_on, back_on, counts, person), '; ') from absences";
        let known: Option<String> = sqlx::query_scalar(known).fetch_one(&mut hub.home().await).await.unwrap();
        panic!("{name}: {:?} and not {wanted:?}, while away are {known:?}", now(name).await);
    };
    let calendars = emil.calendars().await.unwrap();
    let family = calendars.iter().find(|one| one.details.name == "Family").unwrap().id;
    let private = calendars.iter().find(|one| one.details.name == "Personal").unwrap().id;
    let plan = |calendar: Uuid, title: &str, (first, last): (i32, i32), people: &[Uuid]| EventDetails {
        calendar,
        title: title.into(),
        when: When::Days { first: on(first), last: on(last) },
        repeat: None,
        location: String::new(),
        notes: String::new(),
        color: None,
        icon: None,
        busy: true,
        status: EventStatus::Confirmed,
        reminders: vec![],
        people: people
            .iter()
            .map(|person| calendar::Participant { person: *person, reply: calendar::Reply::Yes })
            .collect(),
        guests: None,
        meeting: None,
    };

    // Nobody says anything to the page. The trip is in the calendar, and that is enough.
    let trip = emil.add_event(&plan(family, "Holiday in Spain", (3, 12), &[his, hers])).await.unwrap();
    settles("Clean the bathroom", 18, Some(his), Some("waits")).await;
    settles("Take out the bins", 2, None, Some("before")).await;
    settles("Water the plants", 2, None, Some("before")).await;
    settles("Vacuum", 13, None, Some("waits")).await;
    settles("Tidy the room", 18, Some(leo), Some("waits")).await;
    settles("Pay the rent", 5, Some(his), None).await;
    settles("Clean the oven", 13, None, Some("waits")).await;
    settles("Clear out the attic", 8, None, None).await;
    let help = "Find someone for “Water the plants”";
    settles(help, 0, None, Some("ask")).await;
    is_in_activity(&hub, "Paused 4 tasks because someone is away: Vacuum, Clean the bathroom, Tidy the room, Clean the oven. Moved 2 tasks to before a trip: Take out the bins, Water the plants").await;

    // Everybody sees why, and can have it back.
    let seen = look(&anna, her_own).await;
    let find = |look: &Look, name: &str| {
        items(look).into_iter().find(|item| item.title == name && item.checked == Some(false)).cloned().unwrap()
    };
    let text = |look: &Look, name: &str| find(look, name).text.unwrap_or_default();
    let paused = text(&seen, "Vacuum");
    assert!(paused.starts_with("Paused until ") && paused.contains(", everyone is away"), "{paused}");
    assert!(text(&seen, "Take out the bins").starts_with("Do it before you leave on "));
    let trips = below(&seen, "Trips");
    assert_eq!(names(&trips), ["Holiday in Spain"]);
    assert_eq!(trips[0].end.as_deref(), Some("No packing list"));
    assert!(trips[0].text.as_ref().unwrap().ends_with("4 tasks paused · 2 tasks due before leaving"), "{trips:?}");
    // The page of the trip shows which ones, and has the same buttons.
    let Some(Act::Set { to: opened, .. }) = trips[0].press.clone() else { panic!("{trips:?}") };
    for (session, page) in [(&anna, her_own), (&emil, screen)] {
        let of_trip = session.screen(page, &Touch { state: opened.clone(), ..Touch::default() }).await.unwrap();
        let mut paused = names(&below(&of_trip, "Paused"));
        paused.sort_unstable();
        assert_eq!(paused, ["Clean the bathroom", "Clean the oven", "Tidy the room", "Vacuum"]);
        assert_eq!(names(&below(&of_trip, "Due before leaving")), [help, "Take out the bins", "Water the plants"]);
        assert!(format!("{:?}", of_trip.parts).contains("Keep all as planned"), "{of_trip:?}");
        let says_it_again = |item: &&Item| item.tags.iter().any(|tag| tag.text == "Holiday in Spain");
        assert!(!items(&of_trip).iter().any(says_it_again), "{of_trip:?}");
    }
    let vacuum = find(&seen, "Vacuum");
    let keep = vacuum.buttons.iter().find(|button| button.label == "Keep as planned").unwrap();
    act(&anna, screen, &nothing, "keep", with(Some(&keep.press))).await;
    settles("Vacuum", 3, None, None).await;
    act(&anna, screen, &nothing, "restore", with(keep.undo.as_ref())).await;
    settles("Vacuum", 13, None, Some("waits")).await;
    // What could have to be done by then stays, and somebody can say that it waits as well.
    let attic = find(&seen, "Clear out the attic");
    assert!(attic.text.as_ref().unwrap().starts_with("Everyone is away on "), "{attic:?}");
    let wait = attic.buttons.iter().find(|button| button.label == "Pause until someone's back").unwrap();
    act(&anna, screen, &nothing, "wait", with(Some(&wait.press))).await;
    settles("Clear out the attic", 14, None, Some("waits")).await;
    act(&anna, screen, &nothing, "restore", with(wait.undo.as_ref())).await;
    settles("Clear out the attic", 8, None, None).await;
    // Whoever plans something for a day of the trip means that day.
    act(&anna, screen, &nothing, "add", json!({ "name": "Clean the cabin", "due": on(9) })).await;
    settles("Clean the cabin", 9, None, None).await;

    // What was done before they leave waits until they are back, and there is no heap of what was missed.
    let bins = with(find(&seen, "Take out the bins").check.as_ref());
    act(&anna, screen, &nothing, "tick", bins).await;
    // It was only today, so it is not needed twice.
    settles("Take out the bins", 19, None, Some("waits")).await;

    // All of it goes back with one press, and once more.
    let all = with(Some(&trips[0].buttons[0].press));
    let planned = act(&anna, screen, &nothing, "during", all.clone()).await;
    assert_eq!(planned.say.as_deref(), Some("Tasks go on as planned during “Holiday in Spain”"));
    assert_eq!(now("Clean the bathroom").await, (Some(on(4).to_string()), Some(his), None));
    assert_eq!(now("Water the plants").await, (Some(on(6).to_string()), None, None));
    assert_eq!(now(help).await, (None, None, None));
    let seen = look(&anna, her_own).await;
    assert!(below(&seen, "Trips")[0].text.as_ref().unwrap().ends_with("Tasks go on as planned"));
    // The hub looks at the calendar again and leaves it like that.
    let mut details = plan(family, "Two weeks of holiday", (3, 12), &[his, hers]);
    let edit = |version: i64, details: &EventDetails| calendar::EditEvent {
        version,
        scope: calendar::Scope::All,
        original: None,
        undo: None,
        details: details.clone(),
        attachments: Default::default(),
    };
    let trip = emil.change_event(trip.id, &edit(trip.version, &details)).await.unwrap();
    for _ in 0..100 {
        if below(&look(&anna, her_own).await, "Trips")[0].title == details.title {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert_eq!(now("Clean the bathroom").await, (Some(on(4).to_string()), Some(his), None));
    let again = with(Some(&below(&look(&anna, her_own).await, "Trips")[0].buttons[0].press));
    act(&anna, screen, &nothing, "during", again).await;
    settles("Clean the bathroom", 18, Some(his), Some("waits")).await;

    // Only one of them goes after all, so the other one does it, and what is for anybody goes on.
    details.people.pop();
    let trip = emil.change_event(trip.id, &edit(trip.version, &details)).await.unwrap();
    settles("Clean the bathroom", 4, Some(hers), Some("passed")).await;
    settles("Water the plants", 6, None, None).await;
    let seen = look(&anna, her_own).await;
    assert!(text(&seen, "Clean the bathroom").starts_with("You do it this time, Emil is away · "), "{seen:?}");
    assert_eq!(now(help).await, (None, None, None));
    // It was his turn, so it is his again once he is back.
    let bathroom = with(find(&seen, "Clean the bathroom").check.as_ref());
    act(&anna, screen, &nothing, "tick", bathroom).await;
    settles("Clean the bathroom", 11, Some(hers), Some("passed")).await;
    emil.delete_event(trip.id, &calendar::DeleteEvent::default()).await.unwrap();
    settles("Clean the bathroom", 11, Some(his), None).await;

    // Whoever is ill does nothing either, and nobody else hears of a trip that only one of them knows.
    emil.add_event(&plan(family, "Emil is ill", (10, 12), &[his])).await.unwrap();
    settles("Clean the bathroom", 11, Some(hers), Some("passed")).await;
    assert!(text(&look(&anna, her_own).await, "Clean the bathroom").contains("Emil isn't well"));
    emil.add_event(&plan(private, "Surprise trip", (1, 8), &[])).await.unwrap();
    let mut mine = None;
    for _ in 0..100 {
        mine = Some(look(&emil, own).await);
        if text(mine.as_ref().unwrap(), "Water my orchid").starts_with("Do it before you leave") {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert!(text(&mine.unwrap(), "Water my orchid").starts_with("Do it before you leave tomorrow"));
    assert_eq!(now("Take out the bins").await.2, None);
    let known = "select exists (select from absences where title like 'Surprise%')";
    assert!(!sqlx::query_scalar::<_, bool>(known).fetch_one(&mut hub.home().await).await.unwrap());
    let hers = serde_json::to_string(&look(&anna, her_own).await).unwrap();
    assert!(!hers.contains("Surprise"), "{hers}");
}

/// Says what kind of tasks these are.
fn knows_tasks(last: &str) -> &'static str {
    match last {
        _ if !last.contains("tasks in a household") => "none",
        _ if last.contains("bonsai") => "1: that depends",
        _ if last.contains("attic") && last.contains("Luna") => "1: waits\n2: Someone.",
        _ if last.contains("attic") => "1: waits",
        _ => "1: someone",
    }
}

#[tokio::test]
async fn the_assistant_knows_which_tasks_can_wait() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let asked = model(&emil, knows_tasks).await;
    // Every open app does this, and from then on there is an assistant for this person.
    emil.ai().conversations().await.unwrap();
    let page = to_do(&emil).await;
    let (screen, own) = (page.id, page.mine().unwrap());
    let on = |days: i32| ZonedDateTime::now().date().saturating_add(days.days());
    let people = [&emil, &anna].map(async |one| one.me().await.unwrap().person.id);
    let going = |person| calendar::Participant { person, reply: calendar::Reply::Yes };
    let people = futures::future::join_all(people).await.into_iter().map(going).collect();
    let calendars = emil.calendars().await.unwrap();
    let trip = EventDetails {
        calendar: calendars.iter().find(|one| one.details.name == "Family").unwrap().id,
        title: "Holiday in Spain".into(),
        when: When::Days { first: on(3), last: on(12) },
        repeat: None,
        location: String::new(),
        notes: String::new(),
        color: None,
        icon: None,
        busy: true,
        status: EventStatus::Confirmed,
        reminders: vec![],
        people,
        guests: None,
        meeting: None,
    };
    emil.add_event(&trip).await.unwrap();
    // No word in these says what kind of task it is.
    for (screen, name, repeat) in [
        (screen, "Clear out the attic", Value::Null),
        (screen, "Say hello to Luna", every("WEEKLY")),
        (own, "Talk to the bonsai", every("WEEKLY")),
    ] {
        act(&emil, screen, &Map::new(), "add", json!({ "name": name, "due": on(5), "repeat": repeat })).await;
    }

    let wanted = [("Clear out the attic", "waits", on(13)), ("Say hello to Luna", "before", on(2))]
        .map(|(name, did, due)| (name.to_owned(), Some(did.to_owned()), Some(due.to_string())));
    let mut now: Vec<(String, Option<String>, Option<String>)> = vec![];
    for _ in 0..150 {
        let tasks = "select name, away->>'did', due::text from to_dos where done_at is null and repeat_of is null
                     and name in ('Clear out the attic', 'Say hello to Luna') order by name";
        now = sqlx::query_as(tasks).fetch_all(&mut hub.home().await).await.unwrap();
        if now == wanted && asked.lock().iter().any(|request| request.contains("bonsai")) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert_eq!(now, wanted);
    let known: Vec<(String, Option<String>)> = sqlx::query_as("select thing, answer from judgments order by thing")
        .fetch_all(&mut hub.home().await)
        .await
        .unwrap();
    let answer = |thing: &str, answer: &str| (thing.to_owned(), Some(answer.to_owned()));
    // What is private is not in there, and nobody was asked about it together with the rest.
    assert_eq!(known, [answer("Clear out the attic", "waits"), answer("Say hello to Luna", "someone")]);
    is_in_activity(&hub, "Checked which tasks can wait while someone is away").await;
    let about = |word: &str| -> Vec<String> {
        let asked = asked.lock();
        asked.iter().filter(|one| one.contains("tasks in a household") && one.contains(word)).cloned().collect()
    };
    assert!(about("bonsai").iter().all(|request| !request.contains("Luna") && !request.contains("attic")));
    // The tasks have changed several times since, and one of the answers made no sense. Nobody is asked twice.
    act(&anna, screen, &Map::new(), "add", json!({ "name": "Clear out the attic", "due": on(6) })).await;
    tokio::time::sleep(std::time::Duration::from_secs(4)).await;
    assert_eq!(["bonsai", "Luna", "attic"].map(|word| about(word).len()), [1, 1, 1]);
}
