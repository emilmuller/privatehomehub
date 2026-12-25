//! Chats between people of different homes: two or three complete hubs, and the app's own code on every side.

mod common;

use std::time::Duration;

use common::{
    TestHub, family, form,
    people::{Person, look_of, photo, texts},
};
use hub_client::{
    Hub as FoundHub, Prepared, SentFile, Session, Source,
    messenger::{Body, ChatKind, Content, Delivery, Post, Reach, Text, Wish},
    protocol::homes::{HomeState, Homes},
};
use uuid::Uuid;

async fn sees<T>(session: &Session, what: &str, look: impl Fn(&Homes) -> Option<T>) -> T {
    for _ in 0..800 {
        let homes = session.homes().await.unwrap();
        if let Some(found) = look(&homes) {
            return found;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("never saw {what}: {:#?}", session.homes().await)
}

/// Somebody who lives alone and can be found by a home that invites them.
async fn neighbour(username: &str, name: &str, host: &Session, find: Vec<Uuid>) -> (TestHub, Session, Uuid) {
    let hub = TestHub::start().await;
    let link = hub.setup_link();
    let form =
        hub_client::SignUp { hub_name: Some(format!("{name}'s place")), ..form(username, name, "horse correct") };
    let session = FoundHub::from_link(&link).await.unwrap().sign_up(&link, form).await.unwrap();
    let me = session.me().await.unwrap().person.id;
    let invitation = host.invite_home(find).await.unwrap();
    let home = session.connect_home(invitation.link, vec![me]).await.unwrap().id;
    (hub, session, home)
}

async fn is_away(session: &Session) {
    sees(session, "that they are away", |homes| {
        homes.homes.iter().find(|home| matches!(home.state, HomeState::Away { .. })).map(drop)
    })
    .await;
}

/// Until somebody can be written to.
async fn finds(one: &Person, other: &Person) {
    one.sees("someone to write to", |view| {
        view.contacts.iter().find(|it| it.address == other.address && it.identity.is_some()).map(drop)
    })
    .await;
}

async fn sends_file(who: &Person, chat: Uuid, text: &str, content: Vec<u8>) {
    let source = Source::Memory { name: "photo.bin".into(), content: content.into() };
    let prepared = Prepared::new(&source).unwrap();
    let file = who.session.attach(chat, source, prepared, |_| ()).await.unwrap();
    who.chats.say(chat, Content::Text(Text { text: text.into(), answers: None, files: vec![file] })).unwrap();
}

async fn opens_file(who: &Person, chat: Uuid, said: &str) -> Vec<u8> {
    let file = who
        .sees(said, |view| {
            view.chat(chat)?.messages.iter().find_map(|message| match &message.body {
                Body::Text { text, files, .. } if text == said => Some(SentFile::from(files.first()?)),
                _ => None,
            })
        })
        .await;
    who.session.chat_file(chat, &file).await.unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn people_of_two_homes_talk() {
    let folder = tempfile::tempdir().unwrap();
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let emil_person = emil.me().await.unwrap().person.id;
    let (other, kari, _) = neighbour("kari", "Kari", &emil, vec![emil_person]).await;
    let emil = Person::open(&emil, folder.path()).await;
    let anna = Person::open(&anna, folder.path()).await;
    let kari = Person::open(&kari, folder.path()).await;
    finds(&emil, &kari).await;
    finds(&kari, &emil).await;
    let homes = |person: &Person| {
        let view = person.chats.view().borrow().clone();
        view.contacts.iter().filter(|it| !it.is_ai()).map(|it| (it.name.clone(), it.home.clone())).collect::<Vec<_>>()
    };
    // Anna did not let herself be found.
    let the_müllers = "The Müllers".to_owned();
    assert_eq!(homes(&kari), [("Kari".into(), "Kari's place".into()), ("Emil Müller".into(), the_müllers.clone())]);

    // Both have the same idea at the same time, and still end up in one chat.
    let chat = emil.chats.start(ChatKind::Direct, "", "", &[kari.address], false).unwrap();
    assert_eq!(kari.chats.start(ChatKind::Direct, "", "", &[emil.address], false).unwrap(), chat);
    emil.chats.say(chat, "Hello neighbour!").unwrap();
    kari.chats.say(chat, "Hi Emil").unwrap();
    for person in [&emil, &kari] {
        person.reads(chat, "Hello neighbour!").await;
        person.reads(chat, "Hi Emil").await;
    }
    let seen = kari
        .sees("Emil and where he lives", |view| {
            let other = view.chat(chat)?.members.iter().find(|member| !member.is_me)?.clone();
            other.home.clone().map(|home| (other, home, view.chat(chat).unwrap().title.clone()))
        })
        .await;
    assert_eq!((seen.0.reach, seen.1, seen.2.as_str()), (Reach::Here, the_müllers, "Emil Müller"));
    assert_eq!(emil.chats.safety_number(kari.address), kari.chats.safety_number(emil.address));

    // What has been read, who writes, and what only matters now.
    for (one, two) in [(&emil, &kari), (&kari, &emil)] {
        one.chats.say(chat, "Seen?").unwrap();
        let mine = one
            .sees("that it arrived", |view| view.chat(chat)?.messages.iter().rev().find(|m| m.is_mine)?.number)
            .await;
        two.sees("it", |view| view.chat(chat)?.messages.iter().find(|m| m.number == Some(mine)).map(drop)).await;
        two.chats.read(chat, mine).unwrap();
        one.sees("that it was read", |view| {
            let message = view.chat(chat)?.messages.iter().find(|m| m.number == Some(mine))?.clone();
            matches!(message.body, Body::Text { delivery: Delivery::Read, .. }).then_some(())
        })
        .await;
        let mut writing = one.chats.writing();
        two.chats.tell_writing(chat).await;
        let is_writing = writing.wait_for(|all| all.keys().any(|writing| writing.address == two.address));
        tokio::time::timeout(Duration::from_secs(5), is_writing).await.unwrap().unwrap();
        let mut signals = one.chats.signals();
        two.chats.signal(chat, b"ring ring").await.unwrap();
        let heard = tokio::time::timeout(Duration::from_secs(5), signals.recv()).await.unwrap().unwrap();
        assert_eq!((heard.from, heard.data.as_slice()), (two.address, b"ring ring".as_slice()));
    }

    // Files, both ways, also once the home they came from is away.
    for (one, two, text) in [(&emil, &kari, "The cat"), (&kari, &emil, "The dog")] {
        let content = text.as_bytes().repeat(400_000);
        sends_file(one, chat, text, content.clone()).await;
        assert!(opens_file(two, chat, text).await == content);
    }

    // A group with Anna in it, whom Kari could not find.
    let group = emil.chats.start(ChatKind::Group, "Garden", "🌻", &[kari.address, anna.address], false).unwrap();
    emil.chats.say(group, "Who has a shovel?").unwrap();
    kari.reads(group, "Who has a shovel?").await;
    anna.reads(group, "Who has a shovel?").await;
    kari.chats.say(group, "I do").unwrap();
    anna.reads(group, "I do").await;
    kari.chats.change(group, Wish::Rename("Shovels".into())).unwrap();
    anna.sees("the new name", |view| (view.chat(group)?.title == "Shovels").then_some(())).await;

    // A photo for it, from either home.
    emil.session.show_photo(&emil.chats, group, photo([200, 0, 0]).into()).await.unwrap();
    let first = kari.sees_photo(group, &[]).await;
    assert_eq!(look_of(&kari.session.photo_of_chat(group, &first).await.unwrap()).1, [200, 0, 0]);
    kari.session.show_photo(&kari.chats, group, photo([0, 200, 0]).into()).await.unwrap();
    let second = anna.sees_photo(group, &[&first]).await;
    assert_eq!(look_of(&anna.session.photo_of_chat(group, &second).await.unwrap()).1, [0, 200, 0]);

    // Kari's hub is switched off. What is said waits for it, and Emil sees why nobody answers.
    let address = other.running.address;
    let TestHub { mut config, running, folder: other_folder } = other;
    config.listen = address;
    running.stop().await.unwrap();
    is_away(&emil.session).await;
    emil.sees("that Kari is away", |view| {
        view.chat(chat)?.members.iter().find(|member| member.reach == Reach::Away).map(drop)
    })
    .await;
    emil.chats.say(group, "Are you there, Kari?").unwrap();
    anna.reads(group, "Are you there, Kari?").await;
    emil.chats.say(chat, "Only for you").unwrap();
    kari.chats.say(group, "Back soon").unwrap();
    assert!(opens_file(&emil, chat, "The dog").await == b"The dog".repeat(400_000));
    let running = hub_server::Hub::start(&config).await.unwrap();
    let other = TestHub { config, running, folder: other_folder };
    kari.reads(group, "Are you there, Kari?").await;
    kari.reads(chat, "Only for you").await;
    anna.reads(group, "Back soon").await;
    emil.reads(group, "Back soon").await;

    // Kari's new computer has everything, also from before it.
    let found = FoundHub::find(&other.running.address.to_string()).await.unwrap();
    let laptop = found.sign_in("kari", "horse correct").await.unwrap();
    let laptop = Person::open(&laptop, folder.path()).await;
    laptop.reads(chat, "Hello neighbour!").await;
    laptop.reads(group, "Who has a shovel?").await;
    laptop.chats.say(group, "From my laptop").unwrap();
    emil.reads(group, "From my laptop").await;
    kari.reads(group, "From my laptop").await;
    // Without it, nobody seals anything for it any more.
    let device = laptop.chats.device();
    kari.session.sign_out_device(device).await.unwrap();
    emil.chats.say(group, "Gone?").unwrap();
    kari.reads(group, "Gone?").await;
    let mut devices = 0;
    for _ in 0..200 {
        let chats = emil.chats.post().chats().await.unwrap();
        let all = &chats.iter().find(|it| it.id == group).unwrap().members;
        devices = all.iter().find(|member| member.address == kari.address).unwrap().devices.len();
        if devices == 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(devices, 1);

    // Emil ends the connection. Nothing goes there any more, and what was said stays.
    let home = emil.session.homes().await.unwrap().homes[0].id;
    emil.session.end_home(home).await.unwrap();
    emil.sees("that Kari is cut off", |view| {
        view.chat(group)?.members.iter().find(|member| member.reach == Reach::Cut).map(drop)
    })
    .await;
    emil.chats.say(group, "Just us now").unwrap();
    anna.reads(group, "Just us now").await;
    kari.sees("that it is over", |view| (view.chat(group)?.gone).then_some(())).await;
    let view = kari.chats.view().borrow().clone();
    assert!(texts(view.chat(group).unwrap()).contains(&"Who has a shovel?".into()));
    assert!(!texts(view.chat(group).unwrap()).contains(&"Just us now".into()));

    // And back again.
    let me = kari.session.me().await.unwrap().person.id;
    let invitation = emil.session.invite_home(vec![emil_person]).await.unwrap();
    kari.session.end_home(kari.session.homes().await.unwrap().homes[0].id).await.unwrap();
    kari.session.connect_home(invitation.link, vec![me]).await.unwrap();
    kari.sees("the group again", |view| (!view.chat(group)?.gone).then_some(())).await;
    emil.chats.say(group, "Welcome back").unwrap();
    kari.reads(group, "Welcome back").await;
    emil.chats.say(chat, "To you too").unwrap();
    kari.reads(chat, "To you too").await;
    drop((emil, anna, kari));
    tokio::join!(async { hub.running.stop().await.unwrap() }, async { other.running.stop().await.unwrap() });
}
