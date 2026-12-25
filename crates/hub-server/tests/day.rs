//! The day at a glance, for two people who share a home but not everything.

mod common;

use std::{convert::Infallible, sync::Arc, time::Duration};

use axum::{
    Json, Router,
    extract::State,
    response::sse::{Event as Said, Sse},
    routing::post,
};
use common::{TestHub, family};
use hub_client::{
    Error, Session,
    protocol::{
        Audience,
        ai::{AiModel, AiProtocol, AiProvider, AiSettings},
        calendar::*,
        customize::{Customize, PINNED},
        day::Day,
        notices::{Does, Notice, PressNotice, TakeBack, WantNotices},
        screens::{Doing, Touch},
    },
};
use jiff::{ToSpan, ZonedDateTime, civil::Date};
use serde_json::{Map, Value, json};
use tokio::sync::Mutex;
use uuid::Uuid;

async fn calendar(session: &Session, name: &str) -> Uuid {
    let calendars = session.calendars().await.unwrap();
    calendars.into_iter().find(|calendar| calendar.details.name == name).expect(name).id
}

/// Tomorrow, so that nothing here depends on what time it is.
fn tomorrow() -> Date {
    ZonedDateTime::now().date().saturating_add(1.day())
}

async fn plan(session: &Session, calendar: Uuid, title: &str, hours: (i8, i8), people: &[(Uuid, Reply)]) -> Event {
    let day = tomorrow();
    let details = EventDetails {
        calendar,
        title: title.into(),
        when: When::Times {
            start: day.at(hours.0, 0, 0, 0),
            end: day.at(hours.1, 0, 0, 0),
            time_zone: hub_client::time_zone(),
            end_time_zone: None,
        },
        repeat: None,
        location: String::new(),
        notes: String::new(),
        color: None,
        icon: None,
        busy: true,
        status: EventStatus::Confirmed,
        reminders: vec![],
        people: people.iter().map(|(person, reply)| Participant { person: *person, reply: *reply }).collect(),
        about: vec![],
        meeting: None,
    };
    session.add_event(&details).await.unwrap()
}

async fn day(session: &Session) -> Day {
    session.day(true).await.unwrap()
}

fn find<'a>(day: &'a Day, kind: &str) -> Option<&'a Notice> {
    day.notices.iter().find(|notice| notice.kind.ends_with(kind))
}

fn touch(notice: &Notice, label: &str) -> PressNotice {
    let press = notice.presses.iter().find(|press| press.label == label).expect(label);
    let Does::Touch(with) = &press.does else { panic!("{press:?}") };
    PressNotice { id: notice.id.clone(), with: Some(with.clone()) }
}

