//! The chat that every group at home has, and how it follows the group.

mod common;

use std::time::Duration;

use common::{
    TestHub, family, family_with_leo,
    friends::until,
    people::{Person, texts},
};
use hub_client::{
    Session,
    messenger::{ChatView, GroupView, View, Wish},
    protocol::Circle,
};
use uuid::Uuid;

async fn person(session: &Session) -> Uuid {
    session.me().await.unwrap().person.id
}

fn names(chat: &ChatView) -> Vec<&str> {
    let mut names: Vec<&str> = chat.members.iter().map(|member| member.name.as_str()).collect();
    names.sort_unstable();
    names
}

/// What a chat shows about its group while somebody is in one and not in the other.
fn group(id: Uuid, missing: &[Uuid], waiting: &[Uuid]) -> GroupView {
    GroupView { id, missing: missing.to_vec(), waiting: waiting.to_vec() }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_follows_its_group() {
    let hub = TestHub::start().await;
    let folder = tempfile::tempdir().unwrap();
    let (emil, anna, leo) = family_with_leo(&hub).await;
    let (emil_id, anna_id, leo_id) = (person(&emil).await, person(&anna).await, person(&leo).await);
    let emil = Person::open(&emil, folder.path()).await;
    let anna = Person::open(&anna, folder.path()).await;
    let leo = Person::open(&leo, folder.path()).await;
    emil.knows(3).await;
    anna.knows(3).await;

    let parents = emil.session.add_group("Parents".into(), vec![anna_id]).await.unwrap();
    let chat = emil.chats.start_group(&parents, "🌳", &[], false).unwrap();
    assert_eq!(chat, Circle::chat(parents.id, emil.address.home));
    emil.chats.say(chat, "Only for us").unwrap();
    anna.reads(chat, "Only for us").await;
    // Anna does the same, and it is the same chat.
    let known = anna.session.circles().await.unwrap();
    assert_eq!(anna.chats.start_group(&known[0], "", &[], false).unwrap(), chat);
    for person in [&emil, &anna] {
        person
            .sees("the chat of the group", |view| {
                let chat = view.chat(chat)?;
                (chat.title == "Parents" && chat.group == Some(group(parents.id, &[], &[]))).then_some(())
            })
            .await;
    }

    // The group gets another name and Leo. The hub alone cannot put him into the chat.
    let people = vec![emil_id, anna_id, leo_id];
    emil.session.change_circle(parents.id, "Cabin".into(), people).await.unwrap();
    for person in [&emil, &anna] {
        person
            .sees("that Leo is missing", |view| {
                let chat = view.chat(chat)?;
                let is_missing = chat.group == Some(group(parents.id, &[leo_id], &[]));
                (chat.title == "Cabin" && is_missing && chat.members.len() == 2).then_some(())
            })
            .await;
    }
    assert!(leo.chats.view().borrow().chat(chat).is_none());
    anna.chats.change(chat, Wish::Bring(vec![leo_id])).unwrap();
    anna.chats.say(chat, "Welcome Leo").unwrap();
    leo.reads(chat, "Welcome Leo").await;
    leo.sees("only new messages", |view| (!texts(view.chat(chat)?).contains(&"Only for us".into())).then_some(()))
        .await;

    // Leo leaves the group, and with it the chat.
    leo.session.change_circle(parents.id, "Cabin".into(), vec![emil_id, anna_id]).await.unwrap();
    leo.sees("that the chat is gone", |view| view.chat(chat).is_none().then_some(())).await;
    emil.sees("that Leo left", |view| (view.chat(chat)?.members.len() == 2).then_some(())).await;
    emil.chats.say(chat, "A surprise for Leo").unwrap();
    anna.reads(chat, "A surprise for Leo").await;
    assert!(leo.chats.view().borrow().chat(chat).is_none());

    // Nobody sees the chat of a group that is deleted, and it is back with the group.
    emil.session.delete_circle(parents.id).await.unwrap();
    for person in [&emil, &anna] {
        person.sees("that the chat is gone", |view: &View| view.chat(chat).is_none().then_some(())).await;
    }
    assert_eq!(leo.session.deleted_circles().await.unwrap(), []);
    anna.session.restore_circle(parents.id).await.unwrap();
    for person in [&emil, &anna] {
        person.reads(chat, "A surprise for Leo").await;
    }
    anna.chats.say(chat, "Back again").unwrap();
    emil.reads(chat, "Back again").await;
    emil.sees("both", |view| (names(view.chat(chat)?) == ["Anna", "Emil Müller"]).then_some(())).await;
    drop((emil, anna, leo));
    hub.running.stop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn someone_who_has_not_opened_the_app_comes_in_later() {
    let hub = TestHub::start().await;
    let folder = tempfile::tempdir().unwrap();
    let (emil, anna, leo) = family_with_leo(&hub).await;
    let (anna_id, leo_id) = (person(&anna).await, person(&leo).await);
    let emil = Person::open(&emil, folder.path()).await;
    let anna = Person::open(&anna, folder.path()).await;
    emil.knows(2).await;

    let cabin = emil.session.add_group("Cabin".into(), vec![anna_id, leo_id]).await.unwrap();
    let chat = emil.chats.start_group(&cabin, "", &[], false).unwrap();
    emil.chats.say(chat, "Who brings food?").unwrap();
    anna.reads(chat, "Who brings food?").await;
    let is_waiting = |view: &View| (view.chat(chat)?.group == Some(group(cabin.id, &[], &[leo_id]))).then_some(());
    emil.sees("that Leo is on the way", is_waiting).await;
    anna.sees("that Leo is on the way", is_waiting).await;

    let leo = Person::open(&leo, folder.path()).await;
    leo.sees("the chat", |view| view.chat(chat).filter(|chat| !chat.gone).map(|_| ())).await;
    anna.sees("all three", |view| {
        let chat = view.chat(chat)?;
        (chat.members.len() == 3 && chat.group == Some(group(cabin.id, &[], &[]))).then_some(())
    })
    .await;
    leo.chats.say(chat, "I do").unwrap();
    emil.reads(chat, "I do").await;
    drop((emil, anna, leo));
    hub.running.stop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_group_that_was_made_without_an_app_gets_its_chat() {
    let hub = TestHub::start().await;
    let folder = tempfile::tempdir().unwrap();
    let (emil, anna) = family(&hub).await;
    let anna_id = person(&anna).await;
    // The AI asks the hub in the same way.
    let garden = emil.choose_people(Some("Garden".into()), vec![anna_id]).await.unwrap();
    let anna = Person::open(&anna, folder.path()).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    let chat = Circle::chat(garden.id, anna.address.home);
    assert!(anna.chats.view().borrow().chat(chat).is_none());
    let emil = Person::open(&emil, folder.path()).await;
    for person in [&anna, &emil] {
        person
            .sees("the chat", |view| {
                let chat = view.chat(chat)?;
                (chat.title == "Garden" && names(chat) == ["Anna", "Assistant", "Emil Müller"]).then_some(())
            })
            .await;
    }
    until("the hub to know", || async {
        let known = emil.session.circles().await.unwrap();
        (known.len() == 1 && known[0].name.as_deref() == Some("Garden")).then_some(())
    })
    .await;
    drop((emil, anna));
    hub.running.stop().await.unwrap();
}
