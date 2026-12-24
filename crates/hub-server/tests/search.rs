//! Finding everything, and only what one may see.

mod common;

use std::{io::Cursor, path::Path, time::Duration};

use common::{TestHub, family};
use data_encoding::BASE64;
use hub_client::{
    Session, Topic,
    protocol::{
        ChangeFile, Destination, File, NewAlbum, NewFolder, NewTag, RestorePointReason, Space,
        calendar::*,
        search::{Find, Finds, Found},
    },
};
use hub_home::PrivateHome;
use hub_index::{Key, OUTSIDE, Reader};
use jiff::civil::date;
use sqlx::Executor;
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
        about: vec![],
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
    session.upload(&path, Space::Private, parent, |_| ()).await.unwrap()
}

async fn private_home(hub: &TestHub, session: &Session) -> PrivateHome {
    hub.running.private_homes().open(session.me().await.unwrap().user_id).await.unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn everybody_finds_what_they_may_see() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let ours = emil.add_calendar(&calendar("Football", Audience::Family)).await.unwrap();
    let hers = anna.add_calendar(&calendar("Appointments", Audience::OnlyMe)).await.unwrap();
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
    let shared = anna.add_calendar(&calendar("Surprises", Audience::Family)).await.unwrap();
    let party = anna.add_event(&event(shared.id, "Party for Emil", "Cake from the bakery")).await.unwrap();
    soon(&emil, "bakery", &["Party for Emil"]).await;

    // She takes it back. From the moment on when that is done, nobody else finds it.
    let shared = anna.share_calendar(shared.id, Audience::OnlyMe).await.unwrap();
    assert_eq!(find(&emil, "bakery").await, Finds::default());
    soon(&anna, "bakery", &["Party for Emil"]).await;
    let shared = anna.share_calendar(shared.id, Audience::Family).await.unwrap();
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
    {
        let mut connection = private.home.connection().await.unwrap();
        let tables = "
            create table wine_cellars (id uuid primary key references entities on delete cascade, shelves integer);
            create table bottles (
                id uuid primary key default uuidv7(),
                cellar uuid not null references wine_cellars on delete cascade,
                name text not null,
                tasted date,
                notes text,
                price numeric,
                internal text
            );";
        (&mut *connection).execute(tables).await.unwrap();
        private.home.announce_new_tables(&mut connection).await.unwrap();
    }
    private.home.leave_out_of_search(&[("bottles", &["internal"])]).await.unwrap();
    let mut connection = private.home.connection().await.unwrap();
    let rows = "
        with cellar as (insert into entities (kind, name) values ('wine cellar', 'Under the stairs') returning id),
             more as (insert into wine_cellars (id, shelves) select id, 4 from cellar returning id)
        select id from more";
    let cellar: Uuid = sqlx::query_scalar(rows).fetch_one(&mut *connection).await.unwrap();
    let bottle = "insert into bottles (cellar, name, tasted, notes, price, internal)
                  values ($1, 'Barolo 2016', '2026-02-03', 'Goes well with mushrooms', 48.5, 'zebra')";
    sqlx::query(bottle).bind(cellar).execute(&mut *connection).await.unwrap();
    drop(connection);

    soon(&emil, "mushrooms", &["Barolo 2016"]).await;
    let found = find(&emil, "mushrooms").await.finds.remove(0);
    assert_eq!((found.kind.as_str(), found.within.as_str()), ("bottles", "Under the stairs, bottles"));
    assert!(found.text.contains("price: 48.5"), "{:?}", found.text);
    assert_eq!(titles(&emil, "zebra").await, [""; 0]);
    assert_eq!(find(&anna, "mushrooms").await, Finds::default());

    // Going back to an earlier time takes it out, and what was there then comes back.
    let point = private.restore_points.create("Before", RestorePointReason::Manual).await.unwrap();
    let mut connection = private.home.connection().await.unwrap();
    sqlx::query("update bottles set notes = 'Empty since the wedding'").execute(&mut *connection).await.unwrap();
    drop(connection);
    soon(&emil, "wedding", &["Barolo 2016"]).await;
    private.restore_points.restore(point.id).await.unwrap();
    soon(&emil, "mushrooms", &["Barolo 2016"]).await;
    soon(&emil, "wedding", &[]).await;
    hub.running.stop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn the_index_can_be_lost_and_is_made_again() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let ours = emil.add_calendar(&calendar("Football", Audience::Family)).await.unwrap();
    emil.add_event(&event(ours.id, "Training", "Bring the blue shirt")).await.unwrap();
    soon(&anna, "shirt", &["Training"]).await;
    let nobody = format!("index/{}", Uuid::now_v7().simple());
    let hub = hub
        .restart_after(|data| {
            std::fs::remove_dir_all(data.join("index")).unwrap();
            std::fs::create_dir_all(data.join(&nobody)).unwrap();
        })
        .await;
    soon(&anna, "shirt", &["Training"]).await;
    assert!(!hub.folder.path().join(nobody).exists(), "the shelf of an account that is gone is still there");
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
    let folder = NewFolder { space: Space::Private, parent: None, name: "Basement".into(), keep_out_of_photos: false };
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
    anna.change_file(folder.id, &to(Space::Household)).await.unwrap();
    soon_all(&emil, "boiler", &[caption, "Manual.html"]).await;
    assert!(find(&anna, "boiler").await.finds.iter().all(|found| !found.private));
    let rename = ChangeFile { name: Some("Cellar".into()), ..Default::default() };
    anna.change_file(folder.id, &rename).await.unwrap();
    soon_all(&emil, "cellar", &["Cellar", "Manual.html"]).await;
    assert_eq!(find(&emil, "basement").await, Finds::default());
    anna.change_file(folder.id, &to(Space::Private)).await.unwrap();
    assert_eq!(find(&emil, "boiler").await, Finds::default());
    soon_all(&anna, "boiler", &[caption, "Manual.html"]).await;
    anna.move_to_trash(folder.id).await.unwrap();
    assert_eq!(find(&anna, "boiler").await, Finds::default());
    hub.running.stop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn photos_are_found_by_what_people_say_about_them() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let device = tempfile::tempdir().unwrap();
    let photo = upload(&anna, device.path(), "IMG_4211.jpg", &jpeg(5), None).await;
    let album = |name: &str, space| NewAlbum { name: name.into(), space };
    let hers = anna.create_album(&album("Presents", Space::Private)).await.unwrap();
    anna.add_to_album(hers.id, photo.id).await.unwrap();
    let finds = soon_all(&anna, "presents", &["Photo", "Presents"]).await;
    assert_eq!((finds[0].within.as_str(), finds[1].kind.as_str()), ("Presents", "album"));

    // What an album is called that only she can see is nobody else's business.
    let share = Destination { space: Space::Household, parent: None };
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
    let tag = NewTag { person: person.id, home: None, name: String::new(), face: None };
    let tag = emil.add_tag(photo.id, &tag).await.unwrap();
    soon_all(&emil, "anna", &["Anna", "Photo"]).await;
    emil.remove_tag(photo.id, tag.id).await.unwrap();
    soon(&emil, "anna", &["Anna"]).await;

    let ours = emil.create_album(&album("Lofoten", Space::Household)).await.unwrap();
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
    let user = anna.me().await.unwrap().user_id;
    let is_from_outside = async |id: Uuid| {
        let key = Key::new("files", id);
        let things = hub.running.index().things(&Reader::who_lives_here(user), &[key]).await.unwrap();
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
    let to = Destination { space: Space::Household, parent: None };
    let copy = anna.copy_file(letter.id, to).await.unwrap();
    assert!(is_from_outside(copy.id).await);
    // Mails always are.
    let mail = b"From: school@example.com\r\nTo: anna@example.com\r\nSubject: Trip\r\n\r\nWe go by bus.\r\n";
    let mail = upload(&anna, device.path(), "Trip.eml", mail, None).await;
    assert!(is_from_outside(mail.id).await);
    hub.running.stop().await.unwrap();
}
