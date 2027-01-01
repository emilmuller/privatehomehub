//! Finding everything, and only what one may see.

mod common;

use std::{io::Cursor, path::Path, time::Duration};

use common::{TestHub, family, refusal};
use data_encoding::BASE64;
use hub_client::{
    Session, Topic,
    protocol::{
        Audience, ChangeFile, Destination, File, NewAlbum, NewFolder, NewTag, ProblemCode, RestorePointReason, Tagged,
        calendar::*,
        search::{Closest, EmbeddingModel, Find, Finds, Found, ModelServer, SearchModels, SearchStage},
        to_dos::NewTask,
    },
};
use hub_home::PrivateHome;
use hub_index::{Key, OUTSIDE, Reader};
use jiff::civil::{date, time};
use uuid::Uuid;

fn calendar(name: &str, audience: Audience) -> NewCalendar {
    let details = CalendarDetails {
        name: name.into(),
        description: String::new(),
        color: "#3F7AE0".into(),
        icon: None,
        people: vec![],
        content: CalendarContent::Events,
    };
    NewCalendar { audience, details }
}

fn event(calendar: Uuid, title: &str, notes: &str) -> EventDetails {
    EventDetails {
        calendar,
        title: title.into(),
        when: When::Days { first: date(2026, 5, 4), last: date(2026, 5, 4) },
        repeat: None,
        location: String::new(),
        notes: notes.into(),
        color: None,
        icon: None,
        busy: true,
        status: EventStatus::Confirmed,
        reminders: vec![],
        people: vec![],
        guests: None,
        meeting: None,
    }
}

async fn find(session: &Session, text: &str) -> Finds {
    session.find(&Find { text: text.into(), most: 10, ..Find::default() }).await.unwrap()
}

async fn titles(session: &Session, text: &str) -> Vec<String> {
    find(session, text).await.finds.into_iter().map(|found| found.title).collect()
}

