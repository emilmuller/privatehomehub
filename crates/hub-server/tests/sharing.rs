//! What one home lets another see and do, whatever kind of thing it is.

mod common;

use common::friends::{Friends, friends, until};
use hub_client::{
    Session,
    protocol::{
        calendar::*,
        homes::{Access, OtherHome, Received},
    },
};
use jiff::civil::{Date, date};
use uuid::Uuid;

const HOME: &str = "Europe/Copenhagen";

async fn add_calendar(session: &Session, name: &str, audience: Audience) -> Calendar {
    fill_calendar(session, name, audience, CalendarContent::Events).await
}

async fn fill_calendar(session: &Session, name: &str, audience: Audience, content: CalendarContent) -> Calendar {
    let details = CalendarDetails {
        name: name.into(),
        description: "Everything about football".into(),
        color: "#3F7AE0".into(),
        icon: None,
        people: vec![],
        content,
    };
    session.add_calendar(&NewCalendar { audience, details }).await.unwrap()
}

fn event(calendar: Uuid, title: &str, day: Date) -> EventDetails {
    EventDetails {
        calendar,
        title: title.into(),
        when: When::Times {
            start: day.at(17, 0, 0, 0),
            end: day.at(18, 0, 0, 0),
            time_zone: HOME.into(),
            end_time_zone: None,
        },
        repeat: None,
        location: "Harbour Park".into(),
        notes: "Bring the blue shirts".into(),
        color: None,
        icon: None,
        busy: true,
        status: EventStatus::Confirmed,
        reminders: vec![45],
        people: vec![],
        about: vec![],
        meeting: None,
    }
}

async fn month(session: &Session, calendar: Uuid) -> Vec<Occurrence> {
    let request = AgendaRequest {
        from: date(2027, 5, 1),
        to: date(2027, 6, 1),
        time_zone: HOME.into(),
        calendars: vec![calendar],
    };
    session.agenda(&request).await.unwrap().occurrences
}

fn titles(found: &[Occurrence]) -> Vec<&str> {
    found.iter().map(|found| found.title.as_str()).collect()
}

/// Waits until a calendar has exactly these events in May 2027.
async fn has(session: &Session, calendar: Uuid, wanted: &[&str]) -> Vec<Occurrence> {
    until(&format!("{wanted:?}"), || async {
        let found = month(session, calendar).await;
        (titles(&found) == wanted).then_some(found)
    })
    .await
}

async fn there(session: &Session) -> OtherHome {
    session.homes().await.unwrap().homes.remove(0)
}

async fn gets(session: &Session, name: &str) -> Received {
    until(name, || async { there(session).await.received.into_iter().find(|got| got.name == name) }).await
}

async fn sees_calendar(session: &Session, name: &str) -> Calendar {
    until(name, || async {
        let calendars = session.calendars().await.unwrap();
        calendars.into_iter().find(|calendar| calendar.details.name == name)
    })
    .await
}

async fn change(session: &Session, id: Uuid, change: impl FnOnce(&mut EventDetails)) -> Event {
    let event = session.event(id).await.unwrap();
    let mut details = event.details;
    change(&mut details);
    let edit = EditEvent { version: event.version, scope: Scope::All, original: None, undo: None, details };
    session.change_event(id, &edit).await.unwrap()
}

