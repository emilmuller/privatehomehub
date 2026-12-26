//! Chats between people of different homes: two or three complete hubs, and the app's own code on every side.

mod common;

use std::time::Duration;

use common::{
    TestHub, family, form,
    model::model,
    people::{Person, look_of, photo, texts},
    program::OtherHub,
};
use hub_client::{
    Hub as FoundHub, Prepared, SentFile, Session, Source,
    messenger::{Body, ChatKind, ChatView, Content, Delivery, Event, HomeAi, Post, Reach, Text, Wish},
    protocol::{
        ai::ChosenBy,
        contacts::{Contact, PictureFrom},
        homes::{HomeState, Homes},
    },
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
async fn neighbour(username: &str, name: &str, host: &Session, find: Vec<Uuid>) -> (OtherHub, Session, Uuid) {
    let hub = OtherHub::start().await;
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
    who.chats.say(chat, Content::Text(Text { text: text.into(), files: vec![file], ..Text::default() })).unwrap();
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
    let (mut other, kari, _) = neighbour("kari", "Kari", &emil, vec![emil_person]).await;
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
    other.switch_off().await;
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
    other.switch_on().await;
    kari.reads(group, "Are you there, Kari?").await;
    kari.reads(chat, "Only for you").await;
    anna.reads(group, "Back soon").await;
    emil.reads(group, "Back soon").await;

    // Kari's new computer has everything, also from before it.
    let found = FoundHub::find(&other.address().to_string()).await.unwrap();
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
    tokio::join!(async { hub.running.stop().await.unwrap() }, other.stop());
}

/// What AIs said in this chat, with the home of each of them if it is not that of whoever looks.
fn said_by_ais(chat: &ChatView) -> Vec<(Option<String>, String)> {
    let said = chat.messages.iter().filter(|message| message.is_ai);
    let said = said.filter_map(|message| match &message.body {
        Body::Text { text, .. } => Some((message.home.clone(), text.clone())),
        _ => None,
    });
    said.collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_ais_of_two_homes_take_turns() {
    let folder = tempfile::tempdir().unwrap();
    let hub = TestHub::start().await;
    let (emil, _) = family(&hub).await;
    let emil_person = emil.me().await.unwrap().person.id;
    let (other, kari, _) = neighbour("kari", "Kari", &emil, vec![emil_person]).await;
    // Only what is new counts, since the small model also sees what was said before.
    fn asks(last: &str, new: &str) -> bool {
        last.contains("Should the AI speak?") && last.rsplit("Kari: ").next().unwrap().contains(new)
            || last.contains("Should the AI speak?") && last.rsplit("Emil Müller: ").next().unwrap().contains(new)
    }
    let seen_here = model(&emil, |last| match () {
        () if asks(last, "the dentist") => "speak",
        () if last.contains("Should the AI speak?") => "quiet",
        () if last.contains("the dentist") => "On Friday at ten.",
        () => "[quiet]",
    })
    .await;
    let seen_there = model(&kari, |last| match () {
        () if asks(last, "any wine") => "speak",
        () if last.contains("Should the AI speak?") => "quiet",
        () if last.contains("feeds the cat") => "Kari does.",
        () if last.contains("any wine") => "Two bottles of red.",
        () => "[quiet]",
    })
    .await;
    let emil = Person::open(&emil, folder.path()).await;
    let kari = Person::open(&kari, folder.path()).await;
    finds(&emil, &kari).await;
    finds(&kari, &emil).await;
    for person in [&emil, &kari] {
        person
            .sees("the AI", |view| view.contacts.iter().find(|it| it.is_ai() && it.identity.is_some()).map(drop))
            .await;
    }
    let (ours, theirs) = (emil.address.home, kari.address.home);
    let sees_ais = async |chat: Uuid, count: usize| {
        for person in [&emil, &kari] {
            person.sees(&format!("{count} AIs"), |view| (view.chat(chat)?.ais().count() == count).then_some(())).await;
        }
    };
    let asks_for = |who: &Person, chat, home, on| who.chats.change(chat, Wish::Ai { home, on }).unwrap();
    let is_asked = async |who: &Person, chat, about| {
        who.sees("that somebody asks", |view| view.chat(chat)?.asks_me().find(|home| home.key == about).map(drop))
            .await;
    };

    // Kari finds Emil's AI there, and hers only comes once he has agreed.
    let chat = emil.chats.start(ChatKind::Group, "Dinner", "", &[kari.address], true).unwrap();
    sees_ais(chat, 1).await;
    asks_for(&kari, chat, theirs, true);
    is_asked(&emil, chat, theirs).await;
    let asked = emil.chats.view().borrow().chat(chat).unwrap().clone();
    let home = asked.homes.iter().find(|home| home.key == theirs).unwrap();
    assert_eq!((home.name.as_str(), home.is_mine), ("Kari's place", false));
    assert_eq!(home.ai, HomeAi::Asked { by: kari.address, missing: vec![ours] });
    assert_eq!(asked.ais().count(), 1);
    asks_for(&emil, chat, theirs, true);
    sees_ais(chat, 2).await;

    // The AI of whoever asks goes first, and the other one hears what it said and has nothing to add.
    emil.chats.say(chat, "When is the dentist?").unwrap();
    kari.reads(chat, "On Friday at ten.").await;
    kari.chats.say(chat, "Do we have any wine?").unwrap();
    emil.reads(chat, "Two bottles of red.").await;
    // Both have the same name, and Kari means hers.
    kari.chats.say(chat, "Assistant, who feeds the cat?").unwrap();
    emil.reads(chat, "Kari does.").await;
    let all_have_read = async |chat: Uuid| {
        emil.sees("that both listened", |view| {
            let chat = view.chat(chat)?;
            let last = chat.messages.iter().filter_map(|message| message.number).max()?;
            chat.ais().all(|ai| ai.read >= last).then_some(())
        })
        .await;
    };
    all_have_read(chat).await;
    let view = kari.chats.view().borrow().clone();
    let said = |home: Option<&str>, text: &str| (home.map(str::to_owned), text.to_owned());
    let the_müllers = Some("The Müllers");
    assert_eq!(
        said_by_ais(view.chat(chat).unwrap()),
        [said(the_müllers, "On Friday at ten."), said(None, "Two bottles of red."), said(None, "Kari does.")]
    );
    let heard_there = seen_there.lock().clone();
    let heard = heard_there.iter().find(|seen| seen.contains("When is the dentist?")).unwrap();
    assert!(heard.contains("(the AI of The Müllers): On Friday at ten."), "{heard}");
    let looked_closely = heard_there.iter().find(|seen| seen.contains("You take turns")).unwrap();
    assert!(looked_closely.contains("any wine"), "it had nothing to do with the dentist: {looked_closely}");
    assert!(seen_here.lock().iter().any(|seen| seen.contains("Two bottles of red.")));

    // Each home chooses for its own AI, and both see what either of them uses.
    emil.session.ai().choose_model_in_chat(chat, Some("Fake".into())).await.unwrap();
    let who = kari.sees("who chose a model", |view| {
        let chosen = view.chat(chat)?.messages.iter().find_map(|message| match &message.body {
            Body::AiModels { by, .. } => Some((message.home.clone(), by.clone())),
            _ => None,
        });
        chosen
    });
    let (home, by) = who.await;
    assert_eq!((home.as_deref(), by.as_deref()), (Some("The Müllers"), Some("Emil Müller")));
    let models = kari.chats.view().borrow().chat(chat).unwrap().ai_models.clone();
    assert!([ours, theirs].iter().all(|home| models.keys().any(|ai| ai.home == *home)), "{models:?}");
    assert_eq!(kari.session.ai().in_chat(chat).await.unwrap().now.chosen_by, ChosenBy::Hub);

    // Emil sends hers away. What it said stays, and still says whose it was.
    asks_for(&emil, chat, theirs, false);
    sees_ais(chat, 1).await;
    let of_kari = [said(Some("Kari's place"), "Two bottles of red."), said(Some("Kari's place"), "Kari does.")];
    let view = emil.chats.view().borrow().clone();
    assert_eq!(said_by_ais(view.chat(chat).unwrap())[1..], of_kari);
    // And he does not want it back.
    asks_for(&kari, chat, theirs, true);
    is_asked(&emil, chat, theirs).await;
    asks_for(&emil, chat, theirs, false);
    kari.sees("a no", |view| {
        let is_no = |event: &Event| matches!(event, Event::AiDeclined { home, .. } if *home == theirs);
        view.chat(chat)?.messages.iter().find(|it| matches!(&it.body, Body::Event(event) if is_no(event))).map(drop)
    })
    .await;

    // Later it may come back. It says nothing about what it heard when it was there before.
    asks_for(&kari, chat, theirs, true);
    is_asked(&emil, chat, theirs).await;
    let before = seen_there.lock().len();
    asks_for(&emil, chat, theirs, true);
    sees_ais(chat, 2).await;
    kari.chats.say(chat, "Good night!").unwrap();
    emil.reads(chat, "Good night!").await;
    all_have_read(chat).await;
    let heard = seen_there.lock()[before..].to_vec();
    assert!(heard.iter().any(|seen| seen.contains("Good night!")));
    assert!(!heard.iter().any(|seen| seen.contains("any wine")), "{heard:?}");
    assert_eq!(said_by_ais(emil.chats.view().borrow().chat(chat).unwrap()).len(), 3);

    // Somebody can also ask for the AI of the other home, in a chat that is kept there, too. It leaves with the last
    // person of its home.
    let chat = kari.chats.start(ChatKind::Group, "Garden", "", &[emil.address], false).unwrap();
    emil.sees("the group", |view| view.chat(chat).map(drop)).await;
    asks_for(&kari, chat, ours, true);
    is_asked(&emil, chat, ours).await;
    asks_for(&emil, chat, ours, true);
    sees_ais(chat, 1).await;
    asks_for(&emil, chat, theirs, true);
    is_asked(&kari, chat, theirs).await;
    asks_for(&kari, chat, theirs, true);
    sees_ais(chat, 2).await;
    kari.chats.say(chat, "Emil, when is the dentist?").unwrap();
    kari.reads(chat, "On Friday at ten.").await;
    emil.chats.say(chat, Content::Leave).unwrap();
    kari.sees("that both are gone", |view| {
        let chat = view.chat(chat)?;
        (chat.members.len() == 2 && chat.ais().all(|ai| ai.address.home == theirs)).then_some(())
    })
    .await;

    drop((emil, kari));
    hub.running.stop().await.unwrap();
    other.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_contact_looks_like_in_their_own_home() {
    let hub = TestHub::start().await;
    let (emil, _) = family(&hub).await;
    let emil_person = emil.me().await.unwrap().person.id;
    let (_other, kari, _) = neighbour("kari", "Kari Holm", &emil, vec![emil_person]).await;
    let me = kari.me().await.unwrap().person.id;
    kari.choose_picture(me, photo([200, 80, 40])).await.unwrap();
    let there = sees(&emil, "the picture of Kari", |homes| {
        homes.homes.iter().flat_map(|home| &home.people).find(|person| person.picture.is_some()).map(|person| person.id)
    })
    .await;
    let from = async |contact: Uuid| {
        let all = emil.contact_pictures().await.unwrap();
        all.into_iter().find(|one| one.contact == contact).map(|one| one.from)
    };
    let elsewhere = Some(PictureFrom::Elsewhere { person: there });
    // The whole name is enough. Whoever has another one here can be chosen.
    let [holm, tennis] = ["Holm, Kari", "Tennis"].map(|name| Contact { name: name.into(), ..Contact::new() });
    emil.save_contact(&holm).await.unwrap();
    emil.save_contact(&tennis).await.unwrap();
    assert_eq!((from(holm.id).await, from(tennis.id).await), (elsewhere.clone(), None));
    emil.contact_is_person(tennis.id, there).await.unwrap();
    assert_eq!(from(tennis.id).await, elsewhere);
    assert_eq!(emil.contact_picture(holm.id).await.unwrap(), emil.contact_picture(tennis.id).await.unwrap());

    // What Emil chooses counts more. And it can be another Kari Holm.
    emil.choose_contact_picture(holm.id, common::people::photo([1, 80, 40])).await.unwrap();
    assert_eq!(from(holm.id).await, Some(PictureFrom::Chosen));
    emil.remove_contact_picture(holm.id).await.unwrap();
    assert_eq!(from(holm.id).await, elsewhere);
    emil.remove_contact_picture(holm.id).await.unwrap();
    assert_eq!(from(holm.id).await, None);
}
