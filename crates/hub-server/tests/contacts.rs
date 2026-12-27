//! Contacts: who can see the ones that somebody adds, and how to reach everybody at home.

mod common;

use std::time::Duration;

use common::{TestHub, companies, family, family_with_leo, refusal};
use futures::StreamExt;
use hub_client::{
    Session,
    protocol::{
        Audience, Changed, Face, NewTag, ProblemCode, Tagged,
        calendar::{
            AgendaRequest, CalendarContent, CalendarDetails, DeleteEvent, EditEvent, Event, EventDetails, EventStatus,
            Guest, NewCalendar, ReadText, Repeat, Scope, When,
        },
        contacts::{
            CONTACTS, Contact, ImportContacts, ImportedContacts, Introduce, Is, KNOWN, PICTURES, PictureFrom, Way,
            Ways, Whom,
        },
        homes,
        notices::{Does, Notice, PressNotice, TakeBack, ThingKind},
        search::Find,
    },
};
use jiff::{ToSpan, civil::date};
use uuid::Uuid;

fn way(label: &str, value: &str) -> Way {
    Way { label: label.into(), value: value.into() }
}

fn contact(name: &str, audience: Audience, ways: Ways) -> Contact {
    Contact { audience, name: name.into(), ways, ..Contact::new() }
}

async fn names(session: &Session) -> Vec<String> {
    session.contacts().await.unwrap().contacts.into_iter().map(|contact| contact.name).collect()
}

