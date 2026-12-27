//! What one person changes shows up on everybody else's screen, and nowhere it does not belong.

mod common;

use std::time::Duration;

use common::{TestHub, family, hears};
use futures::StreamExt;
use hub_client::{
    Contact, Error, Loaded, Session,
    protocol::{
        Audience, Changed,
        apps::{Access, Allowed},
        calendar::AgendaRequest,
        contacts::Contact as Person,
    },
};
use jiff::{ToSpan, ZonedDateTime};
use sqlx::Executor;
use tokio::{runtime::Handle, task::block_in_place};
use uuid::Uuid;

#[tokio::test]
async fn everybody_hears_what_changes() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let mut annas = anna.changes();
    assert_eq!(annas.next().await, Some(Changed::EVERYTHING));

    emil.add_person("Leo").await.unwrap();
    assert!(hears(&mut annas, "people").await);

    // The AI makes a table of its own, and from then on that speaks for itself.
    let mut home = hub.home().await;
    let told = "create trigger hub_rows_added after insert on wishes referencing new table as new_rows
                for each statement execute function hub.tell_rows()";
    home.execute("create table wishes (wish text)").await.unwrap();
    home.execute(told).await.unwrap();
    home.execute("insert into wishes values ('a kite'), ('a dog')").await.unwrap();
    assert!(hears(&mut annas, "wishes").await);
    // A statement that changes nothing is no news. The next thing that she hears of is the one after it.
    home.execute("insert into wishes select 'a pony' where false").await.unwrap();
    home.execute("update entities set name = name").await.unwrap();
    emil.add_person("Kari").await.unwrap();
    let next = annas.next().await.unwrap();
    assert!(next.concerns(&["people"]) && !next.concerns(&["wishes"]), "{next:?}");
    drop(home);

    // Everything may be different after going back.
    let before = emil.create_restore_point("Before").await.unwrap();
    emil.go_back_to(before.id).await.unwrap();
    let everything = async { while annas.next().await != Some(Changed::EVERYTHING) {} };
    tokio::time::timeout(Duration::from_secs(5), everything).await.unwrap();
    tokio::time::sleep(Duration::from_secs(1)).await;
    emil.add_person("Grandma").await.unwrap();
    assert!(hears(&mut annas, "people").await);

    // Signing out ends it.
    let device = anna.devices().await.unwrap().into_iter().find(|device| device.current).unwrap();
    anna.sign_out_device(device.id).await.unwrap();
    let ends = async { while annas.next().await.is_some() {} };
    tokio::time::timeout(Duration::from_secs(5), ends).await.unwrap();
    hub.running.stop().await.unwrap();
}

#[tokio::test]
async fn private_things_stay_private() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let (mut emils, mut annas) = (emil.changes(), anna.changes());
    assert_eq!((emils.next().await, annas.next().await), (Some(Changed::EVERYTHING), Some(Changed::EVERYTHING)));

    let mine = hub.running.private_homes().open(emil.me().await.unwrap().user_id).await.unwrap();
    mine.home.ensure_person(uuid::Uuid::now_v7(), "A secret friend").await.unwrap();
    assert!(hears(&mut emils, "people").await);

    // What everybody may know comes later, so a leak would be heard first.
    emil.add_person("Leo").await.unwrap();
    let mut heard = 0;
    while let Ok(Some(changed)) = tokio::time::timeout(Duration::from_millis(500), annas.next()).await {
        heard += usize::from(changed.concerns(&["people"]));
    }
    assert_eq!(heard, 1);
    hub.running.stop().await.unwrap();
}

