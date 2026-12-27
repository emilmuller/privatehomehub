//! Calendars in accounts at another service. The other service is a second hub, which a calendar program can use too.

mod common;

use std::time::Duration;

use common::{TestHub, family, owner};
use hub_client::{
    Error, Session,
    protocol::{
        Audience,
        accounts::{NewAccount, Part, Places, SignIn},
        apps::{Access, Allowed},
        calendar::*,
        search::Named,
    },
};
use jiff::civil::{Date, date};
use sqlx::Connection;
use uuid::Uuid;

const HOME: &str = "Europe/Copenhagen";

fn event(calendar: Uuid, title: &str, day: Date, rule: Option<&str>) -> EventDetails {
    EventDetails {
        calendar,
        title: title.into(),
        when: When::Times {
            start: day.at(16, 0, 0, 0),
            end: day.at(17, 0, 0, 0),
            time_zone: HOME.into(),
            end_time_zone: None,
        },
        repeat: rule.map(|rule| Repeat::Rule { rule: rule.into() }),
        location: String::new(),
        notes: String::new(),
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

/// What is on in May, as `Swimming 05-04T16`.
async fn may(session: &Session, calendar: Uuid) -> Vec<String> {
    let request = AgendaRequest {
        from: date(2027, 5, 1),
        to: date(2027, 6, 1),
        time_zone: HOME.into(),
        calendars: vec![calendar],
    };
    let found = session.agenda(&request).await.unwrap().occurrences;
    found.iter().map(|o| format!("{} {}", o.title, o.when.start().strftime("%m-%dT%H"))).collect()
}

/// Waits until a calendar says this.
async fn says(session: &Session, calendar: Uuid, expected: &[&str]) {
    let mut last = vec![];
    for _ in 0..200 {
        last = may(session, calendar).await;
        if last == expected {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("{last:?} instead of {expected:?}");
}

async fn find(session: &Session, calendar: Uuid, title: &str) -> Event {
    let found = session.search_events(title).await.unwrap();
    found.into_iter().find(|event| event.details.calendar == calendar).unwrap()
}

async fn rename(session: &Session, event: &Event, title: &str) {
    let details = EventDetails { title: title.into(), ..event.details.clone() };
    let edit = EditEvent {
        version: event.version,
        scope: Scope::All,
        original: None,
        undo: None,
        details,
        attachments: Default::default(),
    };
    session.change_event(event.id, &edit).await.unwrap();
}

fn problem(error: Error) -> String {
    match error {
        Error::Refused(problem) => problem.title,
        other => panic!("{other:?}"),
    }
}

/// A person's calendar at the other service, and what gets into it.
async fn service() -> (TestHub, Session, Uuid, NewAccount) {
    let hub = TestHub::start().await;
    let there = owner(&hub).await;
    let work = CalendarDetails {
        name: "Work".into(),
        description: String::new(),
        color: "#2F9E8F".into(),
        icon: None,
        people: vec![],
        content: CalendarContent::Events,
    };
    let work = there.add_calendar(&NewCalendar { audience: Audience::Private, details: work }).await.unwrap().id;
    let allowed = Allowed { areas: [("calendar".to_owned(), Access::Write)].into(), private: true };
    let key = there.connect_app("The other hub", allowed).await.unwrap();
    let account = NewAccount {
        service: "other".into(),
        username: key.username,
        password: key.password,
        parts: vec![Part::Calendars],
        places: Places { calendars: Some(format!("http://{}", hub.running.apps_address)), ..Places::default() },
    };
    (hub, there, work, account)
}

#[tokio::test]
async fn both_sides_stay_in_line() {
    let ((_service, there, work, account), hub) = tokio::join!(service(), TestHub::start());
    let (emil, anna) = family(&hub).await;
    there.add_event(&event(work, "Planning", date(2027, 5, 4), Some("FREQ=WEEKLY;COUNT=3"))).await.unwrap();
    there.add_event(&event(work, "Lunch", date(2027, 5, 6), None)).await.unwrap();

    // The wrong password is noticed right away.
    let wrong = NewAccount { password: "nonsense".into(), ..account.clone() };
    assert!(problem(emil.open_account(&wrong).await.unwrap_err()).contains("password"));
    assert!(emil.accounts().await.unwrap().is_empty());

    let connected = emil.open_account(&account).await.unwrap().account.id;
    let found = emil.calendars_in(connected).await.unwrap();
    let outside = found.calendars.iter().find(|calendar| calendar.name == "Work").unwrap();
    assert!(outside.can_write && outside.calendar.is_none());
    assert_eq!(outside.color, "#2F9E8F");
    let birthdays = found.calendars.iter().find(|calendar| calendar.name == "Birthdays").unwrap();
    assert!(!birthdays.can_write);
    let wanted = ConnectCalendars { audience: Audience::Private, addresses: vec![outside.address.clone()] };
    let [here] = &emil.connect_calendars(connected, &wanted).await.unwrap()[..] else { panic!() };
    assert_eq!(here.audience, Audience::Private);
    let here = here.id;
    says(&emil, here, &["Planning 05-04T16", "Lunch 05-06T16", "Planning 05-11T16", "Planning 05-18T16"]).await;
    assert!(emil.connect_calendars(connected, &wanted).await.unwrap().is_empty(), "it is here already");

    // From here to there: new, changed, a single occurrence, and gone.
    let party = emil.add_event(&event(here, "Party", date(2027, 5, 20), None)).await.unwrap();
    rename(&emil, &find(&emil, here, "Lunch").await, "Lunch with Ida").await;
    let planning = find(&emil, here, "Planning").await;
    let one = DeleteEvent { scope: Scope::This, original: Some(date(2027, 5, 11).at(16, 0, 0, 0)), undo: None };
    emil.delete_event(planning.id, &one).await.unwrap();
    let all = ["Planning 05-04T16", "Lunch with Ida 05-06T16", "Planning 05-18T16", "Party 05-20T16"];
    says(&there, work, &all).await;
    emil.delete_event(party.id, &DeleteEvent { scope: Scope::All, original: None, undo: None }).await.unwrap();
    says(&there, work, &all[..3]).await;

    // From there to here.
    let calendars = hub.running.calendars();
    rename(&there, &find(&there, work, "Lunch").await, "Lunch at the harbour").await;
    there
        .delete_event(
            find(&there, work, "Planning").await.id,
            &DeleteEvent { scope: Scope::All, original: None, undo: None },
        )
        .await
        .unwrap();
    calendars.look_at_connected();
    says(&emil, here, &["Lunch at the harbour 05-06T16"]).await;

    // Private until it is shared, and only the one whose account it is can share it.
    assert!(anna.calendars().await.unwrap().iter().all(|calendar| calendar.id != here));
    let shared = emil.share_calendar(here, Audience::Home).await.unwrap();
    assert_eq!((shared.id, shared.audience), (here, Audience::Home));
    says(&anna, here, &["Lunch at the harbour 05-06T16"]).await;
    assert!(anna.share_calendar(here, Audience::Private).await.is_err());
    anna.add_event(&event(here, "Anna was here", date(2027, 5, 21), None)).await.unwrap();
    says(&there, work, &["Lunch at the harbour 05-06T16", "Anna was here 05-21T16"]).await;
    assert!(anna.accounts().await.unwrap().is_empty());

    // Nothing at home can point somebody's account somewhere else, and the databases know no password.
    let stored: String = sqlx::query_scalar("select string_agg(c::text, '') from connected_calendars c")
        .fetch_one(&mut hub.home().await)
        .await
        .unwrap();
    assert!(!stored.contains(&account.password) && !stored.contains(&account.username), "{stored}");

    // Letting go takes nothing away there.
    emil.remove_account_elsewhere(connected).await.unwrap();
    assert!(emil.calendars().await.unwrap().iter().all(|calendar| calendar.id != here));
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(may(&there, work).await.len(), 2);
}

#[tokio::test]
async fn both_change_the_same_event_and_a_restart_in_between() {
    let ((service, there, work, account), hub) = tokio::join!(service(), TestHub::start());
    let emil = owner(&hub).await;
    there.add_event(&event(work, "Dinner", date(2027, 5, 4), None)).await.unwrap();
    let connected = emil.open_account(&account).await.unwrap().account.id;
    let found = emil.calendars_in(connected).await.unwrap();
    let address = found.calendars.iter().find(|calendar| calendar.name == "Work").unwrap().address.clone();
    let wanted = ConnectCalendars { audience: Audience::Home, addresses: vec![address] };
    let here = emil.connect_calendars(connected, &wanted).await.unwrap()[0].id;
    says(&emil, here, &["Dinner 05-04T16"]).await;

    // The place there and the title here, before either side has heard of the other.
    let dinner = find(&there, work, "Dinner").await;
    let details = EventDetails { location: "Harbour".into(), ..dinner.details.clone() };
    let edit = EditEvent {
        version: dinner.version,
        scope: Scope::All,
        original: None,
        undo: None,
        details,
        attachments: Default::default(),
    };
    there.change_event(dinner.id, &edit).await.unwrap();
    rename(&emil, &find(&emil, here, "Dinner").await, "Dinner with Ida").await;
    says(&there, work, &["Dinner with Ida 05-04T16"]).await;
    assert_eq!(find(&there, work, "Dinner").await.details.location, "Harbour");
    assert_eq!(find(&emil, here, "Dinner").await.details.location, "Harbour");

    // Whatever writes to the database is heard, such as the AI, and also what was written while the hub was off.
    let mut home = hub.home().await;
    let id = find(&emil, here, "Dinner").await.id;
    sqlx::query("update events set notes = 'Bring wine' where id = $1").bind(id).execute(&mut home).await.unwrap();
    home.close().await.unwrap();
    let hub = hub.restart().await;
    let dinner = async || find(&there, work, "Dinner").await.details.notes;
    for _ in 0..100 {
        if dinner().await == "Bring wine" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(dinner().await, "Bring wine");
    drop((service, hub));
}

#[tokio::test]
async fn says_how_to_get_in() {
    let hub = TestHub::start().await;
    let emil = owner(&hub).await;
    let found = emil.find_calendar(" mum@icloud.com ").await.unwrap();
    let FoundCalendar::Account { service, username } = found else { panic!() };
    assert_eq!((service.id.as_str(), username.as_str()), ("icloud", "mum@icloud.com"));
    assert!(matches!(service.sign_in, SignIn::Password { about: Some(_), .. }));
    assert!(problem(emil.find_calendar("dentist").await.unwrap_err()).contains("Paste a link"));
    // Nobody connects a calendar without an account.
    let content = CalendarContent::Connected { service: "iCloud".into(), can_write: true };
    let details = CalendarDetails {
        name: "Mine".into(),
        description: String::new(),
        color: "#2F9E8F".into(),
        icon: None,
        people: vec![],
        content,
    };
    assert!(emil.add_calendar(&NewCalendar { audience: Audience::Home, details }).await.is_err());
}

/// With a calendar server that other people made, such as Radicale:
/// `HOMEHUB_TEST_CALDAV="http://127.0.0.1:5232/ bob 123" cargo test -p hub-server --test elsewhere -- --ignored`
#[tokio::test]
#[ignore = "needs another calendar server"]
async fn a_server_that_others_made() {
    let service = std::env::var("HOMEHUB_TEST_CALDAV").unwrap();
    let [address, username, password] = service.split(' ').collect::<Vec<_>>()[..] else { panic!() };
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let collection = format!("{address}{username}/{}/", Uuid::now_v7());
    let ask = async |method: &str, path: &str, body: String| {
        let method = reqwest::Method::from_bytes(method.as_bytes()).unwrap();
        let request = http.request(method, format!("{collection}{path}")).basic_auth(username, Some(password));
        let reply = request.body(body).send().await.unwrap();
        assert!(reply.status().is_success(), "{}", reply.status());
        reply.text().await.unwrap()
    };
    let make = r#"<mkcalendar xmlns="urn:ietf:params:xml:ns:caldav" xmlns:d="DAV:"><d:set><d:prop>
        <d:displayname>Choir</d:displayname></d:prop></d:set></mkcalendar>"#;
    ask("MKCALENDAR", "", make.into()).await;
    let file = |uid: &str, lines: &str| {
        format!(
            "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Test//EN\r\nBEGIN:VEVENT\r\nUID:{uid}\r\n\
             DTSTAMP:20270101T000000Z\r\n{lines}\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n"
        )
    };
    let rehearsal = "SUMMARY:Rehearsal\r\nDTSTART;TZID=Europe/Copenhagen:20270504T160000\r\nDTEND;TZID=Europe/Copenhagen:20270504T170000\r\nRRULE:FREQ=WEEKLY;COUNT=3\r\n\
        ATTACH;FILENAME=Songs.pdf;FMTTYPE=application/pdf:https://drive.example/songs\r\n\
        ORGANIZER:mailto:ida@example.com\r\nATTENDEE;PARTSTAT=ACCEPTED:mailto:bo@example.com\r\nX-SEAT:12";
    ask("PUT", "a.ics", file("a", rehearsal)).await;
    ask("PUT", "b.ics", file("b", "SUMMARY:Concert\r\nDTSTART;TZID=Europe/Copenhagen:20270506T160000\r\nDTEND;TZID=Europe/Copenhagen:20270506T170000")).await;

    let hub = TestHub::start().await;
    let emil = owner(&hub).await;
    let account = NewAccount {
        service: "other".into(),
        username: username.into(),
        password: password.into(),
        parts: vec![Part::Calendars],
        places: Places { calendars: Some(address.into()), ..Places::default() },
    };
    let connected = emil.open_account(&account).await.unwrap().account.id;
    let found = emil.calendars_in(connected).await.unwrap();
    let there = found.calendars.iter().find(|calendar| calendar.address == collection).unwrap();
    let wanted = ConnectCalendars { audience: Audience::Private, addresses: vec![there.address.clone()] };
    let here = emil.connect_calendars(connected, &wanted).await.unwrap()[0].id;
    says(&emil, here, &["Rehearsal 05-04T16", "Concert 05-06T16", "Rehearsal 05-11T16", "Rehearsal 05-18T16"]).await;

    // What is attached there is attached here.
    let rehearsal = find(&emil, here, "Rehearsal").await;
    let attached = async |event: Uuid| {
        let there = emil.attachments(&Named::thing(event)).await.unwrap().attachments;
        there.iter().map(|one| one.what.name().to_owned()).collect::<Vec<_>>()
    };
    assert_eq!(attached(rehearsal.id).await, ["Songs.pdf"]);

    // The invitation survives a change of one occurrence.
    let original = date(2027, 5, 11).at(16, 0, 0, 0);
    let mut details = event(here, "Rehearsal in the church", date(2027, 5, 11), None);
    details.repeat = rehearsal.details.repeat.clone();
    let edit = EditEvent {
        version: rehearsal.version,
        scope: Scope::This,
        original: Some(original),
        undo: None,
        details,
        attachments: Default::default(),
    };
    emil.change_event(rehearsal.id, &edit).await.unwrap();
    let text = async || ask("GET", "a.ics", String::new()).await.replace("\r\n ", "");
    for _ in 0..100 {
        if text().await.contains("church") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let after = text().await;
    assert_eq!((after.matches("bo@example.com").count(), after.matches("X-SEAT:12").count()), (2, 2), "{after}");
    assert_eq!(after.matches("drive.example/songs").count(), 2, "{after}");
    assert_eq!(attached(find(&emil, here, "church").await.id).await, ["Songs.pdf"]);

    // Only what is new is asked for, and what is gone there goes here.
    ask("DELETE", "b.ics", String::new()).await;
    ask("PUT", "c.ics", file("c", "SUMMARY:Party\r\nDTSTART;TZID=Europe/Copenhagen:20270520T160000\r\nDTEND;TZID=Europe/Copenhagen:20270520T170000")).await;
    hub.running.calendars().look_at_connected();
    says(
        &emil,
        here,
        &["Rehearsal 05-04T16", "Rehearsal in the church 05-11T16", "Rehearsal 05-18T16", "Party 05-20T16"],
    )
    .await;
    emil.add_event(&event(here, "New", date(2027, 5, 21), None)).await.unwrap();
    for _ in 0..100 {
        if ask("GET", "", String::new()).await.contains("SUMMARY:New") {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("it never got there");
}
