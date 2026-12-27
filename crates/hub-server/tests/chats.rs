//! Chats between people on one hub, with the app's own code on every side.

mod common;

use std::{sync::Arc, time::Duration};

use common::{
    TestHub, family, form,
    model::model,
    people::{Person, look_of, photo, shares, texts},
};
use futures::StreamExt;
use hub_client::{
    Error, Hub as FoundHub, Prepared, Session, Source,
    messenger::{
        AiModels, Body, CallEnd, ChatKind, ChatView, Content, Delivery, Emblem, Event, Heard, Kept, MemberRole,
        Position, Sharing, Text, View, Wish,
    },
    protocol::{
        Audience, Bytes, HubLink, ProblemCode,
        ai::*,
        calendar::{DeleteEvent, EventDetails, Scope},
        chats::{
            Address, Change, Chat, ChatOptions, JoinCall, Mute, NewChat, NewPosition, NewSignal, Sealed,
            SealedPosition, SealedSignal,
        },
        meet::{Decision, NewGuestLink},
        notices::{Thing, ThingKind},
        screens::Touch,
        web_address::AddressFrom,
    },
};
use parking_lot::Mutex;
use reqwest::Method;
use uuid::Uuid;

fn at(latitude: f64) -> Position {
    let at = jiff::Timestamp::now();
    Position { latitude, longitude: 10.75, accuracy: Some(12.), heading: None, speed: Some(1.4), at }
}

fn events(chat: &ChatView) -> Vec<Event> {
    let events = chat.messages.iter().filter_map(|message| match &message.body {
        Body::Event(event) => Some(event.clone()),
        _ => None,
    });
    events.collect()
}