#[tokio::test]
async fn connected_apps_show_what_they_do() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let (mut emils, mut annas) = (emil.changes(), anna.changes());
    assert_eq!((emils.next().await, annas.next().await), (Some(Changed::EVERYTHING), Some(Changed::EVERYTHING)));

    let calendars = Allowed { areas: [("calendar".to_owned(), Access::Read)].into(), private: false };
    let tablet = emil.connect_app("Tablet", calendars.clone()).await.unwrap();
    assert!(hears(&mut emils, "apps").await);
    let feed = format!("http://{}/calendar.ics", hub.running.apps_address);
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let reply = http.get(feed).basic_auth(&tablet.username, Some(&tablet.password)).send().await.unwrap();
    assert!(reply.status().is_success());
    assert!(hears(&mut emils, "apps").await);
    emil.change_app(tablet.app.id, &Allowed { private: true, ..calendars }).await.unwrap();
    assert!(hears(&mut emils, "apps").await);
    emil.disconnect_app(tablet.app.id).await.unwrap();
    assert!(hears(&mut emils, "apps").await);

    while let Ok(Some(changed)) = tokio::time::timeout(Duration::from_millis(500), annas.next()).await {
        assert!(!changed.concerns(&["apps"]), "Anna heard of an app of Emil");
    }
    hub.running.stop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn what_somebody_looked_at_can_be_read_while_the_hub_is_off() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let folder = tempfile::tempdir().unwrap();
    let copies = |who: &str| folder.path().join(who);
    // Two months from now, on a day that every month has.
    let birthday = ZonedDateTime::now().date().first_of_month() + 2.months() + 8.days();
    let dentist = |name: &str, id: Uuid| Person {
        id,
        audience: Audience::Home,
        name: name.into(),
        about: "Dentist".into(),
        birthday: Some(birthday - 40.years()),
        ..Person::new()
    };
    let id = Uuid::now_v7();
    emil.save_contact(&dentist("Kari Berg", id)).await.unwrap();
    let month = AgendaRequest {
        from: birthday.first_of_month(),
        to: birthday.last_of_month().tomorrow().unwrap(),
        time_zone: "Europe/Oslo".into(),
        calendars: Vec::new(),
    };

    // He looks at some of it. What is only for him stays unreadable for everybody else who uses this computer.
    let app = emil.with_copies(copies("emil"));
    let mut changes = Box::pin(app.changes_and_silences());
    assert!(changes.next().await.unwrap().is_ok());
    let (me, contacts) = (app.me().await.unwrap(), app.contacts().await.unwrap());
    let agenda = app.agenda(&month).await.unwrap();
    app.copy_agenda().await.unwrap();
    assert!(!agenda.occurrences.is_empty() && contacts.contacts.len() == 1);
    let annas = anna.with_copies(copies("emil"));

    let mut then = None;
    let hub = hub
        .restart_after(|_| {
            block_in_place(|| {
                Handle::current().block_on(async {
                    while changes.next().await.unwrap().is_ok() {}
                    assert!(app.is_silent());
                    assert_eq!(app.contacts().await.unwrap().contacts, contacts.contacts);
                    // Any part of the coming year is there, also what he has never looked at.
                    // The weather may say only later that it doesn't know where the home is.
                    assert_eq!(app.agenda(&month).await.unwrap().occurrences, agenda.occurrences);
                    let day = AgendaRequest { from: birthday, to: birthday.tomorrow().unwrap(), ..month.clone() };
                    let day = app.agenda(&day).await.unwrap().occurrences;
                    assert!(day.iter().any(|one| one.title.contains("Kari")), "{day:?}");
                    let later = AgendaRequest { from: birthday + 3.years(), to: month.to + 3.years(), ..month.clone() };
                    assert!(matches!(app.agenda(&later).await, Err(Error::Unreachable)));
                    assert!(matches!(app.saved_places().await, Err(Error::Unreachable)), "he has never looked at this");
                    assert!(matches!(app.add_person("Leo").await, Err(Error::Unreachable)), "that is not for reading");
                    assert!(matches!(app.without_copies().contacts().await, Err(Error::Unreachable)));
                    assert!(matches!(annas.contacts().await, Err(Error::Unreachable)));

                    // The app starts again before the hub does.
                    assert!(Session::restore(emil.save()).await.is_err());
                    assert!(Session::restore_offline(emil.save(), copies("nobody")).is_none());
                    assert!(Session::restore_offline(emil.save().locked(), copies("emil")).is_none());
                    let again = Session::restore_offline(emil.save(), copies("emil")).unwrap();
                    assert_eq!(again.me().await.unwrap().person, me.person);
                    assert_eq!(again.contacts().await.unwrap().contacts, contacts.contacts);
                    assert!(again.copied_at().is_some() && again.hub().info().name == me.hub.name);
                    then = Some(again);
                });
            });
        })
        .await;

    // As soon as the hub is back, everything is as it is there.
    let again = then.unwrap();
    let mut changes = Box::pin(again.changes_and_silences());
    while changes.next().await.unwrap().is_err() {}
    assert!(!again.is_silent());
    emil.save_contact(&dentist("Kari Lund", id)).await.unwrap();
    assert_eq!(again.contacts().await.unwrap().contacts[0].name, "Kari Lund");
    drop((changes, again));
    hub.running.stop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn an_app_shows_what_is_on_the_hub_without_asking() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let news = emil.news();
    let mut contacts = Box::pin(news.contacts());
    assert_eq!(contacts.next().await, Some(Contact::There));
    let mut people = Box::pin(news.follow(&["people"], |session| async move { session.people().await }));
    let mut shown = Loaded::default();
    let mut shows = async |name: &str| {
        let seen = async {
            loop {
                shown.take(people.next().await.unwrap());
                if shown.ready().is_some_and(|people| people.iter().any(|one| one.person.name == name)) {
                    return;
                }
            }
        };
        tokio::time::timeout(Duration::from_secs(10), seen).await.unwrap_or_else(|_| panic!("{name} never showed up"));
    };
    anna.add_person("Leo").await.unwrap();
    shows("Leo").await;

    // Nobody hears from a hub that is off. When it is back, whatever was missed is there.
    let hub = hub
        .restart_after(|_| {
            let away = block_in_place(|| Handle::current().block_on(contacts.next()));
            assert!(matches!(away, Some(Contact::Away { last_heard: Some(_) })), "{away:?}");
        })
        .await;
    assert_eq!(contacts.next().await, Some(Contact::There));
    anna.add_person("Kari").await.unwrap();
    shows("Kari").await;

    let device = emil.devices().await.unwrap().into_iter().find(|device| device.current).unwrap();
    emil.sign_out_device(device.id).await.unwrap();
    assert_eq!(contacts.next().await, Some(Contact::SignedOut));
    hub.running.stop().await.unwrap();
}
