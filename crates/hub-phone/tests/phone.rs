//! Two phones and a complete hub.

use std::{
    collections::HashMap,
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};

use hub_phone::*;
use hub_server::{Config, Hub};
use tempfile::TempDir;

#[derive(Default)]
struct Pocket(Mutex<HashMap<String, Vec<u8>>>);

impl Keychain for Pocket {
    fn read(&self, name: String) -> Option<Vec<u8>> {
        self.0.lock().unwrap().get(&name).cloned()
    }

    fn write(&self, name: String, secret: Vec<u8>) -> bool {
        self.0.lock().unwrap().insert(name, secret);
        true
    }

    fn delete(&self, name: String) {
        self.0.lock().unwrap().remove(&name);
    }
}

/// The last thing a watcher heard, and everything before it.
struct Heard<T>(tokio::sync::watch::Sender<Vec<T>>);

impl<T: Clone + std::fmt::Debug> Heard<T> {
    fn new() -> Arc<Self> {
        Arc::new(Self(tokio::sync::watch::Sender::new(Vec::new())))
    }

    fn hear(&self, now: T) {
        self.0.send_modify(|all| all.push(now));
    }

    async fn until<R>(&self, what: &str, look: impl Fn(&T) -> Option<R>) -> R {
        let mut heard = self.0.subscribe();
        let wait = async {
            loop {
                if let Some(found) = heard.borrow_and_update().iter().rev().find_map(&look) {
                    return found;
                }
                heard.changed().await.unwrap();
            }
        };
        match tokio::time::timeout(Duration::from_secs(20), wait).await {
            Ok(found) => found,
            Err(_) => panic!("never heard {what}: {:#?}", self.0.borrow().last()),
        }
    }
}

impl HubWatcher for Heard<HubIs> {
    fn hub_is(&self, now: HubIs) {
        self.hear(now);
    }
}
impl ChatsWatcher for Heard<Vec<ChatLine>> {
    fn chats(&self, chats: Vec<ChatLine>) {
        self.hear(chats);
    }
}
impl ConversationWatcher for Heard<Conversation> {
    fn conversation(&self, now: Conversation) {
        self.hear(now);
    }
}
impl DaysWatcher for Heard<Vec<Day>> {
    fn days(&self, days: Vec<Day>) {
        self.hear(days);
    }
}
impl RemindersWatcher for Heard<Vec<Reminder>> {
    fn reminders(&self, reminders: Vec<Reminder>) {
        self.hear(reminders);
    }
}

#[derive(Debug, Clone)]
enum Told {
    New(Vec<Notice>),
    Read(String),
}

impl Noticer for Heard<Told> {
    fn new_messages(&self, notices: Vec<Notice>) {
        self.hear(Told::New(notices));
    }

    fn has_been_read(&self, chat: String) {
        self.hear(Told::Read(chat));
    }
}

fn config(data: &Path, listen: &str) -> Config {
    Config {
        data: Some(data.into()),
        listen: listen.parse().unwrap(),
        addresses: vec![],
        unlisted: true,
        apps_listen: "127.0.0.1:0".parse().unwrap(),
        apps_addresses: vec![],
        database_url: None,
        postgres_programs: std::env::var_os("HOMEHUB_POSTGRES_PROGRAMS").map(Into::into),
        models: None,
        no_photo_search: true,
        allow_local_web: false,
    }
}

fn phone(folder: &TempDir, pocket: &Arc<Pocket>) -> Arc<Phone> {
    Phone::new(folder.path().to_str().unwrap().into(), "Test phone".into(), pocket.clone(), None)
}

fn account(username: &str, name: &str, hub_name: Option<&str>) -> NewAccount {
    NewAccount {
        username: username.into(),
        name: name.into(),
        password: "correct horse".into(),
        hub_name: hub_name.map(Into::into),
    }
}

