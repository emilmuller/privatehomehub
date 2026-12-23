//! Chats between people on one hub, with the app's own code on every side.

mod common;

use std::{
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};

use common::{TestHub, family, form};
use futures::StreamExt;
use hub_client::{
    Chats, Error, Hub as FoundHub, Session,
    messenger::{
        Body, CallEnd, ChatKind, ChatView, Content, Delivery, Event, Heard, MemberRole, Position, Sharing, Text, View,
        Wish,
    },
    protocol::{
        Bytes, HubLink, ProblemCode,
        ai::*,
        chats::{Chat, Contact, JoinCall, NewPosition, NewSignal, SealedPosition, SealedSignal},
        screens::Touch,
    },
};
use uuid::Uuid;

/// Somebody with an app that is open.
struct Person {
    session: Session,
    chats: Chats,
    account: Uuid,
    app: tokio::task::JoinHandle<()>,
}

impl Person {
    async fn open(session: &Session, folder: &Path) -> Self {
        let chats = session.chats(folder).await.unwrap();
        let account = chats.me().account;
        let (session, chats) = (session.clone(), chats);
        let app = tokio::spawn({
            let (session, chats) = (session.clone(), chats.clone());
            async move { session.keep_up(&chats).await }
        });
        Self { session, chats, account, app }
    }

    /// Closes the app. What it remembers stays in its file.
    async fn close(self) -> Session {
        self.app.abort();
        let _ = self.app.await;
        self.session
    }

    async fn sees<T>(&self, what: &str, look: impl Fn(&View) -> Option<T>) -> T {
        let mut view = self.chats.view();
        let found = async {
            loop {
                if let Some(found) = look(&view.borrow_and_update()) {
                    return found;
                }
                view.changed().await.unwrap();
            }
        };
        match tokio::time::timeout(Duration::from_secs(20), found).await {
            Ok(found) => found,
            Err(_) => panic!("never saw {what}: {:#?}", self.chats.view().borrow().chats),
        }
    }

    async fn reads(&self, chat: Uuid, text: &str) {
        self.sees(text, |view| texts(view.chat(chat)?).contains(&text.to_owned()).then_some(())).await;
    }

    /// Until everybody else can be written to.
    async fn knows(&self, people: usize) {
        self.sees("the others", |view| {
            let there = |contact: &&Contact| contact.identity.is_some() && !contact.is_ai();
            (view.contacts.iter().filter(there).count() >= people).then_some(())
        })
        .await;
    }
}

impl Person {
    /// Until this person sees that somebody is there.
    async fn sees_at(&self, share: Uuid, latitude: f64) -> Position {
        let mut positions = self.chats.positions();
        let is_there = |all: &std::collections::HashMap<Uuid, Position>| {
            all.get(&share).is_some_and(|position| position.latitude == latitude)
        };
        let found = tokio::time::timeout(Duration::from_secs(20), positions.wait_for(is_there)).await;
        found.unwrap_or_else(|_| panic!("never saw anybody at {latitude}")).unwrap()[&share]
    }

    fn position(&self, share: Uuid) -> Option<Position> {
        self.chats.positions().borrow().get(&share).copied()
    }

    async fn sees_share(&self, chat: Uuid, share: Uuid, look: impl Fn(&Sharing) -> bool) {
        self.sees("the share", |view| shares(view.chat(chat)?).into_iter().find(|it| it.id == share && look(it))).await;
    }
}

fn shares(chat: &ChatView) -> Vec<Sharing> {
    let shares = chat.messages.iter().filter_map(|message| match &message.body {
        Body::Location { sharing, .. } => Some(sharing.clone()),
        _ => None,
    });
    shares.collect()
}

fn at(latitude: f64) -> Position {
    let at = jiff::Timestamp::now();
    Position { latitude, longitude: 10.75, accuracy: Some(12.), heading: None, speed: Some(1.4), at }
}