#[tokio::test]
async fn a_calendar_of_one_home_is_live_in_another() {
    let friends = friends().await;
    let Friends { emil, anna, kari, kari_home, .. } = &friends;
    let football = add_calendar(emil, "Football", Audience::Family).await;
    let item = football.id.to_string();
    emil.add_event(&event(football.id, "Training", date(2027, 5, 4))).await.unwrap();

    // Nobody shares anything by connecting.
    let sharing = emil.sharing("calendars", &item).await.unwrap();
    assert_eq!((sharing.name.as_str(), sharing.ways.len(), sharing.with.len()), ("Football", 3, 0));
    assert!(there(kari).await.received.is_empty());

    emil.share_with_home("calendars", &item, *kari_home, Access::Read).await.unwrap();
    let got = gets(kari, "Football").await;
    assert_eq!((got.area.as_str(), got.access), ("calendars", Access::Read));
    let theirs = sees_calendar(kari, "Football").await;
    assert_eq!((theirs.id, theirs.audience), (got.id, Audience::Family));
    assert!(!theirs.details.content.can_change());
    let seen = has(kari, theirs.id, &["Training"]).await;
    let training = kari.event(seen[0].event.unwrap()).await.unwrap().details;
    assert_eq!((training.location.as_str(), training.notes.as_str()), ("Harbour Park", "Bring the blue shirts"));
    assert!(training.reminders.is_empty(), "when Emil wants to be reminded is nothing for Kari");
    assert!(kari.add_event(&event(theirs.id, "Party", date(2027, 5, 5))).await.is_err());

    // Changes arrive by themselves.
    let game = anna.add_event(&event(football.id, "Game", date(2027, 5, 9))).await.unwrap();
    has(kari, theirs.id, &["Training", "Game"]).await;
    change(anna, game.id, |game| game.title = "Final".into()).await;
    has(kari, theirs.id, &["Training", "Final"]).await;

    // Now Kari can change things too, and both sides have what the other one does.
    anna.share_with_home("calendars", &item, *kari_home, Access::Edit).await.unwrap();
    until("the right to edit", || async {
        sees_calendar(kari, "Football").await.details.content.can_change().then_some(())
    })
    .await;
    let seen = has(kari, theirs.id, &["Training", "Final"]).await;
    change(kari, seen[0].event.unwrap(), |event| {
        event.title = "Long training".into();
        event.reminders = vec![10];
    })
    .await;
    let ours = has(emil, football.id, &["Long training", "Final"]).await;
    assert_eq!(ours[0].reminders, [45], "everybody keeps their own reminders");
    kari.add_event(&event(theirs.id, "Barbecue", date(2027, 5, 20))).await.unwrap();
    let ours = has(anna, football.id, &["Long training", "Final", "Barbecue"]).await;
    assert!(ours[2].reminders.is_empty());
    assert_eq!(emil.event(ours[2].event.unwrap()).await.unwrap().created_by, None);
    change(anna, ours[2].event.unwrap(), |event| event.location = "At Kari's place".into()).await;
    until("the new place", || async {
        let seen = month(kari, theirs.id).await;
        seen.iter().any(|seen| seen.location == "At Kari's place").then_some(())
    })
    .await;
    assert_eq!(month(kari, theirs.id).await[0].reminders, [10]);

    // From here on they only see when somebody is busy.
    emil.share_with_home("calendars", &item, *kari_home, Access::Busy).await.unwrap();
    let seen = has(kari, theirs.id, &["Busy", "Busy", "Busy"]).await;
    for seen in seen {
        let event = kari.event(seen.event.unwrap()).await.unwrap().details;
        assert!(event.location.is_empty() && event.notes.is_empty());
    }
    assert!(kari.search_events("training").await.unwrap().is_empty(), "nothing of before is left");

    // What it is called follows, as long as nobody there calls it something else.
    let mut details = football.details.clone();
    details.name = "Football 2027".into();
    let version = emil.calendars().await.unwrap().iter().find(|found| found.id == football.id).unwrap().version;
    emil.change_calendar(football.id, &EditCalendar { version, details }).await.unwrap();
    let renamed = sees_calendar(kari, "Football 2027").await;
    assert_eq!(renamed.id, theirs.id);

    // Kari does not want to see it, and later does.
    kari.delete_calendar(theirs.id).await.unwrap();
    assert!(gets(kari, "Football 2027").await.is_hidden);
    kari.hide_received(theirs.id, false).await.unwrap();
    has(kari, sees_calendar(kari, "Football 2027").await.id, &["Busy", "Busy", "Busy"]).await;

    // What is only for Emil now is not for anybody else, also not for another home.
    let ours = there(anna).await.shares;
    assert!(ours.iter().any(|share| share.label == "Football 2027" && share.access == Access::Busy && share.is_mine));
    anna.unshare_with_home("calendars", &item, *kari_home).await.unwrap();
    until("the end of it", || async {
        let gone = kari.calendars().await.unwrap().iter().all(|calendar| calendar.id != theirs.id);
        (gone && there(kari).await.received.is_empty()).then_some(())
    })
    .await;
}