fn words(said: &Said) -> &str {
    match &said.what {
        What::Words { text, .. } => text,
        _ => "",
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_family_with_phones() {
    let data = tempfile::tempdir().unwrap();
    let hub = Hub::start(&config(data.path(), "127.0.0.1:0")).await.unwrap();
    let address = hub.address.to_string();

    // Bob sets up the hub on his phone, and Alice follows an invitation.
    let (bobs, alices) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (bobs_pocket, alices_pocket) = (Arc::new(Pocket::default()), Arc::new(Pocket::default()));
    let (bob, alice) = (phone(&bobs, &bobs_pocket), phone(&alices, &alices_pocket));
    let link = hub.setup_link.clone().unwrap().to_string();
    let door = bob.follow_link(link).await.unwrap();
    assert_eq!(door.clone().invitation().await.unwrap().purpose, Purpose::SetUpHub);
    let bob_home = bob.sign_up(door, account("bob", "Bob Berg", Some("The Bergs"))).await.unwrap();
    assert!(bob_home.myself().is_owner);

    // Making invitations is not on phones yet, so a computer does it.
    let computer = hub_client::Hub::find(&address).await.unwrap().sign_in("bob", "correct horse").await.unwrap();
    let person = computer.add_person("Alice Berg").await.unwrap();
    let link = computer.invite(person.id).await.unwrap().link;
    let door = alice.follow_link(link).await.unwrap();
    assert_eq!(door.plate().hub_name, "The Bergs");
    assert_eq!(door.clone().invitation().await.unwrap().person.as_deref(), Some("Alice Berg"));
    let alice_home = alice.sign_up(door, account("alice", "Alice Berg", None)).await.unwrap();
    let found = computer.devices().await.unwrap();
    assert!(found.iter().any(|device| device.name == "Test phone"), "{found:?}");

    // A message, read, answered and noticed.
    let told = Heard::<Told>::new();
    let _alice_is_told = alice_home.watch_notices(told.clone());
    let lines = Heard::<Vec<ChatLine>>::new();
    let _alice_sees_chats = alice_home.watch_chats(lines.clone());
    let alice_account = loop {
        match bob_home.contacts().into_iter().find(|contact| contact.is_reachable) {
            Some(contact) => break contact.account,
            None => tokio::time::sleep(Duration::from_millis(50)).await,
        }
    };
    let chat = bob_home.start_chat(vec![alice_account], String::new(), String::new(), false).unwrap();
    let bobs_chat = bob_home.open_chat(chat.clone()).unwrap();
    bobs_chat.say("Who fetches Leo?".into(), None).unwrap();
    bobs_chat.say("🙏".into(), None).unwrap();
    let line = lines.until("two unread messages", |chats| chats.iter().find(|chat| chat.unread == 2).cloned()).await;
    assert_eq!((line.title.as_str(), line.last.as_str(), line.is_group), ("Bob Berg", "🙏", false));
    told.until("the question", |told| {
        matches!(told, Told::New(news) if news.iter().any(|one| one.text == "Who fetches Leo?" && one.who == "Bob Berg"))
            .then_some(())
    })
    .await;

    let alices_chat = alice_home.open_chat(chat.clone()).unwrap();
    let seen = Heard::<Conversation>::new();
    let alice_looks = alices_chat.watch(seen.clone());
    let question = seen
        .until("the question", |now| now.messages.iter().find(|said| words(said).starts_with("Who")).cloned())
        .await;
    assert!(question.is_new && question.opens && !question.closes);
    alices_chat.read();
    told.until("that it was read", |told| matches!(told, Told::Read(id) if *id == chat).then_some(())).await;
    alices_chat.react(question.id.clone(), Some("👍".into())).unwrap();
    alices_chat.say("I do".into(), Some(question.id.clone())).unwrap();
    let bob_sees = Heard::<Conversation>::new();
    let bob_looks = bobs_chat.watch(bob_sees.clone());
    bob_sees
        .until("the answer", |now| {
            let answer = now.messages.iter().find(|said| words(said) == "I do")?;
            let reacted = now.messages.iter().any(|said| {
                matches!(&said.what, What::Words { reactions, way: Some(Way::Read), .. }
                    if reactions.len() == 1 && !reactions[0].is_mine)
            });
            let about =
                matches!(&answer.what, What::Words { answers: Some(quote), .. } if quote.message == question.id);
            (reacted && about).then_some(())
        })
        .await;
    alices_chat.is_writing();
    bob_sees.until("that Alice writes", |now| (now.writing == ["Alice"]).then_some(())).await;
    bob_sees.until("that she stopped", |now| now.writing.is_empty().then_some(())).await;
    assert_eq!(alices_chat.safety_number(), bobs_chat.safety_number());
    assert!(alices_chat.safety_number().is_some());

    // A picture, sealed on the way.
    let picture = bobs.path().join("cat.png");
    std::fs::write(&picture, PIXEL).unwrap();
    bobs_chat.send_files(vec![picture.to_str().unwrap().into()], "Look".into(), None).await.unwrap();
    let file = seen
        .until("the picture", |now| {
            now.messages.iter().find_map(|said| match &said.what {
                What::Words { files, .. } => files.first().cloned(),
                _ => None,
            })
        })
        .await;
    assert!(file.is_picture);
    assert_eq!(alices_chat.picture(file.id.clone()).await.unwrap(), PIXEL);
    let fetched = alices_chat.fetch(file.id).await.unwrap();
    assert!(fetched.ends_with("cat.png"));

    // The calendar, live on the other phone.
    let days = Heard::<Vec<Day>>::new();
    let today = jiff::ZonedDateTime::now().date();
    let _alice_sees_days = alice_home.watch_days(today.to_string(), 14, days.clone()).unwrap();
    days.until("two weeks", |days| (days.len() == 14).then_some(())).await;
    let calendars = computer.calendars().await.unwrap();
    if !calendars.iter().any(|calendar| calendar.details.content.has_events()) {
        let details = hub_client::protocol::calendar::CalendarDetails {
            name: "Family".into(),
            description: String::new(),
            color: "#3F7AE0".into(),
            icon: None,
            content: Default::default(),
        };
        let new = hub_client::protocol::calendar::NewCalendar { audience: Default::default(), details };
        computer.add_calendar(&new).await.unwrap();
    }
    let draft = bob_home.read_event("Dinner with Alice tomorrow at 18:30".into(), true).await.unwrap();
    let look = draft.look();
    assert_eq!((look.all_day, look.ends_at > look.starts_at), (false, true));
    bob_home.add_event(draft).await.unwrap();
    let entry =
        days.until("dinner", |days| days[1].entries.iter().find(|entry| entry.title.contains("Dinner")).cloned()).await;
    assert_eq!(entry.starts_at, look.starts_at);
    let undo = bob_home.delete_event(entry.event.clone().unwrap(), entry.original.clone()).await.unwrap();
    bob_home.take_back_change(undo).await.unwrap();

    // Without the hub, the phone still opens and shows what it knows, and what people write waits.
    drop((alice_looks, alices_chat, _alice_is_told, _alice_sees_chats, _alice_sees_days, bob_looks));
    drop(alice_home);
    drop(alice);
    let listen = hub.address.to_string();
    hub.stop().await.unwrap();
    let alice = phone(&alices, &alices_pocket);
    let known = alice.people();
    assert!(known[0].is_in && known[0].name == "Alice Berg");
    let alice_home = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            // The file with the chats takes a moment to close.
            match alice.enter(known[0].id.clone()).await {
                Ok(home) => break home,
                Err(_) => tokio::time::sleep(Duration::from_millis(50)).await,
            }
        }
    })
    .await
    .unwrap();
    let is = Heard::<HubIs>::new();
    let _alice_watches = alice_home.watch_hub(is.clone());
    is.until("that the hub is away", |is| (*is == HubIs::Away).then_some(())).await;
    let days = Heard::<Vec<Day>>::new();
    let _alice_sees_days = alice_home.watch_days(today.to_string(), 14, days.clone()).unwrap();
    days.until("dinner, from memory", |days| days[1].entries.iter().any(|e| e.title.contains("Dinner")).then_some(()))
        .await;
    let alices_chat = alice_home.open_chat(chat.clone()).unwrap();
    alices_chat.say("Written on the train".into(), None).unwrap();

    // Back home.
    let hub = Hub::start(&config(data.path(), &listen)).await.unwrap();
    alice_home.look_again();
    is.until("that the hub is back", |is| (*is == HubIs::There).then_some(())).await;
    let bob_sees = Heard::<Conversation>::new();
    bob_home.look_again();
    let _bob_looks = bobs_chat.watch(bob_sees.clone());
    bob_sees
        .until("what she wrote", |now| now.messages.iter().any(|m| words(m) == "Written on the train").then_some(()))
        .await;

    // Whoever signs out needs the password, and the hub knows the phone again afterwards.
    alice.leave(alice_home).await;
    assert!(!alice.people()[0].is_in);
    assert_eq!(alice.enter(known[0].id.clone()).await.err(), Some(Trouble::SignedOut));
    let door = alice.return_to(known[0].id.clone()).await.unwrap();
    assert_eq!(alice.sign_in(door.clone(), "alice".into(), "wrong".into()).await.err(), Some(Trouble::WrongPassword));
    drop(alices_chat);
    alice.sign_in(door, "alice".into(), "correct horse".into()).await.unwrap();
    hub.stop().await.unwrap();
}

const PIXEL: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 0x0d, 0x49, 0x48, 0x44, 0x52, 0, 0, 0, 1, 0, 0, 0, 1, 8,
    2, 0, 0, 0, 0x90, 0x77, 0x53, 0xde, 0, 0, 0, 0x0c, 0x49, 0x44, 0x41, 0x54, 8, 0xd7, 0x63, 0xf8, 0xcf, 0xc0, 0, 0,
    3, 1, 1, 0, 0x18, 0xdd, 0x8d, 0xb0, 0, 0, 0, 0, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];