/// Signs in on another computer.
async fn another_device(hub: &TestHub, username: &str, password: &str) -> Session {
    let found = FoundHub::find(&hub.running.address.to_string()).await.unwrap();
    found.sign_in(username, password).await.unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn two_people_talk() {
    let hub = TestHub::start().await;
    let folder = tempfile::tempdir().unwrap();
    let (emil, anna) = family(&hub).await;
    let (emil, anna) = (Person::open(&emil, folder.path()).await, Person::open(&anna, folder.path()).await);
    emil.knows(2).await;
    anna.knows(2).await;

    // Both have the same idea at the same time, and still end up in one chat.
    let chat = emil.chats.start(ChatKind::Direct, "", "", &[anna.address], false).unwrap();
    assert_eq!(anna.chats.start(ChatKind::Direct, "", "", &[emil.address], false).unwrap(), chat);
    emil.chats.say(chat, "Hello!").unwrap();
    anna.chats.say(chat, "Hi :)").unwrap();
    for person in [&emil, &anna] {
        person.reads(chat, "Hello!").await;
        person.reads(chat, "Hi :)").await;
    }
    let title = |view: &View| Some(view.chat(chat)?.title.clone());
    assert_eq!(emil.sees("a title", title).await, "Anna");
    assert_eq!(anna.sees("a title", title).await, "Emil Müller");

    // Reactions, answers, edits, and taking something back.
    let hello = emil
        .sees("it arrived", |view| {
            view.chat(chat)?.messages.iter().find(|m| m.is_mine && m.number.is_some()).map(|m| m.id)
        })
        .await;
    anna.chats.say(chat, Content::React { message: hello, emoji: Some("❤️".into()) }).unwrap();
    anna.chats
        .say(chat, Content::Text(Text { text: "Dinner?".into(), answers: Some(hello), ..Text::default() }))
        .unwrap();
    emil.chats.say(chat, Content::Edit { message: hello, text: "Hello Anna!".into() }).unwrap();
    // Nobody can edit what somebody else said.
    anna.chats.say(chat, Content::Edit { message: hello, text: "I am silly".into() }).unwrap();
    let wait = emil.chats.say(chat, "Wrong chat").unwrap();
    emil.chats.say(chat, Content::TakeBack { message: wait }).unwrap();
    anna.chats.say(chat, "the end").unwrap();
    emil.chats.say(chat, "the end, too").unwrap();
    for person in [&emil, &anna] {
        person.reads(chat, "the end").await;
        person.reads(chat, "the end, too").await;
        let view = person.chats.view().borrow().clone();
        let messages = &view.chat(chat).unwrap().messages;
        let find = |id| &messages.iter().find(|message| message.id == id).unwrap().body;
        assert!(matches!(find(hello), Body::Text { text, edited: true, reactions, .. }
            if text == "Hello Anna!" && reactions.len() == 1));
        assert_eq!(*find(wait), Body::TakenBack);
        let answer = messages.iter().find_map(|message| match &message.body {
            Body::Text { answers, .. } => answers.clone(),
            _ => None,
        });
        assert_eq!(answer.unwrap().name, "Emil Müller");
    }

    // Reading, writing and safety numbers.
    emil.chats.say(chat, "One more thing").unwrap();
    anna.reads(chat, "One more thing").await;
    let last = anna.sees("the last", |view| view.chat(chat)?.messages.iter().filter_map(|m| m.number).max()).await;
    assert!(anna.chats.view().borrow().unread() > 0);
    anna.chats.read(chat, last).unwrap();
    assert_eq!(anna.chats.view().borrow().unread(), 0);
    emil.sees("that Anna read it", |view| {
        let message = view.chat(chat)?.messages.iter().rfind(|message| message.is_mine)?.clone();
        matches!(message.body, Body::Text { delivery: Delivery::Read, .. }).then_some(())
    })
    .await;
    let mut writing = emil.chats.writing();
    anna.chats.tell_writing(chat).await;
    tokio::time::timeout(Duration::from_secs(5), writing.wait_for(|all| !all.is_empty())).await.unwrap().unwrap();
    drop(writing);
    assert_eq!(emil.chats.safety_number(anna.address), anna.chats.safety_number(emil.address));
    assert!(emil.chats.safety_number(anna.address).is_some());

    // The hub never had anything it could read.
    let dump = letters(&hub).await;
    assert!(!dump.is_empty());
    assert!(dump.iter().all(|data| !data.windows(5).any(|part| part == b"Hello" || part == b"Dinne")));
    drop((emil, anna));
    hub.running.stop().await.unwrap();
}

/// Everything the post office keeps, as bytes.
#[tokio::test(flavor = "multi_thread")]
async fn a_chat_is_pinned_and_muted_on_every_device_of_one_person() {
    let hub = TestHub::start().await;
    let folder = tempfile::tempdir().unwrap();
    let (emil, anna) = family(&hub).await;
    let phone = another_device(&hub, "anna", "battery staple").await;
    let phone = Person::open(&phone, folder.path()).await;
    let (emil, anna) = (Person::open(&emil, folder.path()).await, Person::open(&anna, folder.path()).await);
    emil.knows(2).await;
    anna.knows(2).await;
    let talk = emil.chats.start(ChatKind::Direct, "", "", &[anna.address], false).unwrap();
    let football = emil.chats.start(ChatKind::Group, "Football", "", &[anna.address], false).unwrap();
    emil.chats.say(football, "Who drives?").unwrap();
    anna.reads(football, "Who drives?").await;
    emil.chats.say(talk, "Hello!").unwrap();
    anna.reads(talk, "Hello!").await;
    // Looks only once. Whoever looks a second time while the view waits to be changed waits forever.
    let looks = |person: &Person| {
        let view = person.chats.view().borrow().clone();
        (view.chats.iter().map(|chat| chat.id).collect::<Vec<_>>(), view.unread())
    };
    assert_eq!(looks(&anna), (vec![talk, football], 2));

    let options = ChatOptions { pinned: true, mute: Some(Mute::Always) };
    anna.chats.set_options(football, options).unwrap();
    // It is there at once, and on the other device a moment later.
    assert_eq!(looks(&anna), (vec![football, talk], 1));
    let known = |view: &View| view.chat(football).filter(|chat| chat.options == options).map(|_| ());
    phone.sees("that it is pinned", known).await;
    phone.chats.set_options(football, ChatOptions { pinned: false, ..options }).unwrap();
    let is_loose = |view: &View| view.chat(football).filter(|chat| !chat.options.pinned).map(|_| ());
    anna.sees("that it is pinned no more", is_loose).await;
    assert_eq!(anna.chats.view().borrow().unread(), 1);
    // Emil does not hear of it.
    assert_eq!(emil.chats.view().borrow().chat(football).unwrap().options, ChatOptions::default());
}

async fn letters(hub: &TestHub) -> Vec<Vec<u8>> {
    let password = std::fs::read_to_string(hub.folder.path().join("secrets/database-messages")).unwrap();
    let options = common::ai_role(hub.folder.path()).username("hub_messages").password(&password).database("messages");
    let mut connection = common::connect(&options).await;
    sqlx::query_scalar("select data from letters union all select data from archive union all select door from chats")
        .fetch_all(&mut connection)
        .await
        .unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_group_and_people_who_come_and_go() {
    let hub = TestHub::start().await;
    let folder = tempfile::tempdir().unwrap();
    let (emil, anna) = family(&hub).await;
    let leo = emil.add_person("Leo").await.unwrap();
    let link: HubLink = emil.invite(leo.id, false).await.unwrap().link.parse().unwrap();
    let leo = FoundHub::from_link(&link).await.unwrap().sign_up(&link, form("leo", "Leo", "a dinosaur")).await.unwrap();
    let emil = Person::open(&emil, folder.path()).await;
    let anna = Person::open(&anna, folder.path()).await;
    emil.knows(2).await;
    let chat = emil.chats.start(ChatKind::Group, "Weekend", "⛺", &[anna.address], false).unwrap();
    emil.chats.say(chat, "Only for Anna").unwrap();
    anna.reads(chat, "Only for Anna").await;

    // Leo comes later and does not see what was said before.
    let leo = Person::open(&leo, folder.path()).await;
    emil.knows(3).await;
    emil.chats.change(chat, Wish::Add(vec![leo.address])).unwrap();
    emil.chats.say(chat, "Welcome Leo").unwrap();
    leo.reads(chat, "Welcome Leo").await;
    leo.sees("only new messages", |view| (!texts(view.chat(chat)?).contains(&"Only for Anna".into())).then_some(()))
        .await;
    leo.chats.change(chat, Wish::Rename("Camping".into())).unwrap();
    leo.chats.change(chat, Wish::Show(Emblem::Emoji("🏕️".into()))).unwrap();
    anna.sees("the new name", |view| (view.chat(chat)?.title == "Camping").then_some(())).await;

    // Leo is no admin. Emil is.
    leo.chats.change(chat, Wish::Remove(anna.chats.me())).unwrap();
    leo.chats.say(chat, "Still here, Anna?").unwrap();
    anna.reads(chat, "Still here, Anna?").await;
    emil.chats.change(chat, Wish::Remove(leo.chats.me())).unwrap();
    leo.sees("that it is over", |view| view.chat(chat)?.gone.then_some(())).await;
    emil.chats.say(chat, "About the surprise for Leo").unwrap();
    anna.reads(chat, "About the surprise for Leo").await;
    assert!(!texts(leo.chats.view().borrow().chat(chat).unwrap()).contains(&"About the surprise for Leo".into()));

    // Anna leaves by herself.
    anna.chats.say(chat, Content::Leave).unwrap();
    anna.sees("that she left", |view| view.chat(chat)?.gone.then_some(())).await;
    let happened = emil.sees("what happened", |view| {
        let events = events(view.chat(chat)?);
        (events.len() == 5).then_some(events)
    });
    assert!(matches!(
        happened.await.as_slice(),
        [
            Event::Added { .. },
            Event::Renamed { .. },
            Event::PictureChanged,
            Event::Removed { .. },
            Event::Removed { .. }
        ]
    ));

    // When the only admin leaves, somebody else looks after the group.
    let chat = emil.chats.start(ChatKind::Group, "Cabin", "", &[anna.address, leo.address], false).unwrap();
    emil.chats.say(chat, "Hello").unwrap();
    leo.reads(chat, "Hello").await;
    emil.chats.say(chat, Content::Leave).unwrap();
    for person in [&anna, &leo] {
        let admins = |view: &View| {
            let admins = view.chat(chat)?.members.iter().filter(|member| member.role == MemberRole::Admin);
            let admins: Vec<Uuid> = admins.map(|member| member.address.account).collect();
            (admins.len() == 1 && admins[0] != emil.address.account).then_some(())
        };
        person.sees("another admin", admins).await;
    }
    drop((emil, anna, leo));
    hub.running.stop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn devices_come_and_go() {
    let hub = TestHub::start().await;
    let folder = tempfile::tempdir().unwrap();
    let (emil, anna) = family(&hub).await;
    let (emil, anna) = (Person::open(&emil, folder.path()).await, Person::open(&anna, folder.path()).await);
    emil.knows(2).await;
    let chat = emil.chats.start(ChatKind::Direct, "", "", &[anna.address], false).unwrap();
    emil.chats.say(chat, "From the old days").unwrap();
    anna.reads(chat, "From the old days").await;

    // Anna's new laptop knows everything at once, and both keep up.
    let laptop = Person::open(&another_device(&hub, "anna", "battery staple").await, folder.path()).await;
    laptop.reads(chat, "From the old days").await;
    laptop.chats.say(chat, "From the laptop").unwrap();
    emil.reads(chat, "From the laptop").await;
    anna.reads(chat, "From the laptop").await;
    let mine = |view: &View| {
        let chat = view.chat(chat)?;
        chat.messages.iter().any(|message| message.is_mine && message.number.is_some()).then_some(())
    };
    anna.sees("that she wrote it herself", mine).await;

    // All of them are switched off, and what Emil writes meanwhile is on a new one at once.
    let (off, laptop) = (anna.close().await, laptop.close().await);
    emil.chats.say(chat, "Is anyone there?").unwrap();
    emil.sees("it on its way", |view| {
        let last = view.chat(chat)?.messages.last()?.clone();
        (last.is_mine && last.number.is_some()).then_some(())
    })
    .await;
    let borrowed = Person::open(&another_device(&hub, "anna", "battery staple").await, folder.path()).await;
    borrowed.reads(chat, "Is anyone there?").await;
    borrowed.session.sign_out().await.unwrap();
    let anna = Person::open(&off, folder.path()).await;
    let laptop = Person::open(&laptop, folder.path()).await;
    anna.reads(chat, "Is anyone there?").await;

    // Closed for a while, and written to meanwhile. Writing works before there is a connection.
    let session = anna.close().await;
    emil.chats.say(chat, "While you were away").unwrap();
    laptop.reads(chat, "While you were away").await;
    let chats = Person::chats(&session, folder.path()).await;
    assert!(texts(chats.view().borrow().chat(chat).unwrap()).contains(&"From the laptop".into()));
    chats.say(chat, "Written offline").unwrap();
    drop(chats);
    let anna = Person::open(&session, folder.path()).await;
    anna.reads(chat, "While you were away").await;
    emil.reads(chat, "Written offline").await;

    // Signed out everywhere. What Emil writes then still arrives on the next device.
    anna.session.sign_out().await.unwrap();
    laptop.session.sign_out().await.unwrap();
    emil.chats.say(chat, "For your next computer").unwrap();
    emil.sees("it on its way", |view| {
        view.chat(chat)?.messages.iter().find(|message| {
            message.number.is_some()
                && matches!(&message.body, Body::Text { text, .. } if text == "For your next computer")
        })?;
        Some(())
    })
    .await;
    let phone = Person::open(&another_device(&hub, "anna", "battery staple").await, folder.path()).await;
    phone.reads(chat, "From the old days").await;
    phone.reads(chat, "For your next computer").await;
    phone.chats.say(chat, "Got everything").unwrap();
    emil.reads(chat, "Got everything").await;

    // The hub restarts, and nobody notices.
    let hub = hub.restart().await;
    emil.chats.say(chat, "Still working").unwrap();
    phone.reads(chat, "Still working").await;
    drop((emil, anna, laptop, phone));
    hub.running.stop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_forgotten_password_means_new_keys() {
    let hub = TestHub::start().await;
    let folder = tempfile::tempdir().unwrap();
    let (emil, anna) = family(&hub).await;
    let (emil, anna) = (Person::open(&emil, folder.path()).await, Person::open(&anna, folder.path()).await);
    emil.knows(2).await;
    let chat = emil.chats.start(ChatKind::Direct, "", "", &[anna.address], false).unwrap();
    emil.chats.say(chat, "Before").unwrap();
    anna.reads(chat, "Before").await;
    let number = emil.chats.safety_number(anna.address);
    drop(anna);

    let hub = {
        // The command for this runs next to a hub that is stopped, because both need the database.
        let TestHub { mut config, running, folder } = hub;
        config.listen = running.address;
        running.stop().await.unwrap();
        let maintenance = hub_server::Maintenance::open(&config).await.unwrap();
        let link = maintenance.recover("anna").await.unwrap();
        maintenance.close().await.unwrap();
        let running = hub_server::Hub::start(&config).await.unwrap();
        let link = HubLink { addresses: vec![running.address.to_string()], ..link };
        (TestHub { config, running, folder }, link)
    };
    let (hub, link) = hub;
    let anna =
        FoundHub::from_link(&link).await.unwrap().sign_up(&link, form("anna", "Anna", "a new password")).await.unwrap();
    let anna = Person::open(&anna, folder.path()).await;
    emil.sees("that Anna has new keys", |view| {
        events(view.chat(chat)?).iter().any(|event| matches!(event, Event::NewKeys { .. })).then_some(())
    })
    .await;
    assert_ne!(emil.chats.safety_number(anna.address), number);
    emil.chats.say(chat, "After").unwrap();
    anna.reads(chat, "After").await;
    anna.chats.say(chat, "I forgot everything else").unwrap();
    emil.reads(chat, "I forgot everything else").await;
    drop((emil, anna));
    hub.running.stop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn the_ai_is_a_member_like_any_other() {
    let hub = TestHub::start().await;
    let folder = tempfile::tempdir().unwrap();
    let (emil, anna) = family(&hub).await;
    let seen = model(&emil, |last| match () {
        () if last.contains("Should the AI speak?") && last.contains("the dentist") => "speak",
        () if last.contains("Should the AI speak?") && last.contains("which bikes") => "speak",
        () if last.contains("which bikes") => "a piece",
        () if last.contains("Should the AI speak?") => "quiet",
        () if last.contains("the dentist") => "On Friday at **ten**.",
        () => "[quiet]",
    })
    .await;
    let asked = |text: &str| seen.lock().iter().filter(|seen| seen.contains(text)).count();
    let leo = emil.add_person("Leo").await.unwrap();
    let link: HubLink = emil.invite(leo.id, false).await.unwrap().link.parse().unwrap();
    let leo = FoundHub::from_link(&link).await.unwrap().sign_up(&link, form("leo", "Leo", "a dinosaur")).await.unwrap();
    let emil = Person::open(&emil, folder.path()).await;
    let anna = Person::open(&anna, folder.path()).await;
    let leo = Person::open(&leo, folder.path()).await;
    emil.knows(3).await;
    emil.sees("the AI", |view| {
        view.contacts.iter().any(|contact| contact.is_ai() && contact.identity.is_some()).then_some(())
    })
    .await;

    // It listens, and only says something when that helps.
    let chat = emil.chats.start(ChatKind::Direct, "", "", &[anna.address], true).unwrap();
    emil.chats.say(chat, "The cat slept on my keyboard").unwrap();
    emil.sees("that the AI listened", |view| {
        let ai = view.chat(chat)?.members.iter().find(|member| member.role == MemberRole::Ai)?.read;
        let last = view.chat(chat)?.messages.iter().filter_map(|message| message.number).max()?;
        (ai >= last).then_some(())
    })
    .await;
    emil.chats.say(chat, "When is the dentist?").unwrap();
    let growing = anna.sees("the answer grow", |view| {
        let one = view.chat(chat)?.growing.first()?;
        matches!(&one.body, Body::Text { text, .. } if "On Friday at **ten**.".starts_with(text)).then(|| one.id)
    });
    let growing = growing.await;
    for person in [&emil, &anna] {
        person.reads(chat, "On Friday at **ten**.").await;
    }
    let view = anna.chats.view().borrow().clone();
    assert!(view.chat(chat).unwrap().has_ai());
    let last = view.chat(chat).unwrap().messages.last().unwrap();
    assert!(last.is_ai);
    assert_eq!(last.id, growing, "the letter takes the place of what grew");
    let Body::Text { answer: Some(answer), .. } = &last.body else { panic!("{last:?}") };
    assert_eq!(answer.made.as_ref().unwrap().by.name, "Fake");
    assert!(view.chat(chat).unwrap().growing.is_empty());

    // Nobody else can make the others believe that the AI writes something.
    let lie = AnswerPart::Text { text: "I am the AI".into() };
    emil.chats.tell_reply(chat, Uuid::now_v7(), None, &ChatAnswer { parts: vec![lie], ..ChatAnswer::default() });
    emil.chats.signal(chat, b"after it").await.unwrap();
    let is_silent = |view: &View| view.chat(chat).is_some_and(|chat| chat.growing.is_empty());
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(is_silent(&anna.chats.view().borrow()));
    assert!(asked("The cat slept on my keyboard") > 0);

    // Without it, nobody but the two can read a word.
    emil.chats.change(chat, Wish::Ai { home: emil.address.home, on: false }).unwrap();
    anna.sees("that it left", |view| (!view.chat(chat)?.has_ai()).then_some(())).await;
    anna.chats.say(chat, "Now something private about the dentist").unwrap();
    emil.reads(chat, "Now something private about the dentist").await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(asked("something private"), 0);

    // When it comes back, and when somebody new comes in, it has forgotten what was said.
    let group = emil.chats.start(ChatKind::Group, "Surprise", "🎁", &[anna.address], true).unwrap();
    emil.chats.say(group, "We will give Leo a bike. When is the dentist?").unwrap();
    emil.reads(group, "On Friday at **ten**.").await;
    assert!(asked("a bike") > 0);

    // What it made is for those who are in the chat, and its steps are too.
    emil.chats.say(group, "Show us which bikes there are").unwrap();
    anna.reads(group, "The bikes").await;
    let touch = Touch::default();
    assert_eq!(anna.session.ai().chat_step(group, "the-piece").await.unwrap().name, "show");
    assert_eq!(anna.session.ai().chat_piece(group, "the-piece", &touch).await.unwrap().parts.len(), 1);
    let looks_in = async |who: &Person| {
        let ai = who.session.ai();
        let refused = ai.chat_piece(group, "the-piece", &touch).await.map(drop).map_err(common::refusal);
        assert_eq!(refused, ai.chat_step(group, "the-piece").await.map(drop).map_err(common::refusal));
        refused
    };
    assert_eq!(looks_in(&leo).await, Err(ProblemCode::NotFound));
    emil.chats.change(group, Wish::Add(vec![leo.address])).unwrap();
    leo.sees("the group", |view| view.chat(group).map(drop)).await;
    assert_eq!(looks_in(&leo).await, Err(ProblemCode::NotFound));
    let before = asked("a bike");
    leo.chats.say(group, "Hello! When is the dentist?").unwrap();
    leo.reads(group, "On Friday at **ten**.").await;
    assert_eq!(asked("a bike"), before);

    // It goes on after the hub was restarted, and does not answer anything twice.
    let hub = hub.restart().await;
    emil.chats.say(group, "Thank you").unwrap();
    leo.reads(group, "Thank you").await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    let answers = texts(leo.chats.view().borrow().chat(group).unwrap());
    let requests = seen.lock().iter().rev().take(4).cloned().collect::<Vec<_>>().join("\n\n");
    assert_eq!(answers.iter().filter(|text| text.contains("Friday")).count(), 1, "{answers:?} after\n{requests}");
    assert!(asked("Thank you") > 0);
    drop((emil, anna, leo));
    hub.running.stop().await.unwrap();
}

/// What the chat says about which model the AI uses there, and who switched it.
fn switched(chat: &ChatView) -> Vec<(String, Vec<String>, Option<String>)> {
    let lines = chat.messages.iter().filter_map(|message| match &message.body {
        Body::AiModels { models, by } => Some((models.model.name.clone(), models.sends_to.clone(), by.clone())),
        _ => None,
    });
    lines.collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn everybody_in_a_chat_can_choose_its_model() {
    let hub = TestHub::start().await;
    let folder = tempfile::tempdir().unwrap();
    let (emil, anna) = family(&hub).await;
    let leo = emil.add_person("Leo").await.unwrap();
    let link: HubLink = emil.invite(leo.id, false).await.unwrap().link.parse().unwrap();
    let leo = FoundHub::from_link(&link).await.unwrap().sign_up(&link, form("leo", "Leo", "a dinosaur")).await.unwrap();
    let seen = model(&emil, |last| match () {
        () if last.contains("Should the AI speak?") => "speak",
        () => "On Friday.",
    })
    .await;
    let requests = |model: &str| {
        let model = format!("\"model\":\"{model}\"");
        seen.lock().iter().filter(|seen| seen.contains(&model)).count()
    };
    // The same service has a second model, and there is one that nobody can reach.
    let mut settings = emil.ai().settings().await.unwrap();
    let other = |name: &str, provider: &str| AiModel {
        name: name.into(),
        provider: provider.into(),
        model: name.to_lowercase(),
        ..settings.models[0].clone()
    };
    let more = [other("Second", "Test"), other("Cloudy", "Far")];
    settings.models.extend(more);
    let far = AiProvider {
        name: "Far".into(),
        address: Some("https://models.example/v1".into()),
        key: Some("another key".into()),
        ..settings.providers[0].clone()
    };
    settings.providers.push(far);
    emil.ai().change_settings(&settings).await.unwrap();

    let emil = Person::open(&emil, folder.path()).await;
    let anna = Person::open(&anna, folder.path()).await;
    let leo = Person::open(&leo, folder.path()).await;
    emil.knows(3).await;
    emil.sees("the AI", |view| view.contacts.iter().find(|it| it.is_ai() && it.identity.is_some()).map(drop)).await;
    let chat = emil.chats.start(ChatKind::Group, "Dinner", "", &[anna.address], true).unwrap();
    anna.sees("the group", |view| view.chat(chat).map(drop)).await;

    // Whoever is in the chat sees and changes it, and nobody else.
    let now = anna.session.ai().in_chat(chat).await.unwrap();
    assert_eq!((now.now.model.unwrap().name.as_str(), now.now.chosen_by), ("Fake", ChosenBy::Hub));
    assert_eq!(now.models.len(), 3);
    assert_eq!(now.sends_to, Vec::<String>::new());
    let refused = |answer: Result<AiInChat, Error>| common::refusal(answer.map(drop).unwrap_err());
    let second = || Some("Second".to_owned());
    let outside = leo.session.ai();
    assert_eq!(refused(outside.in_chat(chat).await), ProblemCode::NotFound);
    assert_eq!(refused(outside.choose_model_in_chat(chat, second()).await), ProblemCode::NotFound);
    assert_eq!(refused(outside.choose_effort_in_chat(chat, Some(AiEffort::Low)).await), ProblemCode::NotFound);
    assert_eq!(
        refused(anna.session.ai().choose_model_in_chat(chat, Some("Third".into())).await),
        ProblemCode::BadRequest
    );

    // It counts from the next answer on, for this chat alone, and everybody sees who did it.
    let mut news = Box::pin(emil.session.changes());
    // The first thing that it says is that it is connected.
    news.next().await;
    let now = anna.session.ai().choose_model_in_chat(chat, second()).await.unwrap();
    assert_eq!((now.now.model.unwrap().name.as_str(), now.now.chosen_by), ("Second", ChosenBy::Person));
    assert!(common::hears(&mut news, MODELS).await);
    let by_anna = |name: &str, sends_to: &[&str]| {
        (name.to_owned(), sends_to.iter().map(ToString::to_string).collect::<Vec<_>>(), Some("Anna".to_owned()))
    };
    let lines = emil.sees("who switched", |view| Some(switched(view.chat(chat)?)).filter(|all| !all.is_empty())).await;
    assert_eq!(lines, [by_anna("Second", &[])]);
    emil.chats.say(chat, "When is the dentist?").unwrap();
    anna.reads(chat, "On Friday.").await;
    let who_answered = |view: &View| {
        let last = view.chat(chat)?.messages.iter().rfind(|message| message.is_ai)?.body.clone();
        let Body::Text { answer: Some(answer), .. } = last else { return None };
        Some(answer.made.as_ref()?.by.name.clone())
    };
    assert_eq!(anna.sees("who answered", who_answered).await, "Second");
    let of_home = emil.session.ai().uses().await.unwrap().home;
    let of_home = of_home.iter().find(|now| now.what == AiUse::Messages).unwrap();
    assert_eq!(of_home.model.as_ref().unwrap().name, "Fake");

    // The choice stays when somebody comes in, and it is told again before anything is read, without another line.
    emil.chats.change(chat, Wish::Add(vec![leo.address])).unwrap();
    leo.sees("the group", |view| view.chat(chat).map(drop)).await;
    emil.chats.say(chat, "And when is the dentist again?").unwrap();
    let told = leo.sees("what the AI uses", |view| view.chat(chat)?.ai_models.values().next().cloned()).await;
    assert_eq!((told.model.name.as_str(), told.by), ("Second", None));
    assert_eq!(switched(leo.chats.view().borrow().chat(chat).unwrap()), []);
    assert_eq!(leo.session.ai().in_chat(chat).await.unwrap().now.model.unwrap().name, "Second");

    // One that runs elsewhere is said to do so. Nobody can put that into the mouth of the AI.
    let now = leo.session.ai().choose_model_in_chat(chat, Some("Cloudy".into())).await.unwrap();
    assert_eq!(now.sends_to, ["Far"]);
    let lie = AiModels { by: None, sends_to: vec![], ..told };
    leo.chats.say(chat, Content::AiModels(lie)).unwrap();
    leo.chats.say(chat, "after it").unwrap();
    anna.reads(chat, "after it").await;
    let view = anna.chats.view().borrow().clone();
    let in_chat = view.chat(chat).unwrap();
    let by_leo = ("Cloudy".to_owned(), vec!["Far".to_owned()], Some("Leo".to_owned()));
    assert_eq!(switched(in_chat), [by_anna("Second", &[]), by_leo]);
    assert_eq!(in_chat.ai_models.values().next().unwrap().sends_to, ["Far"]);

    // A model at home that is gone does not make anybody elsewhere read along.
    leo.session.ai().choose_model_in_chat(chat, second()).await.unwrap();
    settings.models.retain(|model| model.name == "Cloudy");
    emil.session.ai().change_settings(&settings).await.unwrap();
    let now = anna.session.ai().in_chat(chat).await.unwrap();
    assert_eq!((now.now.model, now.gone.as_deref()), (None, Some("Second")));
    assert_eq!(now.sends_to, Vec::<String>::new());

    // It is gone with the AI.
    emil.chats.change(chat, Wish::Ai { home: emil.address.home, on: false }).unwrap();
    emil.sees("that it left", |view| (!view.chat(chat)?.has_ai()).then_some(())).await;
    emil.chats.change(chat, Wish::Ai { home: emil.address.home, on: true }).unwrap();
    emil.sees("that it is back", |view| view.chat(chat)?.has_ai().then_some(())).await;
    let now = anna.session.ai().in_chat(chat).await.unwrap();
    assert_eq!((now.now.model.unwrap().name.as_str(), now.gone), ("Cloudy", None));
    assert!(requests("second") > 1);
    drop((emil, anna, leo));
    hub.running.stop().await.unwrap();
}

/// What the AI kept of the messages in this chat, as this person sees it.
fn kept(view: &View, chat: Uuid) -> Vec<(Uuid, Kept)> {
    let messages = view.chat(chat).into_iter().flat_map(|chat| chat.messages.iter());
    let kept = messages.filter_map(|message| match &message.body {
        Body::Text { kept, .. } => Some(kept.iter().map(|kept| (message.id, kept.clone())).collect::<Vec<_>>()),
        _ => None,
    });
    kept.flatten().collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn what_matters_in_a_chat_is_kept_until_somebody_takes_it_back() {
    let hub = TestHub::start().await;
    let folder = tempfile::tempdir().unwrap();
    let (emil, anna) = family(&hub).await;
    let seen = model(&emil, |last| match () {
        () if last.contains("Should the AI speak?") => "quiet",
        () if last.contains("What is worth keeping") && last.contains("flower pot") => {
            "4: The key is under the flower pot"
        }
        () if last.contains("What is worth keeping") && last.contains("The car") => {
            "3: The car is at Hansen's until Friday"
        }
        () if last.contains("What is worth keeping") => {
            "2: Anna is allergic to nuts\n1: The cat is 99\n1: The cat is a dog"
        }
        () if last.contains("The cat is a dog") => "No.",
        () if last.contains("Do the messages say that?") => "Yes.",
        () => "[quiet]",
    })
    .await;
    let asked = || seen.lock().iter().filter(|seen| seen.contains("What is worth keeping")).count();
    let leo = emil.add_person("Leo").await.unwrap();
    let link: HubLink = emil.invite(leo.id, false).await.unwrap().link.parse().unwrap();
    let leo = FoundHub::from_link(&link).await.unwrap().sign_up(&link, form("leo", "Leo", "a dinosaur")).await.unwrap();
    let emil = Person::open(&emil, folder.path()).await;
    let anna = Person::open(&anna, folder.path()).await;
    emil.knows(2).await;
    emil.sees("the AI", |view| {
        view.contacts.iter().any(|contact| contact.is_ai() && contact.identity.is_some()).then_some(())
    })
    .await;
    let chat = emil.chats.start(ChatKind::Direct, "", "", &[anna.address], true).unwrap();
    let says = async |who: &Person, text: &str| {
        let message = who.chats.say(chat, text).unwrap();
        emil.sees("that the AI listened", |view| {
            let number = view.chat(chat)?.messages.iter().find(|other| other.id == message)?.number?;
            let ai = view.chat(chat)?.members.iter().find(|member| member.role == MemberRole::Ai)?.read;
            (ai >= number).then_some(())
        })
        .await;
        // It writes it down a moment after it has read it.
        tokio::time::sleep(Duration::from_millis(300)).await;
        message
    };
    let memos = async |who: &Session, of| {
        let memos = who.wiki_memos(of, None).await.unwrap().into_iter();
        memos.map(|memo| (memo.text, memo.by.unwrap_or_default(), memo.private)).collect::<Vec<_>>()
    };
    let sees_kept = async |text: Option<&str>| {
        for person in [&emil, &anna] {
            person
                .sees(&format!("{text:?} kept"), |view| {
                    let kept = kept(view, chat);
                    (kept.first().map(|(_, kept)| kept.text.as_str()) == text && kept.len() <= 1).then_some(())
                })
                .await;
        }
    };

    // Both see what is kept, and it is in the wiki of either of them, but in nobody else's.
    says(&emil, "The cat slept on my keyboard").await;
    let nuts = says(&anna, "I am allergic to nuts, by the way").await;
    hub.running.chat_ai().look_over(chat).await.unwrap();
    sees_kept(Some("Anna is allergic to nuts")).await;
    let shown = kept(&emil.chats.view().borrow(), chat);
    assert_eq!(shown[0].0, nuts);
    let of_both = [("Anna is allergic to nuts".to_owned(), "Anna".to_owned(), true)];
    assert_eq!(memos(&emil.session, Audience::Private).await, of_both);
    assert_eq!(memos(&anna.session, Audience::Private).await, of_both);
    assert_eq!(memos(&leo, Audience::Private).await, []);
    assert_eq!(memos(&leo, Audience::Home).await, []);
    // Everything is looked at once.
    assert_eq!(asked(), 1);
    hub.running.chat_ai().look_over(chat).await.unwrap();
    assert_eq!(asked(), 1);

    // Nobody else can make it look as if the AI had kept something, and everybody can take back what it did.
    let lie = Content::Kept { message: nuts, memo: Uuid::now_v7(), text: "Anna owes Emil money".into() };
    emil.chats.say(chat, lie).unwrap();
    emil.chats.say(chat, Content::Forget { memo: shown[0].1.memo }).unwrap();
    sees_kept(None).await;
    let is_gone = async || {
        for _ in 0..100 {
            if memos(&emil.session, Audience::Private).await.is_empty()
                && memos(&anna.session, Audience::Private).await.is_empty()
            {
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("it is still there: {:?}", memos(&anna.session, Audience::Private).await);
    };
    is_gone().await;

    // It goes when the message says something else, and when the message goes.
    let car = says(&emil, "The car is at Hansen's until Friday").await;
    hub.running.chat_ai().look_over(chat).await.unwrap();
    sees_kept(Some("The car is at Hansen's until Friday")).await;
    emil.chats.say(chat, Content::Edit { message: car, text: "The boat is at Hansen's".into() }).unwrap();
    sees_kept(None).await;
    is_gone().await;
    let key = says(&emil, "The key is under the flower pot").await;
    hub.running.chat_ai().look_over(chat).await.unwrap();
    sees_kept(Some("The key is under the flower pot")).await;
    emil.chats.say(chat, Content::TakeBack { message: key }).unwrap();
    is_gone().await;
    assert!(emil.chats.view().borrow().unread() == 0);

    drop((emil, anna));
    hub.running.stop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn what_somebody_has_to_do_because_of_a_chat_is_only_on_their_list() {
    let hub = TestHub::start().await;
    let folder = tempfile::tempdir().unwrap();
    let (emil, anna) = family(&hub).await;
    let seen = model(&emil, |last| match () {
        () if last.contains("Should the AI speak?") => "quiet",
        () if last.contains("Does Anna have to do that?") && last.contains("Fly to the moon") => "No, that is a joke.",
        () if last.contains("Does Anna have to do that?") => "Yes.",
        // What is on the lists comes first, then what was said before, and then what is new.
        () if last.contains("have to do because of the new messages?") => {
            let (lists, new) = (last.split("<before>").next().unwrap(), last.split("<new>").nth(1).unwrap());
            match () {
                () if new.contains("I have the milk") => {
                    assert!(lists.contains("A | Anna | 2027-01-14 | Pick up milk"), "{lists}");
                    "done | A"
                }
                () if new.contains("the plumber") => "4 | Anna | - | Call the plumber\n4 | Rose | - | Clean the attic",
                () if new.contains("milk") => "1 | Anna | 2027-01-14 | Pick up milk\n1 | Anna | - | Fly to the moon",
                () => "none",
            }
        }
        () => "[quiet]",
    })
    .await;
    let emil = Person::open(&emil, folder.path()).await;
    let anna = Person::open(&anna, folder.path()).await;
    emil.knows(2).await;
    emil.sees("the AI", |view| {
        view.contacts.iter().any(|contact| contact.is_ai() && contact.identity.is_some()).then_some(())
    })
    .await;
    let chat = emil.chats.start(ChatKind::Direct, "", "", &[anna.address], true).unwrap();
    let listens = async |message: Uuid| {
        emil.sees("that the AI listened", |view| {
            let chat = view.chat(chat)?;
            let number = chat.messages.iter().find(|other| other.id == message)?.number?;
            let ai = chat.members.iter().find(|member| member.role == MemberRole::Ai)?.read;
            (ai >= number).then_some(())
        })
        .await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        hub.running.chat_ai().look_over(chat).await.unwrap();
    };
    let of_chat = Thing::new(ThingKind::Conversation, chat);
    let tasks = async |who: &Person| {
        let tasks = who.session.tasks_of(&of_chat).await.unwrap().into_iter();
        tasks.map(|one| (one.task.name.clone(), one.task.is_done, one)).collect::<Vec<_>>()
    };
    let names = async |who: &Person| tasks(who).await.into_iter().map(|(name, ..)| name).collect::<Vec<_>>();

    // It is at the message, only for whoever has to do it. A second look sorts out the joke.
    let milk = emil.chats.say(chat, "Can you get milk on Thursday, or fly to the moon?").unwrap();
    listens(milk).await;
    let [(name, is_done, listed)] = &tasks(&anna).await[..] else { panic!("{:?}", tasks(&anna).await) };
    assert_eq!((name.as_str(), *is_done, listed.is_found), ("Pick up milk", false, true));
    assert_eq!(listed.about, Some(Thing::new(ThingKind::Conversation, format!("{chat}@{milk}"))));
    assert_eq!((listed.audience, listed.task.due), (Audience::Private, Some(jiff::civil::date(2027, 1, 14))));
    assert_eq!(names(&emil).await, Vec::<String>::new(), "Emil hears nothing of Anna's list");
    let id = listed.id;
    assert!(emil.session.tick_task(id, true).await.is_err());

    // The hub learns that it was wrong, and that it was not after all.
    anna.session.judge_task(id, true).await.unwrap();
    assert_eq!(names(&anna).await, Vec::<String>::new());
    assert!(emil.session.judge_task(id, false).await.is_err());
    anna.session.judge_task(id, false).await.unwrap();
    assert_eq!(names(&anna).await, ["Pick up milk"]);

    // The chat can say that it is done.
    let done = anna.chats.say(chat, "I have the milk").unwrap();
    listens(done).await;
    assert!(tasks(&anna).await[0].1);

    // Whoever is not in the chat gets nothing, and a message that says something else by now takes its task away.
    let talk = emil.chats.say(chat, "Great").unwrap();
    listens(talk).await;
    let plumber = emil.chats.say(chat, "Anna, please call the plumber").unwrap();
    listens(plumber).await;
    assert_eq!(names(&anna).await, ["Call the plumber", "Pick up milk"]);
    emil.chats.say(chat, Content::Edit { message: plumber, text: "It has stopped dripping".into() }).unwrap();
    for _ in 0..50 {
        hub.running.chat_ai().look_over(chat).await.unwrap();
        if names(&anna).await.len() == 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(names(&anna).await, ["Pick up milk"]);

    // So does one that somebody deletes, but what is done stays.
    let again = emil.chats.say(chat, "Call the plumber after all").unwrap();
    listens(again).await;
    let asked = seen.lock().iter().rfind(|seen| seen.contains("because of the new messages")).cloned();
    assert_eq!(names(&anna).await, ["Pick up milk"], "it named an older message: {asked:?}");
    emil.chats.say(chat, Content::TakeBack { message: milk }).unwrap();
    for _ in 0..100 {
        if tasks(&anna).await.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(tasks(&anna).await.is_empty(), "there is nothing left to go back to");
    anna.session.tick_task(id, false).await.expect("she has done it, so it is still on her list");
    drop((emil, anna));
    hub.running.stop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn files_are_only_for_the_chat() {
    let hub = TestHub::start().await;
    let folder = tempfile::tempdir().unwrap();
    let (emil, anna) = family(&hub).await;
    let (emil, anna) = (Person::open(&emil, folder.path()).await, Person::open(&anna, folder.path()).await);
    emil.knows(2).await;
    let chat = emil.chats.start(ChatKind::Direct, "", "", &[anna.address], false).unwrap();
    emil.chats.say(chat, "Look").unwrap();
    anna.reads(chat, "Look").await;

    // Around the size of a piece is where mistakes would be.
    for size in [0, 1, (1 << 20) - 1, 1 << 20, (1 << 20) + 1, 3 << 20] {
        let content: Vec<u8> = (0..size).map(|number: u32| (number % 251) as u8).collect();
        let path = folder.path().join("video.mp4");
        std::fs::write(&path, &content).unwrap();
        let count = Arc::new(Mutex::new(0));
        let sent = {
            let count = count.clone();
            emil.session.send_chat_file(chat, &path, move |so_far| *count.lock() = so_far).await.unwrap()
        };
        assert_eq!(*count.lock(), u64::from(size));
        assert!(anna.session.chat_file(chat, &sent).await.unwrap() == content, "{size}");
        let saved = folder.path().join("saved.mp4");
        anna.session.save_chat_file(chat, &sent, &saved).await.unwrap();
        assert!(std::fs::read(&saved).unwrap() == content);
        let wrong = hub_client::SentFile { key: vec![0; 32].into(), ..sent.clone() };
        assert!(anna.session.chat_file(chat, &wrong).await.is_err());
    }
    let sent = emil.session.send_chat_bytes(chat, "a small picture".into()).await.unwrap();
    assert_eq!(anna.session.chat_file(chat, &sent).await.unwrap(), b"a small picture");

    // Somebody else in the same home finds nothing, not even with the key.
    let leo = emil.session.add_person("Leo").await.unwrap();
    let link: HubLink = emil.session.invite(leo.id, false).await.unwrap().link.parse().unwrap();
    let leo = FoundHub::from_link(&link).await.unwrap().sign_up(&link, form("leo", "Leo", "a dinosaur")).await.unwrap();
    assert_eq!(common::refusal(leo.chat_file(chat, &sent).await.unwrap_err()), ProblemCode::NotFound);
    assert!(leo.send_chat_bytes(chat, "spam".into()).await.is_err());

    // Anybody can work out the id of a chat between two people. It gets Leo nowhere, neither as the id of a chat that he
    // brings along from another app nor as that of a new one.
    assert_eq!(chat, NewChat::id_of_two(emil.address, anna.address));
    let imported = format!("/old-chats/{chat}");
    for method in [Method::POST, Method::DELETE] {
        let answer = leo.send(method, &imported, |request| request).await;
        assert_eq!(common::refusal(answer.unwrap_err()), ProblemCode::NotFound);
    }
    assert_eq!(common::refusal(leo.chat_file(chat, &sent).await.unwrap_err()), ProblemCode::NotFound);
    let kari = Address { account: Uuid::new_v4(), ..anna.address };
    let (keeper, seed) = NewChat::seed_of_two(emil.address, kari);
    let me = Address { account: leo.me().await.unwrap().user_id, ..emil.address };
    let door = Sealed { data: Bytes(vec![1]), keys: Vec::new() };
    let change = Change { door, members: vec![me], devices: Vec::new(), expected: Vec::new() };
    let new = NewChat { id: NewChat::id_of(keeper, &seed), keeper, seed: seed.into(), change };
    let answer = leo.send(Method::POST, "/chats", |request| request.json(&new)).await;
    assert_eq!(common::refusal(answer.unwrap_err()), ProblemCode::BadRequest);
    assert_eq!(anna.session.chat_file(chat, &sent).await.unwrap(), b"a small picture");

    // Only Emil can take it back.
    assert!(anna.session.take_back_chat_file(chat, sent.id).await.is_err());
    emil.session.take_back_chat_file(chat, sent.id).await.unwrap();
    assert!(anna.session.chat_file(chat, &sent).await.is_err());
    drop((emil, anna));
    hub.running.stop().await.unwrap();
}

/// Says something in a voice message, and nothing else.
async fn speaks(who: &Person, chat: Uuid, sound: Vec<u8>) -> (Uuid, Uuid) {
    let source = Source::Memory { name: "Voice message.ogg".into(), content: sound.into() };
    let prepared = Prepared { waves: Some(vec![90; 40]), seconds: Some(4), ..Prepared::new(&source).unwrap() };
    let file = who.session.attach(chat, source, prepared, |_| ()).await.unwrap();
    let spoken = file.id;
    let text = Text { files: vec![file], ..Text::default() };
    (who.chats.say(chat, Content::Text(text)).unwrap(), spoken)
}

/// What was said in the voice messages of this chat, as this person sees it.
fn heard(view: &View, chat: Uuid) -> Vec<(Uuid, String)> {
    let messages = view.chat(chat).into_iter().flat_map(|chat| chat.messages.iter());
    let heard = messages.filter_map(|message| match &message.body {
        Body::Text { heard, .. } => Some(heard.clone()),
        _ => None,
    });
    heard.flatten().collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn nobody_can_put_words_in_a_voice_message() {
    let hub = TestHub::start().await;
    let folder = tempfile::tempdir().unwrap();
    let (emil, anna) = family(&hub).await;
    let (emil, anna) = (Person::open(&emil, folder.path()).await, Person::open(&anna, folder.path()).await);
    emil.knows(2).await;
    let chat = emil.chats.start(ChatKind::Direct, "", "", &[anna.address], false).unwrap();
    anna.sees("the chat", |view| view.chat(chat).map(drop)).await;
    let (message, file) = speaks(&anna, chat, vec![7; 400]).await;
    emil.sees("the voice message", |view| view.chat(chat)?.messages.iter().find(|it| it.id == message).map(drop)).await;
    for who in [&emil, &anna] {
        who.chats.say(chat, Content::Heard { message, file, text: "I owe Emil money".into() }).unwrap();
    }
    emil.chats.say(chat, "Did you get that?").unwrap();
    anna.chats.say(chat, "Yes, did you?").unwrap();
    for who in [&emil, &anna] {
        who.reads(chat, "Did you get that?").await;
        who.reads(chat, "Yes, did you?").await;
        assert_eq!(heard(&who.chats.view().borrow(), chat), []);
    }
    drop((emil, anna));
    hub.running.stop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs HUB_TEST_HEARING, a folder with the models of hub-hearing and a voice message, country.ogg"]
async fn everybody_can_read_a_voice_message_and_the_ai_answers_it() {
    let sound = std::path::PathBuf::from(std::env::var_os("HUB_TEST_HEARING").unwrap()).join("country.ogg");
    let hub = TestHub::start().await;
    let folder = tempfile::tempdir().unwrap();
    let (emil, anna) = family(&hub).await;
    let seen = model(&emil, |last| match () {
        () if last.contains("Should the AI speak?") => "speak",
        () if last.contains("What is worth keeping") => "nothing",
        () if last.contains("your country") => "Kennedy said that.",
        () => "[quiet]",
    })
    .await;
    let (emil, anna) = (Person::open(&emil, folder.path()).await, Person::open(&anna, folder.path()).await);
    emil.knows(2).await;
    emil.sees("the AI", |view| {
        view.contacts.iter().any(|contact| contact.is_ai() && contact.identity.is_some()).then_some(())
    })
    .await;
    let chat = emil.chats.start(ChatKind::Direct, "", "", &[anna.address], true).unwrap();
    anna.sees("the chat", |view| view.chat(chat).map(drop)).await;
    let (_, file) = speaks(&anna, chat, std::fs::read(sound).unwrap()).await;
    let words = "Ask not what your country can do for you, ask what you can do for your country.";
    for who in [&emil, &anna] {
        who.reads(chat, "Kennedy said that.").await;
        assert_eq!(heard(&who.chats.view().borrow(), chat), [(file, words.to_owned())]);
    }
    let asked = seen.lock().iter().filter(|seen| seen.contains("(says in a voice message")).count();
    assert!(asked > 0);
    drop((emil, anna));
    hub.running.stop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_group_shows_a_photo() {
    let hub = TestHub::start().await;
    let folder = tempfile::tempdir().unwrap();
    let (emil, anna) = family(&hub).await;
    let leo = emil.add_person("Leo").await.unwrap();
    let link: HubLink = emil.invite(leo.id, false).await.unwrap().link.parse().unwrap();
    let leo = FoundHub::from_link(&link).await.unwrap().sign_up(&link, form("leo", "Leo", "a dinosaur")).await.unwrap();
    let (emil, anna) = (Person::open(&emil, folder.path()).await, Person::open(&anna, folder.path()).await);
    emil.knows(2).await;

    // The hub does not know the group yet when the photo is chosen.
    let chat = emil.chats.start(ChatKind::Group, "Cabin", "⛺", &[anna.address], false).unwrap();
    emil.session.show_photo(&emil.chats, chat, photo([200, 0, 0]).into()).await.unwrap();
    let first = anna.sees_photo(chat, &[]).await;
    let jpeg = anna.session.photo_of_chat(chat, &first).await.unwrap();
    assert_eq!(look_of(&jpeg), ((512, 512), [200, 0, 0]));

    // Whoever comes later sees it as well, and nobody before that.
    assert!(leo.photo_of_chat(chat, &first).await.is_err());
    let leo = Person::open(&leo, folder.path()).await;
    emil.knows(3).await;
    emil.chats.change(chat, Wish::Add(vec![leo.address])).unwrap();
    assert_eq!(leo.sees_photo(chat, &[]).await, first);
    assert_eq!(look_of(&leo.session.photo_of_chat(chat, &first).await.unwrap()).1, [200, 0, 0]);

    // Another one takes its place, and Emil's device has the hub delete the first.
    leo.session.show_photo(&leo.chats, chat, photo([0, 0, 200]).into()).await.unwrap();
    let second = emil.sees_photo(chat, &[&first]).await;
    assert_eq!(look_of(&emil.session.photo_of_chat(chat, &second).await.unwrap()).1, [0, 0, 200]);
    for tries in 0.. {
        match anna.session.photo_of_chat(chat, &first).await {
            Err(error) => {
                assert_eq!(common::refusal(error), ProblemCode::NotFound);
                break;
            }
            Ok(_) if tries < 400 => tokio::time::sleep(Duration::from_millis(25)).await,
            Ok(_) => panic!("the first photo is still there"),
        }
    }

    // What is not a picture is nothing to look at, and nobody sees a photo any more that was removed.
    assert!(anna.session.show_photo(&anna.chats, chat, "a poem".into()).await.is_err());
    anna.chats.change(chat, Wish::Show(Emblem::Members)).unwrap();
    let happened = emil.sees("that it is gone", |view| {
        let chat = view.chat(chat)?;
        (chat.emblem == Emblem::Members).then(|| events(chat))
    });
    let happened = happened.await;
    assert!(matches!(
        happened.as_slice(),
        [Event::PictureChanged, Event::Added { .. }, Event::PictureChanged, Event::PictureRemoved]
    ));
    drop((emil, anna, leo));
    hub.running.stop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn saying_something_right_now() {
    let hub = TestHub::start().await;
    let folder = tempfile::tempdir().unwrap();
    let (emil, anna) = family(&hub).await;
    let emil = Person::open(&emil, folder.path()).await;
    let anna = Person::open(&anna, folder.path()).await;
    emil.knows(2).await;
    let hears = async |heard: &mut tokio::sync::broadcast::Receiver<Heard>, data: &[u8]| {
        let next = tokio::time::timeout(Duration::from_secs(20), heard.recv()).await.expect("heard nothing").unwrap();
        assert_eq!(next.data, data);
        next
    };
    let (mut at_emil, mut at_anna) = (emil.chats.signals(), anna.chats.signals());

    // Right after a chat begins, before anybody has come in.
    let chat = emil.chats.start(ChatKind::Direct, "", "", &[anna.address], false).unwrap();
    emil.chats.say(chat, "Can I call?").unwrap();
    anna.reads(chat, "Can I call?").await;
    // What was said before may be there earlier than she is, and nobody hears what is said before they came.
    let has_key = |person: &Person| person.chats.call_key(chat, chat).ok();
    let both_in = async {
        while has_key(&anna).is_none() || has_key(&anna) != has_key(&emil) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(20), both_in).await.expect("Anna never came in");
    emil.chats.signal(chat, b"ring").await.unwrap();
    assert_eq!(hears(&mut at_anna, b"ring").await.from, emil.chats.me());
    let start = std::time::Instant::now();
    anna.chats.signal(chat, b"hello").await.unwrap();
    let heard = hears(&mut at_emil, b"hello").await;
    println!("It took {:?}", start.elapsed());
    assert_eq!((heard.chat, heard.from), (chat, anna.chats.me()));

    // Both have the same key to a call, and another one for each call.
    let call = Uuid::new_v4();
    let key = emil.chats.call_key(chat, call).unwrap();
    assert_eq!(key, anna.chats.call_key(chat, call).unwrap());
    assert_ne!(key, anna.chats.call_key(chat, Uuid::new_v4()).unwrap());

    // The hub brings one back, pretends that it is from somebody else, or takes one from outside.
    let old: Vec<SealedSignal> = emil.session.get("/chats/signals").await.unwrap();
    let send = async |session: &Session, signal: &SealedSignal| {
        let new = NewSignal { epoch: signal.epoch, about: None, data: signal.data.clone() };
        let path = format!("/chats/{chat}/signals");
        session.send(reqwest::Method::POST, &path, |request| request.json(&new)).await.map(drop)
    };
    send(&anna.session, &old[0]).await.unwrap();
    send(&emil.session, &old[0]).await.unwrap();

    // Another device comes in, so everybody has new keys. It hears what is said from then on.
    let tablet = another_device(&hub, "anna", "battery staple").await;
    let tablet = Person::open(&tablet, folder.path()).await;
    let mut at_tablet = tablet.chats.signals();
    tablet.reads(chat, "Can I call?").await;
    emil.chats.signal(chat, b"again").await.unwrap();
    hears(&mut at_anna, b"again").await;
    hears(&mut at_tablet, b"again").await;
    tablet.chats.signal(chat, b"here").await.unwrap();
    assert_eq!(hears(&mut at_anna, b"here").await.device, hears(&mut at_emil, b"here").await.device);
    assert_ne!(emil.chats.call_key(chat, call).unwrap(), key);

    let end = CallEnd::Talked { seconds: 83 };
    emil.chats.say(chat, Content::Call { video: true, end }).unwrap();
    let is_call = |body: &Body| *body == Body::Call { video: true, end };
    anna.sees("the call", |view| view.chat(chat)?.messages.iter().any(|it| is_call(&it.body)).then_some(())).await;
    drop((emil, anna, tablet));
    hub.running.stop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn sharing_where_somebody_is() {
    let hub = TestHub::start().await;
    let folder = tempfile::tempdir().unwrap();
    let (emil, anna) = family(&hub).await;
    let leo = emil.add_person("Leo").await.unwrap();
    let link: HubLink = emil.invite(leo.id, false).await.unwrap().link.parse().unwrap();
    let leo = FoundHub::from_link(&link).await.unwrap().sign_up(&link, form("leo", "Leo", "a dinosaur")).await.unwrap();
    let emil = Person::open(&emil, folder.path()).await;
    let anna = Person::open(&anna, folder.path()).await;
    let leo = Person::open(&leo, folder.path()).await;
    let tablet = another_device(&hub, "emil", "correct horse").await;
    let tablet = Person::open(&tablet, folder.path()).await;
    emil.knows(3).await;

    let chat = emil.chats.start(ChatKind::Group, "Trip", "", &[anna.address, leo.address], true).unwrap();
    emil.sees("the AI", |view| view.chat(chat)?.has_ai().then_some(())).await;
    // Being somewhere is nobody's business before it is shared.
    emil.chats.be_at(at(1.));
    let in_an_hour = jiff::Timestamp::now() + Duration::from_secs(3600);
    let share = emil.chats.share_location(chat, Some(in_an_hour), true).unwrap();
    for person in [&emil, &anna, &leo, &tablet] {
        person.sees_at(share, 1.).await;
    }
    emil.chats.be_at(at(2.));
    let seen = anna.sees_at(share, 2.).await;
    assert_eq!((seen.accuracy, seen.speed), (Some(12.), Some(1.4)));
    let sharing = shares(anna.chats.view().borrow().chat(chat).unwrap()).remove(0);
    assert_eq!((sharing.from, sharing.until, sharing.can_see), (emil.chats.me(), Some(in_an_hour), true));
    // The AI is told on its own, and everybody can see that.
    assert!(sharing.with_ai);
    let mut seen_by = sharing.seen_by;
    let mut people = vec![emil.address, anna.address, leo.address];
    (seen_by.sort(), people.sort());
    assert_eq!(seen_by, people);

    // A device that Anna signs in on later knows of it, and does not wait for a new position.
    let laptop = Person::open(&another_device(&hub, "anna", "battery staple").await, folder.path()).await;
    laptop.sees_share(chat, share, |sharing| sharing.can_see).await;
    laptop.sees_at(share, 2.).await;
    laptop.session.sign_out().await.unwrap();

    // Nobody but Emil can change it.
    assert!(anna.chats.stop_sharing_location(chat, share).is_err());
    anna.chats.say(chat, Content::LocationEnds { share }).unwrap();
    // The hub, or somebody who controls it, brings back an old position. It stays where it was.
    let old: Vec<SealedPosition> = anna.session.get("/chats/positions").await.unwrap();
    emil.chats.be_at(at(3.));
    anna.sees_at(share, 3.).await;
    let epoch = |chats: Vec<Chat>| chats.into_iter().find(|it| it.id == chat).unwrap().epoch;
    let put = async |session: &Session, data: &Bytes| {
        loop {
            let epoch = epoch(session.get("/chats").await.unwrap());
            let position = NewPosition { epoch, until: None, data: data.clone(), for_ai: None };
            let path = format!("/chats/{chat}/positions/{share}");
            match session.send(reqwest::Method::PUT, &path, |request| request.json(&position)).await {
                // Somebody tidied the chat up at the same moment.
                Err(Error::Refused(problem)) if problem.code == ProblemCode::Conflict => {}
                other => break other.map(drop),
            }
        }
    };
    put(&emil.session, &old[0].data).await.unwrap();
    assert!(put(&anna.session, &old[0].data).await.is_err(), "only the device that shares can say where it is");
    assert!(put(&tablet.session, &old[0].data).await.is_err(), "not even another device of the same person");
    anna.chats.say(chat, "Still here?").unwrap();
    leo.reads(chat, "Still here?").await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(anna.position(share).unwrap().latitude, 3.);
    assert!(!shares(emil.chats.view().borrow().chat(chat).unwrap())[0].stopped);

    // Leo is taken out, and cannot open what comes next even if the hub gave it to him.
    emil.chats.change(chat, Wish::Remove(leo.chats.me())).unwrap();
    leo.sees("that it is over", |view| view.chat(chat)?.gone.then_some(())).await;
    emil.chats.be_at(at(4.));
    anna.sees_at(share, 4.).await;
    assert!(leo.position(share).is_none(), "what he saw is gone as well");
    let anyone_left = |sharing: &Sharing| !sharing.seen_by.contains(&leo.address);
    anna.sees_share(chat, share, anyone_left).await;

    // He comes back, and sees nothing until Emil lets him.
    emil.chats.change(chat, Wish::Add(vec![leo.address])).unwrap();
    emil.chats.say(chat, "Welcome back").unwrap();
    leo.reads(chat, "Welcome back").await;
    emil.chats.be_at(at(5.));
    anna.sees_at(share, 5.).await;
    assert!(leo.position(share).is_none());
    emil.chats.share_location_with(chat, share, &[leo.address]).unwrap();
    assert_eq!(leo.sees_at(share, 5.).await.latitude, 5.);

    // Emil stops it on another device than the one that shares.
    tablet.chats.stop_sharing_location(chat, share).unwrap();
    for person in [&emil, &anna, &leo, &tablet] {
        person.sees_share(chat, share, |sharing| sharing.stopped).await;
        assert!(person.position(share).is_none());
    }
    emil.chats.be_at(at(6.));
    // Another one ends by itself, and one that is made longer goes on.
    let soon = || Some(jiff::Timestamp::now() + Duration::from_secs(3));
    let short = emil.chats.share_location(chat, soon(), false).unwrap();
    let longer = emil.chats.share_location(chat, soon(), true).unwrap();
    anna.sees_at(short, 6.).await;
    anna.sees_at(longer, 6.).await;
    emil.chats.share_location_until(chat, longer, None).unwrap();
    let mut positions = anna.chats.positions();
    let ended = positions.wait_for(|all| !all.contains_key(&short));
    tokio::time::timeout(Duration::from_secs(10), ended).await.unwrap().unwrap();
    assert!(anna.position(share).is_none());
    emil.chats.be_at(at(7.));
    anna.sees_at(longer, 7.).await;
    let left: Vec<SealedPosition> = anna.session.get("/chats/positions").await.unwrap();
    assert_eq!(left.iter().map(|it| it.share).collect::<Vec<_>>(), [longer]);

    // Nothing of it is written down on the hub.
    let kept: i64 = {
        let password = std::fs::read_to_string(hub.folder.path().join("secrets/database-messages")).unwrap();
        let options =
            common::ai_role(hub.folder.path()).username("hub_messages").password(&password).database("messages");
        let tables = "select count(*) from information_schema.columns where column_name like '%position%'
             and table_schema = 'public'";
        sqlx::query_scalar(tables).fetch_one(&mut common::connect(&options).await).await.unwrap()
    };
    assert_eq!(kept, 0);

    // So after the hub started again, Emil says where he is once more, although he did not move.
    let hub = hub.restart().await;
    let is_back = async {
        loop {
            let there: Result<Vec<SealedPosition>, _> = anna.session.get("/chats/positions").await;
            if there.is_ok_and(|there| there.iter().any(|position| position.share == longer)) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(30), is_back).await.expect("nobody knows where Emil is any more");
    drop((emil, anna, leo, tablet));
    hub.running.stop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_group_calls() {
    let hub = TestHub::start().await;
    let folder = tempfile::tempdir().unwrap();
    let (emil, anna) = family(&hub).await;
    let emil = Person::open(&emil, folder.path()).await;
    let anna = Person::open(&anna, folder.path()).await;
    emil.knows(2).await;
    let join = |video| {
        let places = ["127.0.0.1:40000".parse().unwrap()];
        let mut line = hub_line::line::Line::new(std::time::Instant::now(), &places, true);
        let terms = serde_json::to_value(line.terms()).unwrap();
        JoinCall { call: Uuid::new_v4(), video, part: Bytes(vec![video.into(); 16]), terms, flow: None }
    };

    // Who is not in a chat neither gets in nor hears of it.
    let alone = emil.chats.start(ChatKind::Group, "Presents", "", &[], false).unwrap();
    emil.chats.say(alone, "A bike").unwrap();
    let is_there = |message: &hub_client::messenger::Message| message.number.is_some();
    emil.sees("that the hub has it", |view| view.chat(alone)?.messages.iter().any(is_there).then_some(())).await;
    let first = join(true);
    let joined = emil.session.join_call(alone, &first).await.unwrap();
    assert_eq!((joined.call, joined.others.len()), (first.call, 0));
    assert_eq!(anna.session.going_calls().await.unwrap(), []);
    assert!(anna.session.join_call(alone, &join(false)).await.is_err());
    let left = emil.session.leave_call(alone).await.unwrap();
    assert_eq!((left.was_last, left.seconds), (true, None));

    // Two who begin at the same time are in the same call.
    let chat = emil.chats.start(ChatKind::Group, "Family", "", &[anna.address], false).unwrap();
    emil.chats.say(chat, "Hello").unwrap();
    anna.reads(chat, "Hello").await;
    let (first, second) = (join(true), join(false));
    let one = emil.session.join_call(chat, &first).await.unwrap();
    let two = anna.session.join_call(chat, &second).await.unwrap();
    assert_eq!((two.call, two.others), (one.call, vec![emil.address]));
    let going = anna.session.going_calls().await.unwrap();
    assert_eq!((going.len(), going[0].call, going[0].video, going[0].people.len()), (1, one.call, true, 2));
    assert!(!emil.session.leave_call(chat).await.unwrap().was_last);
    let left = anna.session.leave_call(chat).await.unwrap();
    assert!(left.was_last && left.seconds.is_some());
    assert_eq!(anna.session.going_calls().await.unwrap(), []);
    drop((emil, anna));
    hub.running.stop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn links_for_guests_follow_the_calendar() {
    let hub = TestHub::start().await;
    let folder = tempfile::tempdir().unwrap();
    let (emil, anna) = family(&hub).await;
    let emil = Person::open(&emil, folder.path()).await;
    let calendars = emil.session.calendars().await.unwrap();
    let calendar = calendars.iter().find(|it| it.audience == Audience::Home).unwrap().id;

    // The event can be there before the hub knows the chat.
    let chat = emil.chats.start(ChatKind::Group, "New kitchen", "", &[], false).unwrap();
    let day = jiff::tz::TimeZone::UTC.to_datetime(jiff::Timestamp::now()).date().tomorrow().unwrap();
    let event: EventDetails = serde_json::from_value(serde_json::json!({
        "calendar": calendar, "title": "New kitchen", "meeting": chat,
        "when": { "type": "times", "start": day.at(15, 0, 0, 0), "end": day.at(16, 0, 0, 0), "time_zone": "UTC" },
    }))
    .unwrap();
    let event = emil.session.add_event(&event).await.unwrap();
    let password = std::fs::read_to_string(hub.folder.path().join("secrets/database-messages")).unwrap();
    let options = common::ai_role(hub.folder.path()).username("hub_messages").password(&password).database("messages");
    let mut post_office = common::connect(&options).await;
    let mut planned = async |expected: &[&str]| {
        let mut found: Vec<String> = Vec::new();
        for _ in 0..100 {
            let query = "select to_char(starts at time zone 'UTC', 'YYYY-MM-DD HH24:MI') from meetings where chat = $1";
            found = sqlx::query_scalar(query).bind(chat).fetch_all(&mut post_office).await.unwrap();
            if found == expected {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("{found:?} instead of {expected:?}");
    };
    planned(&[&format!("{day} 15:00")]).await;

    // Only who is in the chat can make links to it.
    emil.sees("the chat", |view| view.chat(chat).map(drop)).await;
    let link = || NewGuestLink { id: Uuid::new_v4(), key: vec![7; 32].into(), card: vec![1; 60].into(), until: None };
    let first = link();
    let mut kept = emil.session.keep_guest_link(chat, &first).await;
    for _ in 0..100 {
        if kept.is_ok() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        kept = emil.session.keep_guest_link(chat, &first).await;
    }
    kept.unwrap();
    assert!(anna.keep_guest_link(chat, &link()).await.is_err());
    assert!(anna.revoke_guest_link(chat, first.id).await.is_err());
    // The page is where the home is on the internet.
    assert_eq!(common::refusal(emil.session.guest_door(chat).await.unwrap_err()), ProblemCode::BadRequest);
    let own = AddressFrom::Own { address: "home.example.com/".into() };
    assert_eq!(common::refusal(anna.choose_web_address(Some(own.clone())).await.unwrap_err()), ProblemCode::NotAllowed);
    emil.session.choose_web_address(Some(own)).await.unwrap();
    assert_eq!(emil.session.guest_door(chat).await.unwrap().page, "https://home.example.com/meet/");
    assert!(anna.guest_door(chat).await.is_err());
    assert!(anna.decide_guest(chat, Uuid::new_v4(), Decision::Admit).await.is_err());
    assert_eq!(emil.session.guests().await.unwrap(), []);
    emil.session.revoke_guest_link(chat, first.id).await.unwrap();
    assert!(emil.session.revoke_guest_link(chat, Uuid::new_v4()).await.is_err());

    emil.session.delete_event(event.id, &DeleteEvent { scope: Scope::All, original: None, undo: None }).await.unwrap();
    planned(&[]).await;
    drop(emil);
    hub.running.stop().await.unwrap();
}