#[tokio::test]
async fn only_what_somebody_sees_can_be_shared() {
    let friends = friends().await;
    let Friends { emil, anna, kari, kari_home, our_home, .. } = &friends;
    let secret = add_calendar(anna, "Surprises", Audience::OnlyMe).await;
    let item = secret.id.to_string();
    anna.add_event(&event(secret.id, "Balloons", date(2027, 5, 7))).await.unwrap();
    assert!(emil.sharing("calendars", &item).await.is_err());
    assert!(emil.share_with_home("calendars", &item, *kari_home, Access::Read).await.is_err());
    anna.share_with_home("calendars", &item, *kari_home, Access::Read).await.unwrap();
    let theirs = sees_calendar(kari, "Surprises").await;
    has(kari, theirs.id, &["Balloons"]).await;
    // That she does is nobody else's business at home.
    assert!(there(emil).await.shares.iter().all(|share| share.label != "Surprises"));
    assert!(there(anna).await.shares.iter().any(|share| share.label == "Surprises"));

    // It stays Anna's. Kari cannot give it to anybody, not even back.
    let refused = kari.share_with_home("calendars", &theirs.id.to_string(), *our_home, Access::Read).await;
    assert!(refused.is_err());

    // Emil shared something of the family that Anna then keeps to herself. He cannot see it any more, so neither can
    // Kari.
    let plans = add_calendar(anna, "Plans", Audience::Family).await;
    anna.add_event(&event(plans.id, "Paris", date(2027, 5, 8))).await.unwrap();
    emil.share_with_home("calendars", &plans.id.to_string(), *kari_home, Access::Read).await.unwrap();
    has(kari, sees_calendar(kari, "Plans").await.id, &["Paris"]).await;
    anna.share_calendar(plans.id, Audience::OnlyMe).await.unwrap();
    until("the end of the plans", || async {
        let calendars = kari.calendars().await.unwrap();
        calendars.iter().all(|calendar| calendar.details.name != "Plans").then_some(())
    })
    .await;

    // What another home shares goes when the connection ends.
    emil.end_home(*kari_home).await.unwrap();
    until("the end of everything", || async {
        let calendars = kari.calendars().await.unwrap();
        calendars.iter().all(|calendar| calendar.id != theirs.id).then_some(())
    })
    .await;
}

#[tokio::test]
async fn calendars_that_fill_themselves_can_be_shared_too() {
    let friends = friends().await;
    let Friends { emil, kari, kari_home, .. } = &friends;
    let content = CalendarContent::Holidays { country: Some("DK".into()), region: None, kind: None };
    let holidays = fill_calendar(emil, "Danish holidays", Audience::Family, content).await;
    let football = add_calendar(emil, "Football", Audience::Family).await;
    emil.add_event(&event(football.id, "Training", date(2027, 5, 4))).await.unwrap();
    let content = CalendarContent::Combined { calendars: vec![football.id, holidays.id] };
    let both = fill_calendar(emil, "Both", Audience::Family, content).await;

    let ways = async |id: Uuid| emil.sharing("calendars", &id.to_string()).await.unwrap().ways;
    assert_eq!(ways(holidays.id).await, [Access::Read]);
    assert_eq!(ways(both.id).await, [Access::Busy, Access::Read]);
    emil.share_with_home("calendars", &both.id.to_string(), *kari_home, Access::Read).await.unwrap();
    let theirs = sees_calendar(kari, "Both").await;
    let seen = until("both", || async {
        let seen = month(kari, theirs.id).await;
        (seen.len() > 1).then_some(seen)
    })
    .await;
    assert!(titles(&seen).contains(&"Training"), "{:?}", titles(&seen));
}