/// For what the hub hears about a moment later.
async fn soon(session: &Session, text: &str, expected: &[&str]) {
    let mut last = Vec::new();
    for _ in 0..100 {
        last = titles(session, text).await;
        if last == expected {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("{text:?} finds {last:?} instead of {expected:?}");
}

/// Like [`soon`], in any order.
async fn soon_all(session: &Session, text: &str, expected: &[&str]) -> Vec<Found> {
    let mut finds = Vec::new();
    for _ in 0..100 {
        finds = find(session, text).await.finds;
        finds.sort_by(|a, b| a.title.cmp(&b.title));
        if finds.iter().map(|found| &found.title).eq(expected) {
            return finds;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("{text:?} finds {finds:#?} instead of {expected:?}");
}

fn jpeg(seed: u32) -> Vec<u8> {
    let picture = image::RgbImage::from_fn(160, 120, |x, y| {
        image::Rgb([(x * seed) as u8, (y * 7 % 256) as u8, (x * y / 50) as u8])
    });
    let mut jpeg = Cursor::new(Vec::new());
    picture.write_to(&mut jpeg, image::ImageFormat::Jpeg).unwrap();
    jpeg.into_inner()
}

async fn upload(session: &Session, folder: &Path, name: &str, content: &[u8], parent: Option<Uuid>) -> File {
    let path = folder.join(name);
    std::fs::write(&path, content).unwrap();
    session.upload(&path, Audience::Private, parent, |_| ()).await.unwrap()
}

async fn private_home(hub: &TestHub, session: &Session) -> PrivateHome {
    hub.running.private_homes().open(session.me().await.unwrap().user_id).await.unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn everybody_finds_what_they_may_see() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let ours = emil.add_calendar(&calendar("Football", Audience::Home)).await.unwrap();
    let hers = anna.add_calendar(&calendar("Appointments", Audience::Private)).await.unwrap();
    let training = emil.add_event(&event(ours.id, "Training with Oskar", "Bring the blue shirt")).await.unwrap();
    anna.add_event(&event(hers.id, "Therapist", "About the blue period")).await.unwrap();

    soon(&emil, "blue", &["Training with Oskar"]).await;
    let found = find(&emil, "blue").await;
    assert_eq!(found.total, 1);
    let training_found = &found.finds[0];
    assert_eq!((training_found.id, training_found.source.as_str()), (training.id, "home"));
    assert_eq!((training_found.kind.as_str(), training_found.within.as_str()), ("event", "Football"));
    assert!(training_found.text.contains("Bring the blue shirt"), "{:?}", training_found.text);
    assert!(!training_found.private);
    let (from, to) = training_found.marks[0];
    assert_eq!(&training_found.text[from as usize..to as usize], "blue");

    // The owner of the hub finds nothing of others, and nothing says that there is something.
    assert_eq!(find(&emil, "therapist").await, Finds::default());
    assert_eq!(find(&emil, "appointments").await, Finds::default());
    soon(&anna, "therapist", &["Therapist"]).await;
    let mut hers_and_ours = titles(&anna, "blue").await;
    hers_and_ours.sort();
    assert_eq!(hers_and_ours, ["Therapist", "Training with Oskar"]);
    assert!(find(&anna, "therapist").await.finds[0].private);

    // How good a hit is says nothing about what others have either.
    let alone = find(&emil, "blue").await.finds[0].score;
    for n in 0..20 {
        anna.add_event(&event(hers.id, &format!("Blue {n}"), "blue blue blue")).await.unwrap();
    }
    soon(&anna, "blue 19", &["Blue 19"]).await;
    assert_eq!(find(&emil, "blue").await.finds[0].score, alone);
    hub.running.stop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn what_moves_changes_or_goes_is_found_accordingly() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let shared = anna.add_calendar(&calendar("Surprises", Audience::Home)).await.unwrap();
    let party = anna.add_event(&event(shared.id, "Party for Emil", "Cake from the bakery")).await.unwrap();
    soon(&emil, "bakery", &["Party for Emil"]).await;

    // She takes it back. From the moment on when that is done, nobody else finds it.
    let shared = anna.share_calendar(shared.id, Audience::Private).await.unwrap();
    assert_eq!(find(&emil, "bakery").await, Finds::default());
    soon(&anna, "bakery", &["Party for Emil"]).await;
    let shared = anna.share_calendar(shared.id, Audience::Home).await.unwrap();
    soon(&emil, "bakery", &["Party for Emil"]).await;
    assert!(!find(&anna, "bakery").await.finds[0].private);

    // The calendar has another name, and its events are found with that one.
    let details = CalendarDetails { name: "Celebrations".into(), ..shared.details.clone() };
    anna.change_calendar(shared.id, &EditCalendar { version: shared.version, details }).await.unwrap();
    let mut expected = ["Celebrations", "Party for Emil"];
    expected.sort();
    for tries in 0.. {
        let mut found = titles(&emil, "celebrations").await;
        found.sort();
        if found == expected {
            break;
        }
        assert!(tries < 100, "{found:?}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(titles(&emil, "surprises").await, [""; 0]);

    let delete = DeleteEvent { scope: Scope::All, original: None, undo: None };
    anna.delete_event(party.id, &delete).await.unwrap();
    assert_eq!(find(&emil, "bakery").await, Finds::default());
    hub.running.stop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn tables_that_nobody_knew_of_are_found_too() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let private = private_home(&hub, &emil).await;
    let me = Some(emil.me().await.unwrap().user_id);
    let tables = "
        create table wine_cellars (id uuid primary key references entities on delete cascade, shelves integer);
        create table bottles (
            id uuid primary key default uuidv7(),
            cellar uuid not null references wine_cellars on delete cascade,
            name text not null,
            tasted date,
            notes text,
            price numeric
        );";
    hub.assists(me, tables).await;
    let rows = "
        with cellar as (insert into entities (kind, name) values ('wine cellar', 'Under the stairs') returning id),
             more as (insert into wine_cellars (id, shelves) select id, 4 from cellar returning id)
        insert into bottles (cellar, name, tasted, notes, price)
            select id, 'Barolo 2016', '2026-02-03', 'Goes well with mushrooms', 48.5 from more";
    hub.assists(me, rows).await;

    soon(&emil, "mushrooms", &["Barolo 2016"]).await;
    let found = find(&emil, "mushrooms").await.finds.remove(0);
    assert_eq!((found.kind.as_str(), found.within.as_str()), ("bottles", "Under the stairs, bottles"));
    assert!(found.text.contains("price: 48.5"), "{:?}", found.text);
    assert_eq!(find(&anna, "mushrooms").await, Finds::default());

    // Going back to an earlier time takes it out, and what was there then comes back.
    let point = private.restore_points.create("Before", RestorePointReason::Manual).await.unwrap();
    hub.assists(me, "update bottles set notes = 'Empty since the wedding'").await;
    soon(&emil, "wedding", &["Barolo 2016"]).await;
    private.restore_points.restore(point.id).await.unwrap();
    soon(&emil, "mushrooms", &["Barolo 2016"]).await;
    soon(&emil, "wedding", &[]).await;
    hub.running.stop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn what_the_database_says_is_read_like_words() {
    let hub = TestHub::start().await;
    let (emil, _) = family(&hub).await;
    let sundays = Repeat::Rule { rule: "FREQ=WEEKLY;BYDAY=SU".into() };
    let bins = NewTask {
        name: "Take out the bins".into(),
        due: Some(date(2027, 1, 3)),
        time: Some(time(18, 0, 0, 0)),
        repeat: Some(TaskRepeat { repeat: sundays.clone(), after_done: false }),
        ..NewTask::default()
    };
    emil.add_task(&bins).await.unwrap();
    let calendar = emil.add_calendar(&calendar("Sport", Audience::Private)).await.unwrap();
    emil.add_event(&EventDetails { repeat: Some(sundays), ..event(calendar.id, "Judo", "") }).await.unwrap();
    let me = Some(emil.me().await.unwrap().user_id);
    // The assistant has a way of its own to write it, and other words for programs.
    let tables = "
        create table plants (
            id uuid primary key default uuidv7(),
            name text not null,
            watering_plan text,
            place text check (place in ('living_room', 'garden')),
            network text,
            price numeric
        );
        insert into plants (name, watering_plan, place, network, price)
            values ('Monstera', 'RRULE:FREQ=WEEKLY;BYDAY=SU', 'living_room', 'guest_net', 120.0);";
    hub.assists(me, tables).await;

    let found = soon_all(&emil, "weekly", &["Judo", "Monstera", "Take out the bins"]).await;
    for (found, words) in found.iter().zip([
        ["repeats weekly: Every Sunday"].as_slice(),
        &["watering plan weekly: Every Sunday", "place: living room", "network: guest_net", "price: 120"],
        &["due: 2027-01-03", "time: 18:00", "repeats weekly: Every Sunday"],
    ]) {
        let lines: Vec<&str> = found.text.split(" · ").collect();
        assert!(words.iter().all(|line| lines.contains(line)), "{lines:?}");
        assert!(!found.text.contains("FREQ") && !found.text.contains("type"), "{lines:?}");
    }
    hub.running.stop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn other_words_for_the_same_are_no_news() {
    let hub = TestHub::start().await;
    let (emil, _) = family(&hub).await;
    let me = emil.me().await.unwrap();
    let index = hub.running.index();
    let id = emil.add_task(&NewTask { name: "Water the ferns".into(), ..NewTask::default() }).await.unwrap();
    soon(&emil, "ferns", &["Water the ferns"]).await;

    // An older hub has put it on the shelf.
    let reader = Reader::who_lives_here(me.user_id, me.person.id);
    let version = async || {
        let things = index.things(&reader, &[Key::new("home", id)]).await.unwrap();
        things[0].1.version
    };
    let before = version().await;
    let mut shelf = common::database(&hub, "wiki", me.user_id).await;
    for query in [
        "update search.things set version = $2 where source = 'home' and id = $1",
        "update search.pieces set content = 'list: OLD_TASKS' where source = 'home' and thing = $1 and $2 <> 0",
    ] {
        sqlx::query(query).bind(id).bind(before.cast_signed()).execute(&mut shelf).await.unwrap();
    }
    let mut news = index.news();
    let own = hub_index::Audience::Own(me.user_id);
    index.changed("home", own, [id]);
    index.catch_up(&[own], Duration::from_secs(10)).await;
    let words = "select content from search.pieces where source = 'home' and thing = $1";
    let words: String = sqlx::query_scalar(words).bind(id).fetch_one(&mut shelf).await.unwrap();
    assert_eq!(words, "list: Tasks", "in new words");
    assert_eq!(version().await, before, "the wiki does not take it for another one");

    // The next thing that anybody hears of is what somebody does.
    let mut home = hub.private(me.user_id).await;
    sqlx::query("update to_dos set notes = 'Not too much' where id = $1").bind(id).execute(&mut home).await.unwrap();
    let heard = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let news = news.recv().await.unwrap();
            if let Some(change) = news.changes.iter().find(|change| change.thing.key.id == id) {
                return change.thing.parts[0].text.clone();
            }
        }
    });
    assert_eq!(heard.await.unwrap(), "list: Tasks\nnotes: Not too much");
    assert_ne!(version().await, before);
    hub.running.stop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn nobody_finds_what_a_page_noted_for_itself() {
    let hub = TestHub::start().await;
    let (emil, _) = family(&hub).await;
    let private = private_home(&hub, &emil).await;
    let id = emil.add_task(&NewTask { name: "Water the ferns".into(), ..NewTask::default() }).await.unwrap();
    let mut connection = private.home.connection().await.unwrap();
    let query = "update to_dos set away = '{\"title\": \"Trip to Spain\"}', notes = 'Not too much' where id = $1";
    sqlx::query(query).bind(id).execute(&mut *connection).await.unwrap();
    drop(connection);
    soon(&emil, "not too much", &["Water the ferns"]).await;
    assert_eq!(titles(&emil, "Spain").await, [""; 0]);
    let found = find(&emil, "ferns").await.finds.remove(0);
    assert!(!found.text.contains("turns") && !found.text.contains("hand"), "{:?}", found.text);
    hub.running.stop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn files_and_what_is_in_them_are_found_too() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let device = tempfile::tempdir().unwrap();
    let picture = BASE64.encode(&jpeg(3));
    let manual = format!(
        "<h1>Heating</h1><p>Turn the radiator down in summer.</p>
         <img src='data:image/jpeg;base64,{picture}'><p>Figure 1: The pipes of the boiler</p>"
    );
    let folder =
        NewFolder { space: Audience::Private, parent: None, name: "Basement".into(), keep_out_of_photos: false };
    let folder = anna.create_folder(&folder).await.unwrap();
    let manual = upload(&anna, device.path(), "Manual.html", manual.as_bytes(), Some(folder.id)).await;

    soon(&anna, "radiator", &["Manual.html"]).await;
    let found = find(&anna, "radiator").await.finds.remove(0);
    assert_eq!((found.source.as_str(), found.kind.as_str(), found.id), ("files", "file", manual.id));
    assert_eq!((found.within.as_str(), found.private), ("Basement", true));
    assert!(found.text.contains("Turn the radiator down"), "{:?}", found.text);
    // The picture is a thing of its own, and so is what it belongs to.
    let caption = "Figure 1: The pipes of the boiler";
    let finds = soon_all(&anna, "boiler pipes", &[caption, "Manual.html"]).await;
    assert_eq!((finds[0].kind.as_str(), finds[0].within.as_str()), ("picture", "Manual.html, Heating"));
    assert_eq!(find(&anna, "boiler pipes").await.finds[0].title, caption);
    assert_eq!(find(&emil, "boiler").await, Finds::default());

    // It all moves with its folder, and is called after it.
    let to = |space| ChangeFile { move_to: Some(Destination { space, parent: None }), ..Default::default() };
    anna.change_file(folder.id, &to(Audience::Home)).await.unwrap();
    soon_all(&emil, "boiler", &[caption, "Manual.html"]).await;
    assert!(find(&anna, "boiler").await.finds.iter().all(|found| !found.private));
    let rename = ChangeFile { name: Some("Cellar".into()), ..Default::default() };
    anna.change_file(folder.id, &rename).await.unwrap();
    soon_all(&emil, "cellar", &["Cellar", "Manual.html"]).await;
    assert_eq!(find(&emil, "basement").await, Finds::default());
    anna.change_file(folder.id, &to(Audience::Private)).await.unwrap();
    assert_eq!(find(&emil, "boiler").await, Finds::default());
    soon_all(&anna, "boiler", &[caption, "Manual.html"]).await;
    anna.move_to_trash(folder.id).await.unwrap();
    assert_eq!(find(&anna, "boiler").await, Finds::default());
    hub.running.stop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn data_and_archives_are_found_by_what_they_are_about() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let device = tempfile::tempdir().unwrap();
    let survey = include_bytes!("../../hub-reader/tests/samples/survey.dta");
    upload(&anna, device.path(), "wave 3.dta", survey, None).await;
    // What it is, nobody has to say.
    upload(&anna, device.path(), "old", include_bytes!("../../hub-reader/tests/samples/backup.tar.gz"), None).await;
    upload(&anna, device.path(), "nothing.xyz", &[0, 159, 146, 150, 7, 1], None).await;

    soon(&anna, "respondent", &["wave 3.dta"]).await;
    let found = find(&anna, "respondent").await.finds.remove(0);
    assert!(found.text.contains("Sex of respondent"), "{:?}", found.text);
    soon(&anna, "notes.txt", &["old"]).await;
    soon(&anna, "nothing.xyz", &["nothing.xyz"]).await;
    assert_eq!(find(&emil, "respondent").await, Finds::default());
    hub.running.stop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn photos_are_found_by_what_people_say_about_them() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let device = tempfile::tempdir().unwrap();
    let photo = upload(&anna, device.path(), "IMG_4211.jpg", &jpeg(5), None).await;
    let album = |name: &str, space| NewAlbum { name: name.into(), space };
    let hers = anna.create_album(&album("Presents", Audience::Private)).await.unwrap();
    anna.add_to_album(hers.id, photo.id).await.unwrap();
    let finds = soon_all(&anna, "presents", &["Photo", "Presents"]).await;
    assert_eq!((finds[0].within.as_str(), finds[1].kind.as_str()), ("Presents", "album"));

    // What an album is called that only she can see is nobody else's business.
    let share = Destination { space: Audience::Home, parent: None };
    anna.change_file(photo.id, &ChangeFile { move_to: Some(share), ..Default::default() }).await.unwrap();
    soon(&anna, "presents", &["Presents"]).await;
    assert_eq!(find(&emil, "presents").await, Finds::default());

    emil.add_comment(Topic::File(photo.id), "What a splendid sunset").await.unwrap();
    // The name is only what the camera calls it.
    soon(&anna, "sunset", &["Photo"]).await;
    let found = find(&anna, "sunset").await.finds.remove(0);
    assert_eq!((found.kind.as_str(), found.part.as_deref()), ("photo", Some("Emil Müller")));
    assert_eq!(find(&anna, "4211").await, Finds::default());

    let person = anna.me().await.unwrap().person;
    let tag = NewTag::of(Tagged::Person(person.id));
    let tag = emil.add_tag(photo.id, &tag).await.unwrap();
    soon_all(&emil, "anna", &["Anna", "Photo"]).await;
    emil.remove_tag(photo.id, tag.id).await.unwrap();
    soon(&emil, "anna", &["Anna"]).await;

    let ours = emil.create_album(&album("Lofoten", Audience::Home)).await.unwrap();
    emil.add_to_album(ours.id, photo.id).await.unwrap();
    let finds = soon_all(&emil, "lofoten", &["Lofoten", "Photo"]).await;
    assert_eq!((finds[0].kind.as_str(), finds[1].within.as_str()), ("album", "Lofoten"));
    emil.rename_album(ours.id, "Vega").await.unwrap();
    soon_all(&anna, "vega", &["Photo", "Vega"]).await;
    emil.delete_album(ours.id).await.unwrap();
    assert_eq!(find(&anna, "vega").await, Finds::default());
    hub.running.stop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn what_others_wrote_says_so() {
    let hub = TestHub::start().await;
    let (_, anna) = family(&hub).await;
    let device = tempfile::tempdir().unwrap();
    let me = anna.me().await.unwrap();
    let is_from_outside = async |id: Uuid| {
        let key = Key::new("files", id);
        let things =
            hub.running.index().things(&Reader::who_lives_here(me.user_id, me.person.id), &[key]).await.unwrap();
        things[0].1.labels.iter().any(|label| label == OUTSIDE)
    };
    let picture = BASE64.encode(&jpeg(3));
    let page = format!("<h1>School</h1><img src='data:image/jpeg;base64,{picture}'><p>Figure 1: The way</p>");
    let letter = upload(&anna, device.path(), "Letter.html", page.as_bytes(), None).await;
    soon_all(&anna, "way", &["Figure 1: The way", "Letter.html"]).await;
    let way = anna.details(letter.id).await.unwrap().inside[0].id;
    let own = upload(&anna, device.path(), "The way.jpg", &jpeg(4), None).await;
    for id in [letter.id, way, own.id] {
        assert!(!is_from_outside(id).await);
    }

    // It becomes a letter from somebody, with all that is in it, and so do copies.
    anna.hand_in(&[letter.id]).await.unwrap();
    assert!(is_from_outside(letter.id).await && is_from_outside(way).await && !is_from_outside(own.id).await);
    let to = Destination { space: Audience::Home, parent: None };
    let copy = anna.copy_file(letter.id, to).await.unwrap();
    assert!(is_from_outside(copy.id).await);
    // Mails always are.
    let mail = b"From: school@example.com\r\nTo: anna@example.com\r\nSubject: Trip\r\n\r\nWe go by bus.\r\n";
    let mail = upload(&anna, device.path(), "Trip.eml", mail, None).await;
    assert!(is_from_outside(mail.id).await);
    hub.running.stop().await.unwrap();
}

/// A program at home that runs models, and knows only what it has to for this.
mod pretend {
    use axum::{
        Json, Router,
        http::{HeaderMap, StatusCode},
        routing::{get, post},
    };
    use serde_json::{Value, json};

    pub const KEY: &str = "very-secret";
    const WIDTH: usize = 1000;

    /// What the hub tries models with, and which of them belongs to this one.
    fn known(text: &str) -> Option<usize> {
        let pairs: Value = serde_json::from_str(include_str!("../../hub-search/src/pairs.json")).unwrap();
        pairs.as_array().unwrap().iter().position(|pair| pair["question"] == text || pair["text"] == text)
    }

    /// Everything about cats goes one way, and everything else another one each.
    fn meaning(text: &str) -> Vec<f32> {
        let letters = text.bytes().fold(7usize, |all, letter| (all * 31 + letter as usize) % 950);
        let is_about_cats = ["cat", "feline"].iter().any(|word| text.to_lowercase().contains(word));
        let place = known(text).unwrap_or(if is_about_cats { 30 } else { 40 + letters });
        (0..WIDTH).map(|n| if n == place { 1.0 } else { 0.001 }).collect()
    }

    fn is_allowed(headers: &HeaderMap) -> Result<(), (StatusCode, Json<Value>)> {
        let given = headers.get("authorization").and_then(|given| given.to_str().ok());
        let refusal = (StatusCode::UNAUTHORIZED, Json(json!({ "error": { "message": "wrong key" } })));
        if given == Some(&format!("Bearer {KEY}")) { Ok(()) } else { Err(refusal) }
    }

    async fn embeddings(
        headers: HeaderMap,
        Json(asked): Json<Value>,
    ) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
        is_allowed(&headers)?;
        let texts = asked["input"].as_array().unwrap().iter().enumerate();
        // One of the models was made for something else.
        let read =
            |text: &Value| if asked["model"] == "chatty" { vec![1.0; WIDTH] } else { meaning(text.as_str().unwrap()) };
        let data: Vec<Value> = texts.map(|(n, text)| json!({ "index": n, "embedding": read(text) })).collect();
        Ok(Json(json!({ "data": data })))
    }

    /// Likes what is best.
    async fn rerank(headers: HeaderMap, Json(asked): Json<Value>) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
        is_allowed(&headers)?;
        let wanted = known(asked["query"].as_str().unwrap());
        let score = |text: &str| match wanted {
            Some(pair) => known(text) == Some(pair),
            None => text.to_lowercase().contains("best"),
        };
        let texts = asked["documents"].as_array().unwrap().iter().enumerate();
        let mut results: Vec<Value> = texts
            .map(|(n, text)| json!({ "index": n, "relevance_score": if score(text.as_str().unwrap()) { 4.2 } else { -3.0 } }))
            .collect();
        results.reverse();
        Ok(Json(json!({ "results": results })))
    }

    /// Its address, and what ends it.
    pub async fn start() -> (String, tokio::task::JoinHandle<()>) {
        let models = Json(json!({ "data": [{ "id": "all-about-cats" }, { "id": "chatty" }, { "id": "best-first" }] }));
        let router = Router::new()
            .route("/v1/models", get(async move || models))
            .route("/v1/embeddings", post(embeddings))
            .route("/v1/rerank", post(rerank));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap().to_string();
        (address, tokio::spawn(async move { axum::serve(listener, router).await.unwrap() }))
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_owner_chooses_models_that_run_at_home() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let shared = emil.add_calendar(&calendar("Family", Audience::Home)).await.unwrap().id;
    for (title, notes) in
        [("Cat to the vet", ""), ("Swimming", "lesson one"), ("Swimming lesson", ""), ("Badminton", "")]
    {
        emil.add_event(&event(shared, title, notes)).await.unwrap();
    }
    soon(&anna, "vet", &["Cat to the vet"]).await;
    assert!(titles(&anna, "feline").await.is_empty());
    assert_eq!(emil.search_models().await.unwrap().stage, SearchStage::Off);
    let pages = Closest {
        text: "feline".into(),
        among: vec![vec!["Dogs".into()], vec!["Pets".into(), "cat".into()], vec!["Swimming".into()]],
    };
    assert!(anna.closest(&pages).await.unwrap().is_empty());
    assert_eq!(refusal(anna.search_models().await.unwrap_err()), ProblemCode::NotAllowed);

    // Only what runs at home, answers, takes the key and can do the job.
    let (address, program) = pretend::start().await;
    let server = |model: &str, key: Option<&str>| ModelServer {
        address: address.clone(),
        model: model.into(),
        key: key.map(Into::into),
        has_key: key.is_none(),
    };
    let embedding = |server| SearchModels { embedding: EmbeddingModel::Server(server), reranker: None };
    let refused = async |models: SearchModels| match emil.change_search_models(&models).await.unwrap_err() {
        hub_client::Error::Refused(problem) => problem.title,
        other => panic!("expected a refusal, got {other:?}"),
    };
    let elsewhere = ModelServer { address: "https://api.example.com/v1".into(), ..server("all-about-cats", None) };
    assert!(refused(embedding(elsewhere)).await.contains("home network"));
    let nobody = ModelServer { address: "127.0.0.1:9".into(), ..server("all-about-cats", None) };
    assert!(refused(embedding(nobody)).await.contains("Can't connect to http://127.0.0.1:9/v1"));
    assert!(refused(embedding(server("all-about-cats", Some("wrong")))).await.contains("API key"));
    assert!(refused(embedding(server("chatty", Some(pretend::KEY)))).await.contains("doesn't work for search"));
    let offers = emil.search_model_offers(&server("", Some(pretend::KEY))).await.unwrap();
    assert_eq!(offers, ["all-about-cats", "chatty", "best-first"]);

    let models = embedding(server("all-about-cats", Some(pretend::KEY)));
    let status = emil.change_search_models(&models).await.unwrap();
    let EmbeddingModel::Server(shown) = &status.models.embedding else { panic!("{status:?}") };
    assert_eq!((shown.key.as_ref(), shown.has_key), (None, true));
    soon(&anna, "feline", &["Cat to the vet"]).await;
    let ready = async |session: &Session| {
        for _ in 0..100 {
            if session.search_models().await.unwrap().stage == SearchStage::Ready {
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("{:?}", session.search_models().await);
    };
    ready(&emil).await;
    // An app can compare its own pages with what somebody types.
    let close = anna.closest(&pages).await.unwrap();
    assert!(close[1] > 0.5 && close[0] < 0.5 && close[2] < 0.5, "{close:?}");

    // The reranker likes what is best, and does not get to see what is not found.
    emil.add_event(&event(shared, "Water", "The best swimming lesson")).await.unwrap();
    soon(&anna, "best", &["Water"]).await;
    let before = titles(&anna, "swimming lesson").await;
    assert_eq!((before.len(), before[2].as_str()), (3, "Water"));
    let both = SearchModels { reranker: Some(server("best-first", None)), ..status.models.clone() };
    emil.change_search_models(&both).await.unwrap();
    let mut finds = Finds::default();
    for _ in 0..50 {
        finds = find(&anna, "swimming lesson").await;
        if finds.finds[0].title == "Water" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let order: Vec<&str> = finds.finds.iter().map(|found| found.title.as_str()).collect();
    assert_eq!(order, ["Water", &before[0], &before[1]]);
    // The pages fit together.
    let page = Find { text: "swimming lesson".into(), skip: 1, most: 1, ..Find::default() };
    let page = anna.find(&page).await.unwrap();
    assert_eq!((page.finds.len(), page.finds[0].title.as_str(), page.total), (1, before[0].as_str(), 3));

    // It is all still there after a restart, and nothing of the key is written down where somebody could read it.
    let settings = std::fs::read_to_string(hub.folder.path().join("secrets/search.json")).unwrap();
    assert!(settings.contains("best-first") && !settings.contains(pretend::KEY));
    let hub = hub.restart().await;
    ready(&emil).await;
    soon(&anna, "feline", &["Cat to the vet"]).await;

    // Without the program, words are still found, and the owner sees what is wrong.
    program.abort();
    let _ = program.await;
    for _ in 0..50 {
        if titles(&anna, "swimming lesson").await == before {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(titles(&anna, "swimming lesson").await, before);
    assert!(anna.closest(&pages).await.unwrap().is_empty());
    let status = emil.search_models().await.unwrap();
    assert!(status.problem.unwrap().contains("Can't connect"));
    assert!(status.reranker_problem.unwrap().contains("Can't connect"));

    // Off is off.
    let off = SearchModels { embedding: EmbeddingModel::Off, reranker: None };
    let status = emil.change_search_models(&off).await.unwrap();
    assert_eq!((status.stage, status.models), (SearchStage::Off, off));
    assert_eq!(titles(&anna, "vet").await, ["Cat to the vet"]);
    drop(hub);
}