fn texts(chat: &ChatView) -> Vec<String> {
    let texts = chat.messages.iter().filter_map(|message| match &message.body {
        Body::Text { text, .. } => Some(text.clone()),
        _ => None,
    });
    texts.collect()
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
    let chat = emil.chats.start(ChatKind::Direct, "", "", &[anna.account], false).unwrap();
    assert_eq!(anna.chats.start(ChatKind::Direct, "", "", &[emil.account], false).unwrap(), chat);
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
    anna.chats.say(chat, Content::Text(Text { text: "Dinner?".into(), answers: Some(hello), files: vec![] })).unwrap();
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
    assert_eq!(emil.chats.safety_number(anna.account), anna.chats.safety_number(emil.account));
    assert!(emil.chats.safety_number(anna.account).is_some());

    // The hub never had anything it could read.
    let dump = letters(&hub).await;
    assert!(!dump.is_empty());
    assert!(dump.iter().all(|data| !data.windows(5).any(|part| part == b"Hello" || part == b"Dinne")));
    drop((emil, anna));
    hub.running.stop().await.unwrap();
}

/// Everything the post office keeps, as bytes.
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
    let link: HubLink = emil.invite(leo.id).await.unwrap().link.parse().unwrap();
    let leo = FoundHub::from_link(&link).await.unwrap().sign_up(&link, form("leo", "Leo", "a dinosaur")).await.unwrap();
    let emil = Person::open(&emil, folder.path()).await;
    let anna = Person::open(&anna, folder.path()).await;
    emil.knows(2).await;
    let chat = emil.chats.start(ChatKind::Group, "Weekend", "⛺", &[anna.account], false).unwrap();
    emil.chats.say(chat, "Only for Anna").unwrap();
    anna.reads(chat, "Only for Anna").await;

    // Leo comes later and does not see what was said before.
    let leo = Person::open(&leo, folder.path()).await;
    emil.knows(3).await;
    emil.chats.change(chat, Wish::Add(vec![leo.account])).unwrap();
    emil.chats.say(chat, "Welcome Leo").unwrap();
    leo.reads(chat, "Welcome Leo").await;
    leo.sees("only new messages", |view| (!texts(view.chat(chat)?).contains(&"Only for Anna".into())).then_some(()))
        .await;
    leo.chats.change(chat, Wish::Describe { title: "Camping".into(), emoji: "🏕️".into() }).unwrap();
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
        (events.len() == 4).then_some(events)
    });
    assert!(matches!(
        happened.await.as_slice(),
        [Event::Added { .. }, Event::Renamed { .. }, Event::Removed { .. }, Event::Removed { .. }]
    ));

    // When the only admin leaves, somebody else looks after the group.
    let chat = emil.chats.start(ChatKind::Group, "Cabin", "", &[anna.account, leo.account], false).unwrap();
    emil.chats.say(chat, "Hello").unwrap();
    leo.reads(chat, "Hello").await;
    emil.chats.say(chat, Content::Leave).unwrap();
    for person in [&anna, &leo] {
        let admins = |view: &View| {
            let admins = view.chat(chat)?.members.iter().filter(|member| member.role == MemberRole::Admin);
            let admins: Vec<Uuid> = admins.map(|member| member.address.account).collect();
            (admins.len() == 1 && admins[0] != emil.account).then_some(())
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
    let chat = emil.chats.start(ChatKind::Direct, "", "", &[anna.account], false).unwrap();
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
    emil.chats.say(chat, "Is anybody there?").unwrap();
    emil.sees("it on its way", |view| {
        let last = view.chat(chat)?.messages.last()?.clone();
        (last.is_mine && last.number.is_some()).then_some(())
    })
    .await;
    let borrowed = Person::open(&another_device(&hub, "anna", "battery staple").await, folder.path()).await;
    borrowed.reads(chat, "Is anybody there?").await;
    borrowed.session.sign_out().await.unwrap();
    let anna = Person::open(&off, folder.path()).await;
    let laptop = Person::open(&laptop, folder.path()).await;
    anna.reads(chat, "Is anybody there?").await;

    // Closed for a while, and written to meanwhile. Writing works before there is a connection.
    let session = anna.close().await;
    emil.chats.say(chat, "While you were away").unwrap();
    laptop.reads(chat, "While you were away").await;
    let chats = session.chats(folder.path()).await.unwrap();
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
    let chat = emil.chats.start(ChatKind::Direct, "", "", &[anna.account], false).unwrap();
    emil.chats.say(chat, "Before").unwrap();
    anna.reads(chat, "Before").await;
    let number = emil.chats.safety_number(anna.account);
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
    assert_ne!(emil.chats.safety_number(anna.account), number);
    emil.chats.say(chat, "After").unwrap();
    anna.reads(chat, "After").await;
    anna.chats.say(chat, "I forgot everything else").unwrap();
    emil.reads(chat, "I forgot everything else").await;
    drop((emil, anna));
    hub.running.stop().await.unwrap();
}

/// A model that speaks when somebody asks for something, and says what `script` makes of the last lines. Returns every
/// request it got.
async fn model(owner: &Session, script: fn(&str) -> &'static str) -> Arc<Mutex<Vec<String>>> {
    use axum::{Json, Router, extract::State, response::sse, routing::post};
    use serde_json::{Value, json};
    type Seen = Arc<Mutex<Vec<String>>>;
    let seen = Seen::default();
    let answer = async move |State(seen): State<Seen>, Json(request): Json<Value>| {
        let text = request.to_string();
        let last = request["messages"].as_array().unwrap().last().unwrap()["content"].to_string();
        let say = script(&last);
        seen.lock().unwrap().push(text);
        let piece = json!({ "title": "The bikes", "place": "home", "last": true,
            "code": "function view() { return [list([{ title: 'Red' }])]; }" });
        let deltas = match say {
            "a piece" => vec![json!({ "tool_calls": [{ "index": 0, "id": "the-piece", "type": "function",
                "function": { "name": "show", "arguments": piece.to_string() } }] })],
            _ => say.split_inclusive(' ').map(|word| json!({ "content": word })).collect(),
        };
        let mut chunks: Vec<_> = deltas.into_iter().map(|delta| json!({ "choices": [{ "delta": delta }] })).collect();
        chunks.push(json!({ "choices": [{ "delta": {}, "finish_reason": "stop" }] }));
        let events = futures::stream::iter(chunks).then(async |chunk| {
            tokio::time::sleep(Duration::from_millis(150)).await;
            Ok::<_, std::convert::Infallible>(sse::Event::default().data(chunk.to_string()))
        });
        sse::Sse::new(events)
    };
    let app = Router::new().route("/v1/chat/completions", post(answer)).with_state(seen.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}/v1", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let provider = AiProvider {
        name: "Test".into(),
        protocol: AiProtocol::OpenAiChat,
        address: Some(address),
        key: Some("secret key".into()),
        has_key: true,
    };
    let model = AiModel {
        name: "Fake".into(),
        provider: "Test".into(),
        model: "fake".into(),
        context_window: 100_000,
        max_output: 2000,
        effort: Default::default(),
        web_search: false,
    };
    let settings = AiSettings { providers: vec![provider], models: vec![model], ..AiSettings::default() };
    owner.ai().change_settings(&settings).await.unwrap();
    seen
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
    let asked = |text: &str| seen.lock().unwrap().iter().filter(|seen| seen.contains(text)).count();
    let leo = emil.add_person("Leo").await.unwrap();
    let link: HubLink = emil.invite(leo.id).await.unwrap().link.parse().unwrap();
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
    let chat = emil.chats.start(ChatKind::Direct, "", "", &[anna.account], true).unwrap();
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
    emil.chats.tell_reply(chat, Uuid::now_v7(), None, &ChatAnswer { parts: vec![lie], made: None });
    emil.chats.signal(chat, b"after it").await.unwrap();
    let is_silent = |view: &View| view.chat(chat).is_some_and(|chat| chat.growing.is_empty());
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(is_silent(&anna.chats.view().borrow()));
    assert!(asked("The cat slept on my keyboard") > 0);

    // Without it, nobody but the two can read a word.
    emil.chats.change(chat, Wish::Ai(false)).unwrap();
    anna.sees("that it left", |view| (!view.chat(chat)?.has_ai()).then_some(())).await;
    anna.chats.say(chat, "Now something private about the dentist").unwrap();
    emil.reads(chat, "Now something private about the dentist").await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(asked("something private"), 0);

    // When it comes back, and when somebody new comes in, it has forgotten what was said.
    let group = emil.chats.start(ChatKind::Group, "Surprise", "🎁", &[anna.account], true).unwrap();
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
    emil.chats.change(group, Wish::Add(vec![leo.account])).unwrap();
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
    assert_eq!(answers.iter().filter(|text| text.contains("Friday")).count(), 1);
    assert!(asked("Thank you") > 0);
    drop((emil, anna, leo));
    hub.running.stop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn files_are_only_for_the_chat() {
    let hub = TestHub::start().await;
    let folder = tempfile::tempdir().unwrap();
    let (emil, anna) = family(&hub).await;
    let (emil, anna) = (Person::open(&emil, folder.path()).await, Person::open(&anna, folder.path()).await);
    emil.knows(2).await;
    let chat = emil.chats.start(ChatKind::Direct, "", "", &[anna.account], false).unwrap();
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
            emil.session.send_chat_file(chat, &path, move |so_far| *count.lock().unwrap() = so_far).await.unwrap()
        };
        assert_eq!(*count.lock().unwrap(), u64::from(size));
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
    let link: HubLink = emil.session.invite(leo.id).await.unwrap().link.parse().unwrap();
    let leo = FoundHub::from_link(&link).await.unwrap().sign_up(&link, form("leo", "Leo", "a dinosaur")).await.unwrap();
    assert_eq!(common::refusal(leo.chat_file(chat, &sent).await.unwrap_err()), ProblemCode::NotFound);
    assert!(leo.send_chat_bytes(chat, "spam".into()).await.is_err());

    // Only Emil can take it back.
    assert!(anna.session.take_back_chat_file(chat, sent.id).await.is_err());
    emil.session.take_back_chat_file(chat, sent.id).await.unwrap();
    assert!(anna.session.chat_file(chat, &sent).await.is_err());
    drop((emil, anna));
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
    let chat = emil.chats.start(ChatKind::Direct, "", "", &[anna.account], false).unwrap();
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
    let link: HubLink = emil.invite(leo.id).await.unwrap().link.parse().unwrap();
    let leo = FoundHub::from_link(&link).await.unwrap().sign_up(&link, form("leo", "Leo", "a dinosaur")).await.unwrap();
    let emil = Person::open(&emil, folder.path()).await;
    let anna = Person::open(&anna, folder.path()).await;
    let leo = Person::open(&leo, folder.path()).await;
    let tablet = another_device(&hub, "emil", "correct horse").await;
    let tablet = Person::open(&tablet, folder.path()).await;
    emil.knows(3).await;

    let chat = emil.chats.start(ChatKind::Group, "Trip", "", &[anna.account, leo.account], true).unwrap();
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
    let mut people = vec![emil.account, anna.account, leo.account];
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
    let anyone_left = |sharing: &Sharing| !sharing.seen_by.contains(&leo.account);
    anna.sees_share(chat, share, anyone_left).await;

    // He comes back, and sees nothing until Emil lets him.
    emil.chats.change(chat, Wish::Add(vec![leo.account])).unwrap();
    emil.chats.say(chat, "Welcome back").unwrap();
    leo.reads(chat, "Welcome back").await;
    emil.chats.be_at(at(5.));
    anna.sees_at(share, 5.).await;
    assert!(leo.position(share).is_none());
    emil.chats.share_location_with(chat, share, &[leo.account]).unwrap();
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
        JoinCall { call: Uuid::new_v4(), video, part: Bytes(vec![video.into(); 16]), terms }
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
    let chat = emil.chats.start(ChatKind::Group, "Family", "", &[anna.account], false).unwrap();
    emil.chats.say(chat, "Hello").unwrap();
    anna.reads(chat, "Hello").await;
    let (first, second) = (join(true), join(false));
    let one = emil.session.join_call(chat, &first).await.unwrap();
    let two = anna.session.join_call(chat, &second).await.unwrap();
    assert_eq!((two.call, two.others), (one.call, vec![emil.account]));
    let going = anna.session.going_calls().await.unwrap();
    assert_eq!((going.len(), going[0].call, going[0].video, going[0].accounts.len()), (1, one.call, true, 2));
    assert!(!emil.session.leave_call(chat).await.unwrap().was_last);
    let left = anna.session.leave_call(chat).await.unwrap();
    assert!(left.was_last && left.seconds.is_some());
    assert_eq!(anna.session.going_calls().await.unwrap(), []);
    drop((emil, anna));
    hub.running.stop().await.unwrap();
}
