//! Who changed what, for everybody who may know, and the way back.

mod common;

use common::{TestHub, family, hears, refusal};
use futures::StreamExt;
use hub_client::{
    Session,
    protocol::{
        Audience, Changed, ProblemCode,
        changes::{CHANGES, Change, How, Said},
        contacts::{Contact, Way, Ways},
    },
};

fn contact(name: &str, audience: Audience, phone: &str) -> Contact {
    let phones = vec![Way { label: String::new(), value: phone.into() }];
    Contact { audience, name: name.into(), ways: Ways { phones, ..Ways::default() }, ..Contact::new() }
}

/// Whether it is about somebody other than Anna, whom the family has added at the start.
fn is_about_others(change: &&Change) -> bool {
    change.things[0].kind == "person" && change.things[0].name != "Anna"
}

/// Such as `Anna changed Kari Lund`, with the newest first.
async fn told(session: &Session) -> Vec<String> {
    let changes = session.recent_changes(None).await.unwrap().changes;
    let told = |change: &Change| {
        let who = change.by.as_ref().map_or("Nobody", |person| &person.name);
        let thing = &change.things[0];
        let how = match thing.how {
            How::Added => "added",
            How::Changed => "changed",
            How::Deleted => "deleted",
        };
        let undone = if change.undone.is_some() { ", undone" } else { "" };
        format!("{who} {how} {}{undone}", thing.name)
    };
    changes.iter().filter(is_about_others).map(told).collect()
}

async fn names(session: &Session) -> Vec<String> {
    session.contacts().await.unwrap().contacts.into_iter().map(|contact| contact.name).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn everybody_sees_who_changed_what_and_can_undo_it() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let dentist = contact("Kari Lund", Audience::Home, "1");
    emil.save_contact(&dentist).await.unwrap();
    let mut news = emil.changes();
    assert_eq!(news.next().await, Some(Changed::EVERYTHING));
    anna.save_contact(&Contact { id: dentist.id, ..contact("Kari Vik", Audience::Home, "2") }).await.unwrap();
    assert!(hears(&mut news, CHANGES).await);
    anna.save_contact(&contact("Secret", Audience::Private, "3")).await.unwrap();
    anna.remove_contact(dentist.id).await.unwrap();

    let all = ["Anna deleted Kari Vik", "Anna changed Kari Vik", "Emil Müller added Kari Lund"];
    assert_eq!(told(&emil).await, all);
    // What is private is only in the list of whom it belongs to.
    assert_eq!(told(&anna).await, [all[0], "Anna added Secret", all[1], all[2]]);
    let changes = emil.recent_changes(None).await.unwrap().changes;
    let change = changes.iter().find(|change| change.things[0].how == How::Changed).unwrap();
    let field = |name: &str| change.things[0].fields.iter().find(|field| field.name == name).unwrap();
    let text = |text: &str| Some(Said::Text(text.into()));
    assert_eq!((&field("Name").was, &field("Name").became), (&text("Kari Lund"), &text("Kari Vik")));
    assert_eq!((&field("Phone").was, &field("Phone").became), (&text("1"), &text("2")));

    // Anna cannot undo what Emil did, and Emil takes care of the hub.
    let [deleted, .., added] = &changes.iter().filter(is_about_others).collect::<Vec<_>>()[..]
    else {
        panic!("there are three")
    };
    let seen = anna.recent_changes(None).await.unwrap().changes;
    assert!(!seen.iter().find(|change| change.id == added.id).unwrap().can_undo);
    assert_eq!(refusal(anna.undo_change(added.id).await.unwrap_err()), ProblemCode::NotAllowed);
    assert!(deleted.can_undo);
    assert_eq!(emil.undo_change(deleted.id).await.unwrap().stayed, 0);
    assert_eq!(names(&emil).await, ["Kari Vik"]);
    assert_eq!(told(&emil).await, ["Anna deleted Kari Vik, undone", all[1], all[2]]);
    assert_eq!(refusal(emil.undo_change(deleted.id).await.unwrap_err()), ProblemCode::Refused);
    anna.redo_change(deleted.id).await.unwrap();
    assert!(names(&emil).await.is_empty());
    assert_eq!(told(&emil).await, all);

    // Nobody learns about what is private, not even that it is there.
    let secret = anna.recent_changes(None).await.unwrap().changes;
    let secret = secret.iter().find(|change| change.audience == Audience::Private).unwrap().id;
    assert_eq!(refusal(emil.undo_change(secret).await.unwrap_err()), ProblemCode::NotFound);
    anna.undo_change(secret).await.unwrap();
    assert!(names(&anna).await.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn there_can_be_more_than_fit_on_a_page() {
    let hub = TestHub::start().await;
    let emil = common::owner(&hub).await;
    for number in 0..45 {
        emil.save_contact(&contact(&format!("Number {number}"), Audience::Home, "1")).await.unwrap();
    }
    let first = emil.recent_changes(None).await.unwrap();
    assert_eq!((first.changes.len(), first.changes[0].things[0].name.as_str()), (40, "Number 44"));
    let rest = emil.recent_changes(first.next).await.unwrap();
    let names: Vec<_> = rest.changes.iter().map(|change| change.things[0].name.as_str()).collect();
    assert_eq!(names[..5], ["Number 4", "Number 3", "Number 2", "Number 1", "Number 0"]);
    assert_eq!(rest.next, None);
}