#[tokio::test(flavor = "multi_thread")]
async fn each_day_is_put_together_from_what_its_person_can_see() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let (me, she) = (emil.me().await.unwrap().person.id, anna.me().await.unwrap().person.id);
    let leo = emil.add_person("Leo").await.unwrap().id;
    emil.look_after(leo, vec![me, she]).await.unwrap();
    let family = calendar(&emil, "Family").await;

    // A calendar called after somebody is about them, without anybody saying so.
    let work = CalendarDetails {
        name: "Anna's work".into(),
        description: String::new(),
        color: "#12A383".into(),
        icon: None,
        people: vec![],
        content: CalendarContent::Events,
    };
    let work = anna.add_calendar(&NewCalendar { audience: Audience::Home, details: work }).await.unwrap();
    assert_eq!(work.details.people, [she]);

    // Both are busy when Leo has to be at the dentist. Emil's reason is his own.
    plan(&anna, work.id, "Quarterly review", (13, 16), &[]).await;
    plan(&emil, calendar(&emil, "Personal").await, "Surprise for Anna", (13, 15), &[]).await;
    let dentist = plan(&emil, family, "Dentist with Leo", (14, 15), &[(leo, Reply::Yes)]).await;

    let (his, hers) = tokio::join!(day(&emil), day(&anna));
    let clash = find(&his, "nobody-free").expect("both are busy");
    assert_eq!(clash.text, "Dentist tomorrow. You have a private event, and Anna has Quarterly review.");
    assert!(find(&hers, "nobody-free").is_none(), "as far as Anna knows, Emil is free");
    assert!(!his.brief.text().contains("Surprise"), "Home shows it to whoever is in the room: {}", his.brief.text());
    let open = find(&hers, "who-goes").expect("nobody has said that they take Leo");
    let all = serde_json::to_string(&hers).unwrap();
    assert!(!all.contains("Surprise"), "nobody hears of someone else's private plans: {all}");

    // Anna cannot either, so she can ask Emil. She takes him herself with one press, and Emil has nothing left to worry
    // about.
    assert_eq!(open.presses[0].label, "Ask Emil");
    let done = anna.press_notice(&touch(open, "I'll go")).await.unwrap();
    assert!(find(&day(&emil).await, "nobody-free").is_none());
    let event = emil.event(dentist.id).await.unwrap();
    assert_eq!(event.details.people.len(), 2);
    assert!(event.details.people.contains(&Participant { person: she, reply: Reply::Yes }));
    // Now she has two things at once herself.
    let twice = day(&anna).await;
    assert!(find(&twice, "two-at-once").is_some(), "{twice:#?}");
    // What is not offered cannot be pressed.
    let made_up = PressNotice { id: open.id.clone(), with: Some(json!({ "do": "join", "event": dentist.id })) };
    assert!(matches!(anna.press_notice(&made_up).await, Err(Error::Refused(_))));
    anna.take_back_press(&TakeBack { id: open.id.clone(), with: done.back.unwrap() }).await.unwrap();
    assert!(find(&day(&emil).await, "nobody-free").is_some());

    // What somebody waves off is gone for them only, until they want it back.
    let (id, kind) = (clash.id.clone(), clash.kind.clone());
    emil.wave_off_notice(&id).await.unwrap();
    assert!(find(&day(&emil).await, "nobody-free").is_none());
    emil.bring_back_notice(&id).await.unwrap();
    assert!(find(&day(&emil).await, "nobody-free").is_some());
    let never = WantNotices { kind, wanted: false, because: Some(clash.title.clone()) };
    emil.want_notices(&never).await.unwrap();
    assert!(find(&day(&emil).await, "nobody-free").is_none());
    let kinds = emil.notice_kinds().await.unwrap();
    assert_eq!((kinds.len(), kinds[0].wanted, kinds[0].example.as_str()), (1, false, clash.title.as_str()));
    emil.want_notices(&WantNotices { wanted: true, ..never }).await.unwrap();
    assert!(find(&day(&emil).await, "nobody-free").is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn invitations_and_chores_take_one_press() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let (me, she) = (emil.me().await.unwrap().person.id, anna.me().await.unwrap().person.id);
    let family = calendar(&emil, "Family").await;
    let dinner = plan(&emil, family, "Dinner", (18, 20), &[(me, Reply::Yes), (she, Reply::Waiting)]).await;
    let asked = day(&anna).await;
    let invitation = find(&asked, "invitation").expect("Emil asks Anna");
    assert_eq!(invitation.title, "Dinner?");
    assert!(find(&day(&emil).await, "invitation").is_none());
    anna.press_notice(&touch(invitation, "No")).await.unwrap();
    let event = emil.event(dinner.id).await.unwrap();
    assert!(event.details.people.contains(&Participant { person: she, reply: Reply::No }));
    assert!(find(&day(&anna).await, "invitation").is_none());

    // A chore that was for yesterday, and nobody has taken it on.
    let screens = emil.screens().await.unwrap();
    let chores = screens.iter().find(|screen| screen.name == "Chores").unwrap().id;
    let act = async |action: &str, values: Value| {
        let doing = Doing { action: action.into(), with: Map::new(), values: serde_json::from_value(values).unwrap() };
        emil.screen(chores, &Touch { act: Some(doing), ..Touch::default() }).await.unwrap()
    };
    let look = serde_json::to_value(act("add", json!({ "name": "Take out the bins" })).await).unwrap();
    let id = look.pointer("/parts/1/items/0/check/run/with/id").cloned().expect("it is on the list");
    let yesterday = ZonedDateTime::now().date().saturating_sub(1.day()).to_string();
    act("change", json!({ "id": id, "name": "Take out the bins", "due": yesterday })).await;
    let late = day(&anna).await;
    let bins = find(&late, "late").expect("it is late");
    assert_eq!((bins.title.as_str(), bins.text.as_str()), ("Take out the bins", "Was due yesterday"));
    let taken = anna.press_notice(&touch(bins, "I'll do it")).await.unwrap();
    assert!(find(&day(&emil).await, "late").is_none(), "Anna does it, so it is off Emil's mind");
    anna.take_back_press(&TakeBack { id: bins.id.clone(), with: taken.back.unwrap() }).await.unwrap();
    assert!(find(&day(&emil).await, "late").is_some());
    emil.press_notice(&touch(bins, "Done")).await.unwrap();
    assert!(find(&day(&anna).await, "late").is_none());
}

type Heard = Arc<Mutex<Vec<String>>>;

