//! Contacts: those of the family, those that somebody keeps to themselves, and how to reach everybody at home.

mod common;

use std::time::Duration;

use common::{TestHub, family, refusal};
use futures::StreamExt;
use hub_client::{
    Session,
    protocol::{
        Audience, Changed, ProblemCode,
        calendar::AgendaRequest,
        contacts::{CONTACTS, Contact, ImportContacts, ImportedContacts, Way, Ways},
        search::Find,
    },
};
use jiff::{ToSpan, civil::date};
use uuid::Uuid;

fn way(label: &str, value: &str) -> Way {
    Way { label: label.into(), value: value.into() }
}

fn contact(name: &str, audience: Audience, ways: Ways) -> Contact {
    Contact { id: Uuid::now_v7(), audience, name: name.into(), about: String::new(), birthday: None, ways }
}

async fn names(session: &Session) -> Vec<String> {
    session.contacts().await.unwrap().contacts.into_iter().map(|contact| contact.name).collect()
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

    // Everybody can change those of the family, and make them private or bring them back.
    anna.save_contact(&Contact { name: "Kari Lund Vik".into(), audience: Audience::Private, ..dentist.clone() })
        .await
        .unwrap();
    assert_eq!(
        (names(&anna).await, names(&emil).await),
        (vec!["Kari Lund Vik".to_owned()], vec!["Dr. Moe".to_owned()])
    );
    anna.save_contact(&dentist).await.unwrap();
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
    assert_eq!((found[0].title.as_str(), &*found[0].kind), ("Kari Lund", "contact"));
    assert!(found[0].text.contains("Work: +47 22 33 44 55"), "{}", found[0].text);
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
    assert_eq!(import(text.clone()).await.unwrap(), counts(2, 0, 0));
    assert_eq!(import(text).await.unwrap(), counts(0, 0, 2));
    assert_eq!(import(card("per holm", "EMAIL:per@holm.example")).await.unwrap(), counts(0, 1, 0));
    let all = emil.contacts().await.unwrap().contacts;
    assert_eq!((all[1].name.as_str(), all[1].ways.phones.len(), all[1].ways.emails.len()), ("Per Holm", 1, 1));
    assert_eq!(refusal(import("Name;Phone".into()).await.unwrap_err()), ProblemCode::Refused);
}