/// Something that takes the whole day.
fn plain_event(calendar: Uuid, title: &str, day: jiff::civil::Date) -> EventDetails {
    EventDetails {
        calendar,
        title: title.into(),
        when: When::Days { first: day, last: day },
        repeat: None,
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

/// What stands in the calendar on the days around `day`.
async fn on(session: &Session, day: jiff::civil::Date) -> Vec<String> {
    let calendars = session.calendars().await.unwrap().iter().map(|calendar| calendar.id).collect();
    let to = day.saturating_add(1.day());
    let request = AgendaRequest { from: day, to, time_zone: "Europe/Oslo".into(), calendars };
    session.agenda(&request).await.unwrap().occurrences.into_iter().map(|one| one.title).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn contacts_are_for_the_family_or_for_one_person() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let mut news = std::pin::pin!(anna.changes());
    assert_eq!(news.next().await, Some(Changed::EVERYTHING));
    let phones = vec![way("Work", "+47 22 33 44 55"), way("", "+4722334455"), way("Work", " ")];
    let dentist = Contact {
        about: "Leo's dentist".into(),
        birthday: Some(date(1970, 5, 4)),
        ..contact("Kari Lund", Audience::Home, Ways { phones, ..Ways::default() })
    };
    emil.save_contact(&dentist).await.unwrap();
    assert!(common::hears(&mut news, CONTACTS).await);
    let there = &anna.contacts().await.unwrap().contacts[0];
    assert_eq!(
        (there.id, &there.about, &there.ways.phones[..]),
        (dentist.id, &dentist.about, &[way("Work", "+47 22 33 44 55")][..])
    );
    assert!(on(&anna, date(2027, 5, 4)).await.contains(&"Kari Lund turns 57".to_owned()));

    // Nobody hears of what somebody keeps to themselves, or can change it.
    let own =
        contact("Dr. Moe", Audience::Private, Ways { emails: vec![way("", "moe@clinic.example")], ..Ways::default() });
    emil.save_contact(&own).await.unwrap();
    assert_eq!(
        (names(&emil).await, names(&anna).await),
        (vec!["Dr. Moe".into(), "Kari Lund".into()], vec!["Kari Lund".into()])
    );
    assert_eq!(refusal(anna.remove_contact(own.id).await.unwrap_err()), ProblemCode::NotFound);

    // Everybody can change those of the family. Only whoever added one can hide it from the others.
    let changed = Contact { name: "Kari Lund Vik".into(), ..dentist.clone() };
    anna.save_contact(&changed).await.unwrap();
    assert_eq!(names(&emil).await, ["Dr. Moe", "Kari Lund Vik"]);
    let hidden = Contact { audience: Audience::Private, ..changed.clone() };
    assert_eq!(refusal(anna.save_contact(&hidden).await.unwrap_err()), ProblemCode::Refused);
    emil.save_contact(&hidden).await.unwrap();
    assert_eq!((names(&emil).await.len(), names(&anna).await), (2, vec![]));
    emil.save_contact(&dentist).await.unwrap();
    emil.remove_contact(dentist.id).await.unwrap();
    assert!(names(&anna).await.is_empty());
    assert_eq!(
        refusal(emil.save_contact(&Contact { name: " ".into(), ..dentist.clone() }).await.unwrap_err()),
        ProblemCode::Refused
    );
    emil.save_contact(&dentist).await.unwrap();
    assert_eq!(names(&anna).await, ["Kari Lund"]);

    // The search finds them by everything that is known.
    let find = Find { text: "Leo's dentist".into(), most: 5, ..Find::default() };
    let mut found = Vec::new();
    for _ in 0..100 {
        found = anna.find(&find).await.unwrap().finds;
        if !found.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!((found[0].title.as_str(), &*found[0].kind), ("Kari Lund", "person"));
    assert!(found[0].text.contains("Work: +47 22 33 44 55"), "{}", found[0].text);
}

/// Somebody from work, whom nobody else at home hears of until they are shared.
#[tokio::test(flavor = "multi_thread")]
async fn whoever_adds_a_contact_decides_who_sees_it() {
    let hub = TestHub::start().await;
    let (emil, anna, leo) = family_with_leo(&hub).await;
    let person = async |session: &Session| session.me().await.unwrap().person.id;
    let (emil_id, anna_id) = (person(&emil).await, person(&anna).await);
    let birthday = date(1984, 9, 12);
    let colleague = Contact {
        name: "Jonas Berg".into(),
        about: "Works with me".into(),
        birthday: Some(birthday),
        ..Contact::new()
    };
    emil.save_contact(&colleague).await.unwrap();
    let seen = async |session: &Session| {
        let found = Find { text: "Jonas".into(), most: 5, ..Find::default() };
        let found = session.find(&found).await.unwrap().finds.iter().any(|find| find.title == "Jonas Berg");
        let day = on(session, date(2027, 9, 12)).await.contains(&"Jonas Berg turns 43".to_owned());
        let changes = session.recent_changes(None).await.unwrap().changes;
        let changes = changes.iter().any(|change| change.things.iter().any(|thing| thing.name == "Jonas Berg"));
        (names(session).await.contains(&"Jonas Berg".to_owned()), found, day, changes)
    };
    // The search needs a moment for what is new.
    let sees = async |session: &Session| {
        for _ in 0..100 {
            let (listed, found, day, changes) = seen(session).await;
            assert!(listed && day, "{listed} {day}");
            if found {
                return changes;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("the search doesn't find the contact");
    };
    let nothing = (false, false, false, false);
    assert!(sees(&emil).await, "it is among the last changes");
    assert_eq!((seen(&anna).await, seen(&leo).await), (nothing, nothing));
    let there = emil.contacts().await.unwrap().contacts.remove(0);
    assert_eq!((there.audience, there.added_by), (Audience::Private, Some(emil_id)));

    // Not even with its id.
    let id = colleague.id.to_string();
    let share = async |session: &Session, audience| session.show_to(homes::CONTACTS, &id, audience).await;
    assert_eq!(refusal(share(&anna, Audience::Home).await.unwrap_err()), ProblemCode::NotFound);

    // Emil shows it to Anna, and to nobody else.
    let circle = Audience::Circle(emil.choose_people(None, vec![emil_id, anna_id]).await.unwrap().id);
    share(&emil, circle).await.unwrap();
    sees(&emil).await;
    sees(&anna).await;
    assert_eq!(seen(&leo).await, nothing);
    // Anna may show it to everyone, as she sees it. Only Emil can hide it again, and then it is as if it never was there.
    share(&anna, Audience::Home).await.unwrap();
    sees(&leo).await;
    assert_eq!(refusal(share(&anna, circle).await.unwrap_err()), ProblemCode::Refused);
    share(&emil, Audience::Private).await.unwrap();
    sees(&emil).await;
    assert_eq!((seen(&anna).await, seen(&leo).await), (nothing, nothing));
}

/// A photo is for some people, and a contact for others. Whoever sees only one of them hears nothing of the other.
#[tokio::test(flavor = "multi_thread")]
async fn a_contact_in_a_photo_is_for_those_who_see_both() {
    let hub = TestHub::start().await;
    let (emil, anna, leo) = family_with_leo(&hub).await;
    let device = tempfile::tempdir().unwrap();
    let upload = async |name: &str, color, audience| {
        let path = device.path().join(name);
        std::fs::write(&path, common::people::photo(color)).unwrap();
        emil.upload(&path, audience, None, |_| ()).await.unwrap().id
    };
    let (party, desk) =
        (upload("a.png", [200, 80, 40], Audience::Home).await, upload("b.png", [9, 80, 40], Audience::Private).await);
    let maja = Contact { name: "Maja Strand".into(), ..Contact::new() };
    emil.save_contact(&maja).await.unwrap();
    let tag = NewTag::of(Tagged::Contact(maja.id));

    // Whoever cannot see the contact cannot even find out that it exists.
    assert_eq!(refusal(anna.add_tag(party, &tag).await.unwrap_err()), ProblemCode::NotFound);
    let mut news = std::pin::pin!(anna.changes());
    assert_eq!(news.next().await, Some(Changed::EVERYTHING));
    let there = emil.add_tag(party, &tag).await.unwrap();
    emil.add_tag(desk, &tag).await.unwrap();
    assert_eq!((there.tag.name.as_str(), there.seen_by), ("Maja Strand", Some(Audience::Private)));
    assert!(!common::hears(&mut news, "tags").await);

    let seen = async |session: &Session| {
        let tags = session.tags(party).await.unwrap().into_iter().map(|tag| tag.tag.name).collect::<Vec<_>>();
        let details = session.details(party).await.unwrap().tags.len();
        let known = session.contacts_in_photos().await.unwrap();
        let known = known.into_iter().map(|one| (one.name, one.count)).collect::<Vec<_>>();
        let of = session.photos_of(maja.id, 0).await.unwrap().len();
        let found = session.search(None, "Maja", Some(true)).await.unwrap().files.len();
        let everywhere = async |find: Find| {
            let finds = session.find(&Find { most: 20, ..find }).await.unwrap().finds;
            finds.iter().filter(|find| [party, desk].contains(&find.id)).count()
        };
        let named = everywhere(Find { text: "maja strand".into(), ..Find::default() }).await;
        let with = everywhere(Find { with: vec![maja.id], ..Find::default() }).await;
        assert_eq!(tags.len(), details);
        (tags, known, [of, found, named, with])
    };
    let nothing = (vec![], vec![], [0; 4]);
    let all =
        |photos: usize| (vec!["Maja Strand".to_owned()], vec![("Maja Strand".to_owned(), photos as u64)], [photos; 4]);
    // The search needs a moment for new photos.
    let sees = async |session: &Session, photos| {
        for _ in 0..100 {
            if seen(session).await == all(photos) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert_eq!(seen(session).await, all(photos));
    };
    sees(&emil, 2).await;
    assert_eq!((seen(&anna).await, seen(&leo).await), (nothing.clone(), nothing.clone()));
    // Not even if somebody knows which tag it is.
    anna.remove_tag(party, there.id).await.unwrap();
    sees(&emil, 2).await;

    // The tag follows the contact.
    let person = async |session: &Session| session.me().await.unwrap().person.id;
    let circle = emil.choose_people(None, vec![person(&emil).await, person(&anna).await]).await.unwrap();
    let id = maja.id.to_string();
    emil.show_to(homes::CONTACTS, &id, Audience::Circle(circle.id)).await.unwrap();
    sees(&emil, 2).await;
    sees(&anna, 1).await;
    assert_eq!(seen(&leo).await, nothing);
    emil.show_to(homes::CONTACTS, &id, Audience::Private).await.unwrap();
    assert_eq!(seen(&anna).await, nothing);
    emil.show_to(homes::CONTACTS, &id, Audience::Home).await.unwrap();
    sees(&leo, 1).await;
    leo.remove_tag(party, there.id).await.unwrap();
    assert!(emil.tags(party).await.unwrap().is_empty());

    // Once the contact is gone, so is what it was in.
    emil.remove_contact(maja.id).await.unwrap();
    assert!(emil.contacts_in_photos().await.unwrap().is_empty() && emil.tags(desk).await.unwrap().is_empty());
}

/// An event is for some people, and a contact for others. Whoever sees only one of them hears nothing of the other.
#[tokio::test(flavor = "multi_thread")]
async fn a_contact_at_an_event_is_for_those_who_see_both() {
    let hub = TestHub::start().await;
    let (emil, anna, leo) = family_with_leo(&hub).await;
    let new_calendar = async |name: &str, audience| {
        let content = CalendarContent::Events;
        let (name, description, color) = (name.into(), String::new(), "#3F7AE0".into());
        let details = CalendarDetails { name, description, color, icon: None, people: vec![], content };
        emil.add_calendar(&NewCalendar { audience, details }).await.unwrap().id
    };
    let family = new_calendar("Outings", Audience::Home).await;
    let own = new_calendar("Mine", Audience::Private).await;
    let maja = Contact { name: "Maja Strand".into(), ..Contact::new() };
    let kari = contact("Kari Lund", Audience::Home, Ways::default());
    emil.save_contact(&maja).await.unwrap();
    emil.save_contact(&kari).await.unwrap();
    let guest = |contact: &Contact| Guest::new(contact.id, contact.name.clone(), contact.audience);
    let first = date(2027, 5, 4);
    let details = EventDetails {
        repeat: Some(Repeat::Rule { rule: "FREQ=WEEKLY".into() }),
        guests: Some(vec![guest(&maja), guest(&kari)]),
        ..plain_event(family, "Climbing", first)
    };
    let climbing = emil.add_event(&details).await.unwrap();

    // Who comes, in the event, in the calendar, and when somebody searches for a name.
    let sorted = |guests: &[Guest]| {
        let mut names: Vec<String> = guests.iter().map(|guest| guest.name.clone()).collect();
        names.sort();
        names
    };
    let comes = async |session: &Session, id: Uuid| sorted(&session.event(id).await.unwrap().details.guests.unwrap());
    let on = async |session: &Session, day| {
        let calendars = session.calendars().await.unwrap().iter().map(|calendar| calendar.id).collect();
        let request = AgendaRequest { from: day, to: day + 1.day(), time_zone: "Europe/Oslo".into(), calendars };
        let there = session.agenda(&request).await.unwrap().occurrences;
        let mut there = there.into_iter().filter(|one| one.title.starts_with("Climbing"));
        there.next().map(|one| sorted(&one.guests))
    };
    let named = async |session: &Session, name: &str| session.search_events(name).await.unwrap().len();
    let (both, only) = (["Kari Lund", "Maja Strand"], ["Kari Lund"]);
    assert_eq!(
        (comes(&emil, climbing.id).await, comes(&anna, climbing.id).await),
        (both.map(String::from).into(), only.map(String::from).into())
    );
    assert_eq!(
        (on(&emil, first).await.unwrap(), on(&anna, first).await.unwrap()),
        (both.map(String::from).into(), only.map(String::from).into())
    );
    assert_eq!((named(&emil, "maja").await, named(&anna, "maja").await, named(&anna, "kari").await), (1, 0, 1));
    let everywhere = async |session: &Session, find: Find| {
        let finds = session.find(&Find { most: 20, ..find }).await.unwrap().finds;
        finds.iter().filter(|find| find.title == "Climbing").count()
    };
    let by_name = || Find { text: "Maja Strand".into(), ..Find::default() };
    let with = || Find { with: vec![maja.id], ..Find::default() };
    // The search needs a moment for what is new.
    for _ in 0..100 {
        if everywhere(&emil, by_name()).await == 1 && everywhere(&emil, with()).await == 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!((everywhere(&emil, by_name()).await, everywhere(&emil, with()).await), (1, 1));
    assert_eq!((everywhere(&anna, by_name()).await, everywhere(&anna, with()).await), (0, 0));

    // Whoever does not see somebody cannot invite them, and leaves them in when changing the event.
    let edit = |event: &Event, scope, original, change: &dyn Fn(&mut EventDetails)| {
        let mut details = event.details.clone();
        change(&mut details);
        EditEvent {
            version: event.version,
            scope,
            original,
            undo: Some(Uuid::now_v7()),
            details,
            attachments: Default::default(),
        }
    };
    let there = anna.event(climbing.id).await.unwrap();
    let guess = edit(&there, Scope::All, None, &|details| details.guests = Some(vec![guest(&maja)]));
    assert_eq!(refusal(anna.change_event(climbing.id, &guess).await.unwrap_err()), ProblemCode::NotFound);
    let alone = edit(&there, Scope::All, None, &|details| {
        details.title = "Climbing hall".into();
        details.guests = Some(vec![]);
    });
    anna.change_event(climbing.id, &alone).await.unwrap();
    assert_eq!(
        (comes(&emil, climbing.id).await, comes(&anna, climbing.id).await),
        (vec!["Maja Strand".into()], vec![])
    );
    anna.undo_event_change(alone.undo.unwrap()).await.unwrap();
    assert_eq!((comes(&emil, climbing.id).await.len(), comes(&anna, climbing.id).await.len()), (2, 1));

    // Changing only who comes is no change to the event, and nothing that others hear of.
    let mut news = std::pin::pin!(leo.changes());
    assert_eq!(news.next().await, Some(Changed::EVERYTHING));
    let there = emil.event(climbing.id).await.unwrap();
    let without = edit(&there, Scope::All, None, &|details| details.guests = Some(vec![guest(&kari)]));
    let after = emil.change_event(climbing.id, &without).await.unwrap();
    assert_eq!((after.version, sorted(&after.details.guests.unwrap())), (there.version, only.map(String::from).into()));
    assert!(!common::hears(&mut news, "events").await);
    emil.undo_event_change(without.undo.unwrap()).await.unwrap();

    // Those who come every time also come to the times that somebody else changes.
    let week = |weeks: i64| first + (weeks * 7).days();
    let at = |weeks: i64| Some(week(weeks).at(0, 0, 0, 0));
    let there = anna.event(climbing.id).await.unwrap();
    let one = edit(&there, Scope::This, at(1), &|details| {
        details.title = "Climbing outside".into();
        details.when = When::Days { first: week(1), last: week(1) };
        details.repeat = None;
    });
    anna.change_event(climbing.id, &one).await.unwrap();
    let there = anna.event(climbing.id).await.unwrap();
    let later = edit(&there, Scope::ThisAndLater, at(2), &|details| {
        details.title = "Climbing late".into();
        details.when = When::Days { first: week(2), last: week(2) };
    });
    let later = anna.change_event(climbing.id, &later).await.unwrap();
    for weeks in 0..4 {
        let (mine, annas) = (on(&emil, week(weeks)).await.unwrap(), on(&anna, week(weeks)).await.unwrap());
        assert_eq!((mine, annas), (both.map(String::from).into(), only.map(String::from).into()), "week {weeks}");
    }

    // What is deleted comes back with everybody.
    let gone = DeleteEvent { scope: Scope::All, original: None, undo: Some(Uuid::now_v7()) };
    anna.delete_event(later.id, &gone).await.unwrap();
    assert_eq!((on(&emil, week(3)).await, named(&emil, "late").await), (None, 0));
    anna.undo_event_change(gone.undo.unwrap()).await.unwrap();
    assert_eq!(on(&emil, week(3)).await.unwrap(), both);

    // It follows the contact, and the event.
    let person = async |session: &Session| session.me().await.unwrap().person.id;
    let circle = emil.choose_people(None, vec![person(&emil).await, person(&anna).await]).await.unwrap();
    let id = maja.id.to_string();
    emil.show_to(homes::CONTACTS, &id, Audience::Circle(circle.id)).await.unwrap();
    assert_eq!((comes(&anna, climbing.id).await.len(), comes(&leo, climbing.id).await.len()), (2, 1));
    emil.show_to(homes::CONTACTS, &id, Audience::Private).await.unwrap();
    assert_eq!((comes(&anna, climbing.id).await.len(), comes(&emil, climbing.id).await.len()), (1, 2));
    let there = emil.event(climbing.id).await.unwrap();
    let mine = edit(&there, Scope::All, None, &|details| details.calendar = own);
    let moved = emil.change_event(climbing.id, &mine).await.unwrap();
    assert_eq!(comes(&emil, moved.id).await, both);
    assert_eq!((on(&anna, first).await, named(&anna, "kari").await), (None, 1));
    emil.undo_event_change(mine.undo.unwrap()).await.unwrap();
    assert_eq!((comes(&emil, climbing.id).await.len(), comes(&anna, climbing.id).await.len()), (2, 1));
    emil.show_to(homes::CALENDARS, &family.to_string(), Audience::Private).await.unwrap();
    assert_eq!((comes(&emil, climbing.id).await.len(), named(&anna, "kari").await), (2, 0));

    // Once a contact is gone, they come to nothing any more.
    emil.remove_contact(maja.id).await.unwrap();
    assert_eq!((comes(&emil, climbing.id).await, named(&emil, "maja").await), (only.map(String::from).into(), 0));
}

/// Typing who comes is enough, and an event with somebody whom nobody else knows is private unless somebody says otherwise.
#[tokio::test(flavor = "multi_thread")]
async fn an_event_can_be_typed_with_a_contact() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let maja = Contact { name: "Maja Strand".into(), ..Contact::new() };
    let kari = contact("Kari Lund", Audience::Home, Ways::default());
    emil.save_contact(&maja).await.unwrap();
    emil.save_contact(&kari).await.unwrap();
    let read = async |session: &Session, text: &str| {
        let now = date(2027, 5, 3).at(9, 0, 0, 0);
        let typed = ReadText { text: text.into(), now, time_zone: "Europe/Oslo".into(), clock_24: true };
        let draft = session.read_event(&typed).await.unwrap();
        let calendars = session.calendars().await.unwrap();
        let calendar = draft.calendar.and_then(|id| calendars.into_iter().find(|calendar| calendar.id == id));
        let guests: Vec<Uuid> = draft.guests.into_iter().map(|guest| guest.contact).collect();
        (guests, calendar.map(|calendar| calendar.audience))
    };
    let text = "Lunch with Maja tomorrow at 12";
    assert_eq!(read(&emil, text).await, (vec![maja.id], Some(Audience::Private)));
    assert_eq!(read(&anna, text).await, (vec![], None));
    let other = "Lunch with Kari tomorrow at 12";
    assert_eq!(read(&emil, other).await, (vec![kari.id], None));

    // Not even if everyone sees the lunches otherwise.
    let details = CalendarDetails {
        name: "Meals".into(),
        description: String::new(),
        color: "#3F7AE0".into(),
        icon: None,
        people: vec![],
        content: CalendarContent::Events,
    };
    let meals = emil.add_calendar(&NewCalendar { audience: Audience::Home, details }).await.unwrap().id;
    emil.add_event(&plain_event(meals, "Lunch with Kari", date(2027, 5, 2))).await.unwrap();
    assert_eq!(read(&emil, other).await, (vec![kari.id], Some(Audience::Home)));
    assert_eq!(read(&emil, text).await, (vec![maja.id], Some(Audience::Private)));
}

/// Everyone at home could see every new contact once. Whoever added one hears that this is different now.
#[tokio::test(flavor = "multi_thread")]
async fn contacts_from_before_stay_the_way_they_are_until_somebody_decides() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    for name in ["Kari Lund", "Nordvang School"] {
        emil.save_contact(&contact(name, Audience::Home, Ways::default())).await.unwrap();
    }
    let about = async |session: &Session| -> Option<Notice> {
        session.notices().await.unwrap().into_iter().find(|notice| notice.id.starts_with("contacts:"))
    };
    assert_eq!(about(&emil).await, None);
    sqlx::query(
        "update entities set created_at = created_at - interval '1 day' where kind in ('person', 'organization')",
    )
    .execute(&mut hub.home().await)
    .await
    .unwrap();
    assert_eq!((names(&anna).await.len(), about(&anna).await), (2, None));
    let notice = about(&emil).await.unwrap();
    assert_eq!(notice.title, "Everyone at home can see 2 people you added earlier");
    assert_eq!(notice.opens.map(|thing| thing.kind), Some(ThingKind::Contacts));
    let Does::Touch(touch) = &notice.presses[0].does else { panic!("{:?}", notice.presses) };
    let press = PressNotice { id: notice.id.clone(), with: Some(touch.clone()) };
    let pressed = emil.press_notice(&press).await.unwrap();
    assert_eq!((names(&emil).await.len(), names(&anna).await.len(), about(&emil).await), (2, 0, None));
    emil.take_back_press(&TakeBack { id: notice.id, with: pressed.back.unwrap() }).await.unwrap();
    assert_eq!(names(&anna).await.len(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn what_somebody_is_to_one_person_stays_with_them() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let say = |address: &str, who: Option<Whom>, relation: Option<&str>| Introduce {
        address: Some(address.into()),
        who,
        relation: relation.map(Into::into),
    };
    let dentist = contact(
        "Kari Lund",
        Audience::Home,
        Ways { emails: vec![way("Work", "kari@clinic.example")], ..Ways::default() },
    );
    emil.save_contact(&dentist).await.unwrap();
    let dentist = Contact { added_by: Some(emil.me().await.unwrap().person.id), ..dentist };
    let mut news = std::pin::pin!(anna.changes());
    assert_eq!(news.next().await, Some(Changed::EVERYTHING));

    // Another address of a contact that everybody sees.
    let known = emil.introduce(&say("Kari@Home.example", Some(Whom::Known(dentist.id)), Some(" my  mother "))).await;
    let known = known.unwrap().unwrap();
    assert_eq!(
        (known.id, &*known.name, &*known.relation, known.lives_here),
        (dentist.id, "Kari Lund", "mother", false)
    );
    let theirs = emil.contacts().await.unwrap();
    assert_eq!(theirs.contacts, std::slice::from_ref(&dentist));
    assert_eq!((theirs.known[0].id, &theirs.known[0].emails[..]), (dentist.id, &[way("", "kari@home.example")][..]));
    // Anna sees and hears nothing of it, and may say something else.
    let seen = anna.contacts().await.unwrap();
    assert_eq!((&seen.contacts[..], seen.known.len()), (std::slice::from_ref(&dentist), 0));
    let known = anna.introduce(&say("kari@clinic.example", Some(Whom::Known(dentist.id)), Some("dentist"))).await;
    assert_eq!(known.unwrap().unwrap().relation, "dentist");
    assert_eq!(emil.contacts().await.unwrap().known[0].relation, "mother");
    assert!(common::hears(&mut news, KNOWN).await);

    // Somebody new, who is only in the contacts of whoever said it.
    let id = Uuid::now_v7();
    let new = Whom::New { id, name: "Tove".into() };
    emil.introduce(&say("tove@post.example", Some(new.clone()), None)).await.unwrap().unwrap();
    assert_eq!((names(&emil).await.len(), names(&anna).await.len()), (2, 1));
    // An address is only ever that of one, and what was said about them stays when another address comes.
    emil.introduce(&say("kari@home.example", Some(Whom::Known(id)), None)).await.unwrap();
    let theirs = emil.contacts().await.unwrap();
    let tove = theirs.contacts.iter().find(|contact| contact.id == id).unwrap();
    assert_eq!(tove.ways.emails, [way("", "tove@post.example"), way("", "kari@home.example")]);
    assert_eq!((theirs.known.len(), &*theirs.known[0].relation, theirs.known[0].emails.len()), (1, "mother", 0));
    // It was a mistake.
    assert_eq!(emil.introduce(&say("tove@post.example", None, None)).await.unwrap(), None);
    // That is where everybody can see it, so it is not only for Emil to say.
    let refused = emil.introduce(&say("kari@clinic.example", None, None)).await.unwrap_err();
    assert_eq!(refusal(refused), ProblemCode::Refused);
    // Nobody can name somebody whom they do not see.
    let own = contact("Dr. Moe", Audience::Private, Ways::default());
    emil.save_contact(&own).await.unwrap();
    let refused = anna.introduce(&say("moe@post.example", Some(Whom::Known(own.id)), None)).await.unwrap_err();
    assert_eq!(refusal(refused), ProblemCode::NotFound);

    // Somebody who lives here, too.
    let person = anna.me().await.unwrap().person.id;
    let known = emil.introduce(&say("anna@work.example", Some(Whom::Known(person)), Some("wife"))).await;
    assert!(known.unwrap().unwrap().lives_here);
    assert!(anna.contacts().await.unwrap().people.is_empty());
    // What she is to him has nothing to do with an address.
    let only =
        |relation: &str| Introduce { address: None, who: Some(Whom::Known(person)), relation: Some(relation.into()) };
    assert_eq!(emil.introduce(&only("partner")).await.unwrap().unwrap().relation, "partner");
    emil.introduce(&only("")).await.unwrap();
    let theirs = emil.contacts().await.unwrap().known;
    let of_her = theirs.iter().find(|known| known.id == person).unwrap();
    assert_eq!((&*of_her.relation, &of_her.emails[..]), ("", &[way("", "anna@work.example")][..]));
    // Without an address, there has to be somebody whom it is about.
    let refused = emil.introduce(&Introduce { address: None, who: None, relation: None }).await.unwrap_err();
    assert_eq!(refusal(refused), ProblemCode::Refused);
}

#[tokio::test(flavor = "multi_thread")]
async fn whoever_lives_here_can_be_reached_too() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let person = anna.me().await.unwrap().person.id;
    let ways = Ways { phones: vec![way("Mobile", "900 11 222")], ..Ways::default() };
    anna.save_ways(person, &ways).await.unwrap();
    let seen = emil.contacts().await.unwrap();
    assert_eq!((seen.contacts.len(), seen.people.len()), (0, 1));
    assert_eq!((seen.people[0].person, &seen.people[0].ways), (person, &ways));
    // Not even the owner says how to reach somebody who decides for themselves, and nobody deletes a person like that.
    assert_eq!(refusal(emil.save_ways(person, &Ways::default()).await.unwrap_err()), ProblemCode::NotAllowed);
    assert_eq!(refusal(emil.remove_contact(person).await.unwrap_err()), ProblemCode::NotFound);
    let as_contact = Contact { id: person, ..contact("Somebody else", Audience::Home, Ways::default()) };
    assert_eq!(refusal(emil.save_contact(&as_contact).await.unwrap_err()), ProblemCode::NotFound);
    let grandma = emil.add_person("Grandma").await.unwrap().id;
    emil.save_ways(grandma, &ways).await.unwrap();
    assert_eq!(emil.contacts().await.unwrap().people.len(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_from_a_phone_can_come_twice() {
    let hub = TestHub::start().await;
    let emil = common::owner(&hub).await;
    let card = |name: &str, more: &str| format!("BEGIN:VCARD\r\nVERSION:3.0\r\nFN:{name}\r\n{more}\r\nEND:VCARD\r\n");
    let import = async |text: String| emil.import_contacts(&ImportContacts { audience: Audience::Home, text }).await;
    let text = card("Per Holm", "TEL;TYPE=CELL:900 11 222") + &card("Oslo Rørlegger", "EMAIL:post@pipes.example");
    let counts = |added, updated, known| ImportedContacts { added, updated, known };
    let looked =
        emil.look_into_contacts(&ImportContacts { audience: Audience::Home, text: text.clone() }).await.unwrap();
    assert_eq!((looked.count, looked.contacts[0].name.as_str()), (2, "Per Holm"));
    assert_eq!(import(text.clone()).await.unwrap(), counts(2, 0, 0));
    assert_eq!(import(text).await.unwrap(), counts(0, 0, 2));
    assert_eq!(import(card("per holm", "EMAIL:per@holm.example")).await.unwrap(), counts(0, 1, 0));
    let all = emil.contacts().await.unwrap().contacts;
    assert_eq!((all[1].name.as_str(), all[1].ways.phones.len(), all[1].ways.emails.len()), ("Per Holm", 1, 1));
    assert_eq!(refusal(import("Name;Phone".into()).await.unwrap_err()), ProblemCode::Refused);
}

/// Whoever moves in, or out again, is the same person, with everything that is about them.
#[tokio::test(flavor = "multi_thread")]
async fn somebody_who_moves_in_stays_the_same_person() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let device = tempfile::tempdir().unwrap();
    let path = device.path().join("party.png");
    std::fs::write(&path, common::people::photo([200, 80, 40])).unwrap();
    let photo = emil.upload(&path, Audience::Home, None, |_| ()).await.unwrap().id;
    let calendars = emil.calendars().await.unwrap();
    let calendar = calendars
        .iter()
        .find(|one| one.details.content == CalendarContent::Events && one.audience == Audience::Home)
        .unwrap()
        .id;
    let own = calendars
        .iter()
        .find(|one| one.details.content == CalendarContent::Events && one.audience == Audience::Private)
        .unwrap()
        .id;

    let phones = vec![way("Mobile", "900 11 222")];
    let maja = Contact {
        birthday: Some(date(1990, 5, 4)),
        ..contact("Maja Strand", Audience::Private, Ways { phones, ..Ways::default() })
    };
    emil.save_contact(&maja).await.unwrap();
    emil.choose_contact_picture(maja.id, common::people::photo([9, 80, 40])).await.unwrap();
    emil.add_tag(photo, &NewTag::of(Tagged::Person(maja.id))).await.unwrap();
    let mother = Introduce { address: None, who: Some(Whom::Known(maja.id)), relation: Some("sister".into()) };
    emil.introduce(&mother).await.unwrap();
    let guests = || Some(vec![Guest::new(maja.id, "Maja Strand", Audience::Private)]);
    let day = date(2027, 6, 4);
    let dinner = EventDetails { guests: guests(), ..plain_event(calendar, "Dinner", day) };
    let dinner = emil.add_event(&dinner).await.unwrap().id;
    let gift = EventDetails { guests: guests(), ..plain_event(own, "Shopping", day) };
    let gift = emil.add_event(&gift).await.unwrap().id;

    // An organization can't move in, and nobody can say so of somebody whom they don't see.
    let school = Contact { is: Is::Organization, ..contact("Nordvang School", Audience::Home, Ways::default()) };
    emil.save_contact(&school).await.unwrap();
    assert_eq!(refusal(emil.set_at_home(school.id, true).await.unwrap_err()), ProblemCode::Refused);
    assert_eq!(refusal(anna.set_at_home(maja.id, true).await.unwrap_err()), ProblemCode::NotFound);
    emil.set_at_home(maja.id, true).await.unwrap();

    let at_home =
        async |session: &Session| session.people().await.unwrap().into_iter().find(|one| one.person.id == maja.id);
    for session in [&emil, &anna] {
        let there = at_home(session).await.unwrap();
        assert_eq!((there.person.name.as_str(), there.birthday), ("Maja Strand", maja.birthday));
        assert_eq!(names(session).await, ["Nordvang School"]);
        let contacts = session.contacts().await.unwrap();
        assert_eq!((contacts.people[0].person, &contacts.people[0].ways), (maja.id, &maja.ways));
        let tags = session.tags(photo).await.unwrap();
        assert_eq!((tags.len(), &tags[0].tag.who), (1, &Tagged::Person(maja.id)));
        let event = session.event(dinner).await.unwrap().details;
        assert_eq!((event.people[0].person, event.guests.unwrap().len()), (maja.id, 0));
        assert!(session.pictures().await.unwrap().iter().any(|one| one.person == maja.id));
        assert!(on(session, date(2027, 5, 4)).await.contains(&"Maja Strand turns 37".to_owned()));
    }
    // What only Emil sees comes along, and stays with him.
    assert_eq!(emil.event(gift).await.unwrap().details.people[0].person, maja.id);
    assert_eq!(emil.contacts().await.unwrap().known[0].relation, "sister");
    assert!(anna.contacts().await.unwrap().known.is_empty());

    // Somebody at home can get an account, and then only that person decides.
    emil.set_at_home(maja.id, true).await.unwrap();
    assert_eq!(refusal(anna.set_at_home(maja.id, false).await.unwrap_err()), ProblemCode::NotAllowed);
    let me = anna.me().await.unwrap().person.id;
    assert_eq!(refusal(emil.set_at_home(me, false).await.unwrap_err()), ProblemCode::NotAllowed);

    // Everyone still knows whoever moves out.
    emil.set_at_home(maja.id, false).await.unwrap();
    for session in [&emil, &anna] {
        assert!(at_home(session).await.is_none());
        let there = session.contacts().await.unwrap().contacts;
        let there = there.iter().find(|one| one.id == maja.id).unwrap();
        assert_eq!((there.audience, &there.ways, there.birthday), (Audience::Home, &maja.ways, maja.birthday));
        assert_eq!(session.tags(photo).await.unwrap()[0].tag.name, "Maja Strand");
        let event = session.event(dinner).await.unwrap().details;
        assert_eq!((event.people.len(), event.guests.unwrap()[0].contact), (0, maja.id));
        let pictures = session.contact_pictures().await.unwrap();
        assert!(pictures.iter().any(|one| one.contact == maja.id && one.from == PictureFrom::Chosen));
    }
    assert_eq!(emil.contacts().await.unwrap().known[0].relation, "sister");

    // Undoing that they moved in means that only those see them who did before.
    emil.set_at_home(maja.id, true).await.unwrap();
    emil.set_at_home(maja.id, false).await.unwrap();
    emil.save_contact(&maja).await.unwrap();
    assert_eq!(names(&emil).await, ["Maja Strand", "Nordvang School"]);
    assert_eq!(names(&anna).await, ["Nordvang School"]);
    assert!(anna.tags(photo).await.unwrap().is_empty());
    assert!(anna.event(dinner).await.unwrap().details.guests.unwrap_or_default().is_empty());
    // And whoever added them can keep them to themselves again.
    emil.show_to(homes::CONTACTS, &maja.id.to_string(), Audience::Private).await.unwrap();
    assert_eq!((names(&emil).await.len(), names(&anna).await), (2, vec!["Nordvang School".to_owned()]));
}

/// A school has a phone number and people, and is nobody's birthday.
#[tokio::test(flavor = "multi_thread")]
async fn people_belong_to_organizations() {
    let hub = TestHub::start().await;
    let (emil, anna, leo) = family_with_leo(&hub).await;
    let leo = leo.me().await.unwrap().person.id;
    let phones = vec![way("Office", "+47 22 33 44 55")];
    let school = Contact {
        is: Is::Organization,
        hours: " Mon–Fri 08:00–16:00 \n Sat 10:00–12:00".into(),
        birthday: Some(date(1910, 1, 1)),
        ..contact("Nordvang School", Audience::Home, Ways { phones: phones.clone(), ..Ways::default() })
    };
    emil.save_contact(&school).await.unwrap();
    let there = anna.contacts().await.unwrap().contacts.remove(0);
    let as_expected = (Is::Organization, "Mon–Fri 08:00–16:00\nSat 10:00–12:00", None);
    assert_eq!((there.is, there.hours.as_str(), there.birthday), as_expected);

    let teacher = contact("Kim Berg", Audience::Private, Ways::default());
    emil.save_contact(&teacher).await.unwrap();
    emil.belongs(school.id, teacher.id, "  Teacher ").await.unwrap();
    emil.belongs(school.id, leo, "pupil").await.unwrap();
    let belong = async |session: &Session| {
        let mut all: Vec<_> =
            session.contacts().await.unwrap().belong.into_iter().map(|one| (one.person, one.role)).collect();
        all.sort_by(|one, other| one.1.cmp(&other.1));
        all
    };
    // Only whoever sees both of them knows.
    assert_eq!(belong(&emil).await, [(teacher.id, "Teacher".into()), (leo, "pupil".into())]);
    assert_eq!(belong(&anna).await, [(leo, "pupil".into())]);
    assert_eq!(refusal(anna.belongs(school.id, teacher.id, "").await.unwrap_err()), ProblemCode::NotFound);
    assert_eq!(refusal(anna.leaves(school.id, teacher.id).await.unwrap_err()), ProblemCode::NotFound);
    for (organization, person) in [(teacher.id, leo), (school.id, school.id)] {
        assert_eq!(refusal(emil.belongs(organization, person, "").await.unwrap_err()), ProblemCode::Refused);
    }
    emil.show_to(homes::CONTACTS, &teacher.id.to_string(), Audience::Home).await.unwrap();
    assert_eq!(belong(&anna).await.len(), 2);
    anna.leaves(school.id, leo).await.unwrap();
    assert_eq!(belong(&emil).await.len(), 1);

    // Somebody was added as a person and is a clinic. Everything that both can have stays.
    let clinic = Contact {
        birthday: Some(date(1990, 1, 1)),
        ..contact("City Clinic", Audience::Private, Ways { phones: phones.clone(), ..Ways::default() })
    };
    emil.save_contact(&clinic).await.unwrap();
    let relation = Introduce { address: None, who: Some(Whom::Known(clinic.id)), relation: Some("doctor".into()) };
    emil.introduce(&relation).await.unwrap();
    emil.save_contact(&Contact { is: Is::Organization, ..clinic.clone() }).await.unwrap();
    let seen = emil.contacts().await.unwrap();
    let there = seen.contacts.iter().find(|one| one.id == clinic.id).unwrap();
    assert_eq!((there.is, &there.ways.phones, there.birthday), (Is::Organization, &phones, None));
    assert_eq!((seen.known.len(), seen.known[0].relation.as_str()), (1, "doctor"));
    let kinds = "select string_agg(kind, ' ' order by kind) from entities e where kind in ('person', 'organization')
        and not exists (select from people p where p.id = e.id and p.at_home)";
    let user = emil.me().await.unwrap().user_id;
    let mut private = common::database(&hub, "private", user).await;
    assert_eq!(sqlx::query_scalar::<_, String>(kinds).fetch_one(&mut private).await.unwrap(), "organization");
}

/// Where the pictures of these contacts are from, once that is `wanted`.
async fn look_like(session: &Session, contacts: &[&Contact], wanted: &[Option<PictureFrom>]) {
    let from = async || {
        let all = session.contact_pictures().await.unwrap();
        let of = |contact: &&Contact| all.iter().find(|one| one.contact == contact.id).map(|one| one.from.clone());
        contacts.iter().map(of).collect::<Vec<_>>()
    };
    for _ in 0..100 {
        if from().await == wanted {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(from().await, wanted);
}

/// Takes as many bytes as real photos do, which is more than the hub reads of most requests.
fn detailed_photo() -> Vec<u8> {
    let photo = image::RgbImage::from_fn(700, 700, |x, y| {
        let [_, red, green, blue] = (x * 7919 ^ y * 104_729).wrapping_mul(2_654_435_761).to_be_bytes();
        image::Rgb([red, green, blue])
    });
    let mut png = std::io::Cursor::new(Vec::new());
    photo.write_to(&mut png, image::ImageFormat::Png).unwrap();
    png.into_inner()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_business_has_its_logo_until_somebody_chooses_a_picture() {
    let sites = companies::start(&[("fjellsushi.example", 1), ("vikdental.example", 2)]).await;
    let hub = TestHub::start_with(|config| config.logo_service = Some(sites)).await;
    let (emil, anna) = family(&hub).await;
    let on_web = |site: &str| Ways { links: vec![way("", site)], ..Ways::default() };
    let sushi = contact("Fjell Sushi", Audience::Home, on_web("www.fjellsushi.example/menu"));
    let dental = contact("Vik Dental Clinic", Audience::Private, on_web("https://vikdental.example"));
    let nora = contact("Nora Vik", Audience::Home, on_web("https://vikdental.example"));
    for contact in [&sushi, &dental, &nora] {
        emil.save_contact(contact).await.unwrap();
    }
    let logo = |site: &str| Some(PictureFrom::Logo { site: site.into() });
    let sushi_logo = logo("fjellsushi.example");
    look_like(&emil, &[&sushi, &dental, &nora], &[sushi_logo.clone(), logo("vikdental.example"), None]).await;
    look_like(&anna, &[&sushi, &dental, &nora], &[sushi_logo.clone(), None, None]).await;
    let refused = anna.contact_picture(dental.id).await.unwrap_err();
    assert_eq!(refusal(refused), ProblemCode::NotFound);

    // Everybody who sees the contact sees what one of them chooses.
    let mut news = std::pin::pin!(emil.changes());
    assert_eq!(news.next().await, Some(Changed::EVERYTHING));
    let found = emil.contact_picture(sushi.id).await.unwrap();
    anna.choose_contact_picture(sushi.id, detailed_photo()).await.unwrap();
    assert!(common::hears(&mut news, PICTURES).await);
    look_like(&emil, &[&sushi], &[Some(PictureFrom::Chosen)]).await;
    assert_ne!(emil.contact_picture(sushi.id).await.unwrap(), found);
    let refused = anna.choose_contact_picture(dental.id, common::people::photo([1, 2, 3])).await.unwrap_err();
    assert_eq!(refusal(refused), ProblemCode::NotFound);
    let refused = anna.choose_contact_picture(sushi.id, b"no picture".into()).await.unwrap_err();
    assert_eq!(refusal(refused), ProblemCode::Refused);

    // Without it, the logo is back. Whoever does not want that either is not shown it again.
    emil.remove_contact_picture(sushi.id).await.unwrap();
    look_like(&anna, &[&sushi], &[sushi_logo]).await;
    emil.remove_contact_picture(sushi.id).await.unwrap();
    look_like(&anna, &[&sushi], &[None]).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    look_like(&anna, &[&sushi], &[None]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_contact_looks_like_in_a_photo_that_all_of_them_see() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let device = tempfile::tempdir().unwrap();
    let upload = async |name: &str, color, audience| {
        let path = device.path().join(name);
        std::fs::write(&path, common::people::photo(color)).unwrap();
        emil.upload(&path, audience, None, |_| ()).await.unwrap().id
    };
    let (party, desk) =
        (upload("a.png", [200, 80, 40], Audience::Home).await, upload("b.png", [9, 80, 40], Audience::Private).await);
    let nora = contact("Nora Vik", Audience::Home, Ways::default());
    let maja = contact("Maja Strand", Audience::Private, Ways::default());
    emil.save_contact(&nora).await.unwrap();
    emil.save_contact(&maja).await.unwrap();
    let face = Face { x: 0.4, y: 0.2, width: 0.2, height: 0.2 };
    let tag = |contact: &Contact| NewTag { face: Some(face), ..NewTag::of(Tagged::Contact(contact.id)) };
    // There is nothing to cut out until the hub has made its previews.
    for photo in [party, desk] {
        for _ in 0..100 {
            if emil.preview(photo, hub_client::protocol::PreviewSize::Large).await.is_ok() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
    emil.add_tag(desk, &tag(&maja)).await.unwrap();
    look_like(&emil, &[&maja], &[Some(PictureFrom::Photo { photo: desk })]).await;
    // Anna would see a part of a photo that is only for Emil.
    emil.add_tag(desk, &tag(&nora)).await.unwrap();
    let there = emil.add_tag(party, &tag(&nora)).await.unwrap();
    look_like(&anna, &[&nora, &maja], &[Some(PictureFrom::Photo { photo: party }), None]).await;
    let cut = image::load_from_memory(&anna.contact_picture(nora.id).await.unwrap()).unwrap();
    assert_eq!(cut.width(), cut.height());
    // It was somebody else.
    emil.remove_tag(party, there.id).await.unwrap();
    look_like(&emil, &[&nora, &maja], &[None, Some(PictureFrom::Photo { photo: desk })]).await;
}