/// A small model that knows what plans are like and says one sentence about a day.
async fn model(
    State(heard): State<Heard>,
    Json(request): Json<Value>,
) -> Sse<impl futures::Stream<Item = Result<Said, Infallible>>> {
    let text = request.to_string();
    let answer = if text.contains("You sort what is on a family's calendar") {
        "1 O\n2 -\n3 -"
    } else {
        "All that is on is [the thing in the woods](1) at 10:00."
    };
    heard.lock().await.push(text);
    let events = [
        json!({ "choices": [{ "delta": { "content": answer } }] }),
        json!({ "choices": [{ "delta": {}, "finish_reason": "stop" }] }),
    ];
    Sse::new(futures::stream::iter(events.map(|event| Ok(Said::default().data(event.to_string())))))
}

#[tokio::test(flavor = "multi_thread")]
async fn an_ai_finds_better_words_once() {
    let hub = TestHub::start().await;
    let (emil, _) = family(&hub).await;
    let me = emil.me().await.unwrap().person.id;
    let family = calendar(&emil, "Family").await;
    plan(&emil, family, "Geocaching", (10, 12), &[(me, Reply::Yes)]).await;
    let plain = day(&emil).await;
    let today = plain.date != tomorrow();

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

    // Nobody waits for it: the plain words are there until it has answered.
    assert_eq!(day(&emil).await.brief.pieces, plain.brief.pieces);
    tokio::time::sleep(Duration::from_secs(1)).await;
    let better = day(&emil).await;
    assert_eq!(better.brief.facts, plain.brief.facts);
    if today {
        // Nothing is on today, so the model talks about something that is not there, and nobody gets to read that.
        assert_eq!(better.brief.pieces, plain.brief.pieces);
    } else {
        assert_eq!(better.brief.text(), "All that is on is the thing in the woods at 10:00.");
    }
    day(&emil).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let heard = heard.lock().await;
    assert_eq!(heard.len(), 2, "each question is asked once: {heard:#?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn everybody_pins_their_own_apps() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let wish = |text: &str| serde_json::from_str::<Customize>(text).unwrap();
    let pinned = async |session: &Session| {
        session.arrangement().await.unwrap().pinned().into_iter().map(str::to_owned).collect::<Vec<_>>()
    };
    assert_eq!(pinned(&emil).await, PINNED, "the app decides until somebody chooses");

    let mail = wish(r#"{ "pages": { "mail": { "pinned": true }, "files": { "pinned": false } }, "order": ["mail"] }"#);
    let mail = emil.customize(&mail).await.unwrap();
    assert_eq!(mail.why, "Unpinned Files from Home, Pinned Mail to Home");
    let map = emil.customize(&wish(r#"{ "pages": { "map": { "pinned": true } } }"#)).await.unwrap();
    assert_eq!(pinned(&emil).await, ["mail", "messages", "calendar", "photos", "posts", "assistant", "map"]);
    assert_eq!(pinned(&anna).await, PINNED);

    // What an owner pins for everyone comes to those that have chosen for themselves as well.
    emil.customize(&wish(r#"{ "for_everyone": true, "pages": { "weather": { "pinned": true } } }"#)).await.unwrap();
    assert!(pinned(&anna).await.contains(&"weather".to_owned()));

    // Undoing one of them leaves the others alone.
    emil.undo_customization(mail.id).await.unwrap();
    let now = pinned(&emil).await;
    assert!(now.starts_with(&PINNED.map(str::to_owned)) && now[6..] == ["map", "weather"], "{now:?}");
    emil.undo_customization(map.id).await.unwrap();
    assert!(!pinned(&emil).await.contains(&"map".to_owned()));

    // Of many moves only the last is one to undo, and then the one before it.
    let first = emil.customize(&wish(r#"{ "order": ["posts"] }"#)).await.unwrap();
    let gone = wish(r#"{ "order": ["files", "screen:00000000-0000-0000-0000-000000000000"] }"#);
    let second = emil.customize(&gone).await.unwrap();
    let ids = async || emil.customizations().await.unwrap().into_iter().map(|one| one.id).collect::<Vec<_>>();
    assert!(ids().await.contains(&second.id) && !ids().await.contains(&first.id));
    emil.undo_customization(second.id).await.unwrap();
    assert!(ids().await.contains(&first.id));
    assert_eq!(pinned(&emil).await[0], "posts");

    let no = emil.customize(&wish(r#"{ "pages": { "settings": { "hidden": true } } }"#)).await;
    assert!(no.is_err(), "the settings are where people find their way back");
    let no = emil.customize(&wish(r#"{ "order": ["fotos"] }"#)).await;
    assert!(no.is_err());
}
