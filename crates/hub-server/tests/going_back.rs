//! A hub that was restored is as it was when the backup was made. Everything that happened after that is still known
//! to the devices of the family and to other homes, and all of it has to fit together again.

mod common;

use common::{
    TestHub, back_up, family,
    friends::{Friends, friends, upload},
    people::Person,
};
use hub_client::{
    Hub as FoundHub, Session,
    messenger::{ChatKind, Content, Wish},
    protocol::Space,
};

/// Signs in on one more device.
async fn another_device(hub: &TestHub, username: &str, password: &str) -> Session {
    let found = FoundHub::find(&hub.running.address.to_string()).await.unwrap();
    found.sign_in(username, password).await.unwrap()
}

/// Until the hub has everything that this device knows in the archive of its person.
async fn is_put_away(person: &Person, count: usize) {
    for _ in 0..200 {
        let page: serde_json::Value = person.session.get("/chats/archive?after=0").await.unwrap();
        if page["items"].as_array().unwrap().len() >= count {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    panic!("the archive does not get {count} messages");
}

#[tokio::test(flavor = "multi_thread")]
async fn chats_go_on_after_a_restore() {
    let hub = TestHub::start().await;
    let device = tempfile::tempdir().unwrap();
    let (emil, anna) = family(&hub).await;
    let tablet = another_device(&hub, "anna", "battery staple").await;
    let (emil, anna) = (Person::open(&emil, device.path()).await, Person::open(&anna, device.path()).await);
    let tablet = Person::open(&tablet, device.path()).await;
    emil.knows(2).await;
    let chat = emil.chats.start(ChatKind::Group, "Plans", "", &[anna.address], false).unwrap();
    emil.chats.say(chat, "one").unwrap();
    for person in [&anna, &tablet] {
        person.reads(chat, "one").await;
    }
    anna.chats.say(chat, "I read it").unwrap();
    for person in [&emil, &tablet] {
        person.reads(chat, "I read it").await;
    }
    let tablet = tablet.close().await;
    is_put_away(&emil, 2).await;
    let disk = tempfile::tempdir().unwrap();
    let key = back_up(&emil.session, disk.path()).await;

    // All of this happens after the backup, and the hub will know nothing of it.
    anna.chats.say(chat, "two").unwrap();
    emil.reads(chat, "two").await;
    emil.chats.change(chat, Wish::Describe { title: "Our plans".into(), emoji: String::new() }).unwrap();
    anna.sees("the new name", |view| (view.chat(chat)?.title == "Our plans").then_some(())).await;
    emil.chats.say(chat, "three").unwrap();
    anna.reads(chat, "three").await;
    is_put_away(&emil, 5).await;
    is_put_away(&anna, 5).await;
    let anna = anna.close().await;

    // Emil is the first one back, and writes more than there was.
    let hub = hub.restore_from(disk.path(), &key).await;
    for text in ["four", "five", "six", "seven", "eight"] {
        emil.chats.say(chat, text).unwrap();
        emil.sees("it is sent", |view| {
            view.chat(chat)?.messages.iter().all(|message| message.number.is_some()).then_some(())
        })
        .await;
    }
    let anna = Person::open(&anna, device.path()).await;
    let tablet = Person::open(&tablet, device.path()).await;
    let new = Person::open(&another_device(&hub, "emil", "correct horse").await, device.path()).await;
    let all = ["one", "I read it", "two", "three", "four", "five", "six", "seven", "eight"];
    for (name, person) in [("anna", &anna), ("tablet", &tablet), ("new", &new)] {
        for text in all {
            person
                .sees(&format!("{text} ({name})"), |view| {
                    common::people::texts(view.chat(chat)?).contains(&text.to_owned()).then_some(())
                })
                .await;
        }
        // In the order in which they were said.
        let view = person.chats.view().borrow().clone();
        assert_eq!(common::people::texts(view.chat(chat).unwrap()), all, "{name}");
    }
    for person in [&anna, &tablet, &new] {
        person.chats.say(chat, Content::from("I am here, too")).unwrap();
    }
    emil.sees("everybody", |view| {
        let texts = common::people::texts(view.chat(chat)?);
        (texts.iter().filter(|text| *text == "I am here, too").count() == 3).then_some(())
    })
    .await;
    hub.running.stop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn folders_notice_that_the_hub_went_back() {
    let hub = TestHub::start().await;
    let (emil, _) = family(&hub).await;
    let before = upload(&emil, Space::Private, "before.txt", b"before").await;
    let disk = tempfile::tempdir().unwrap();
    let key = back_up(&emil, disk.path()).await;
    let after = upload(&emil, Space::Private, "after.txt", b"after").await;
    let tree = emil.tree(None).await.unwrap();
    assert_eq!(tree.items.len(), 2);

    let hub = hub.restore_from(disk.path(), &key).await;
    // Enough to be past everything the folder on this computer knows.
    for n in 0..30 {
        upload(&emil, Space::Private, &format!("{n}.txt"), format!("content {n}").as_bytes()).await;
    }
    let now = emil.tree(Some(&tree.cursor)).await.unwrap();
    assert!(now.complete, "the folder would go on thinking that {} is safe on the hub", after.name);
    assert!(now.items.iter().any(|item| item.id == before.id));
    assert!(!now.items.iter().any(|item| item.id == after.id));
    let same = emil.tree(Some(&now.cursor)).await.unwrap();
    assert!(!same.complete && same.items.is_empty());
    hub.running.stop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn another_home_notices_that_the_hub_went_back() {
    let Friends { hub, other, emil, kari, .. } = friends().await;
    let device = tempfile::tempdir().unwrap();
    let (emil, kari) = (Person::open(&emil, device.path()).await, Person::open(&kari, device.path()).await);
    emil.knows(3).await;
    kari.knows(2).await;
    let ours = emil.chats.start(ChatKind::Group, "Here", "", &[kari.address], false).unwrap();
    emil.chats.say(ours, "one").unwrap();
    kari.reads(ours, "one").await;
    let theirs = kari.chats.start(ChatKind::Group, "There", "", &[emil.address], false).unwrap();
    kari.chats.say(theirs, "eins").unwrap();
    emil.reads(theirs, "eins").await;
    let disk = tempfile::tempdir().unwrap();
    let key = back_up(&emil.session, disk.path()).await;

    emil.chats.say(ours, "two").unwrap();
    kari.reads(ours, "two").await;
    emil.chats.change(ours, Wish::Describe { title: "Still here".into(), emoji: String::new() }).unwrap();
    kari.sees("the new name", |view| (view.chat(ours)?.title == "Still here").then_some(())).await;
    kari.chats.say(theirs, "zwei").unwrap();
    emil.reads(theirs, "zwei").await;
    let kari = kari.close().await;
    let there = other.restart_after(|_| {}).await;

    let hub = hub.restore_from(disk.path(), &key).await;
    for text in ["three", "four", "five", "six"] {
        emil.chats.say(ours, text).unwrap();
    }
    let kari = Person::open(&kari, device.path()).await;
    for text in ["one", "two", "three", "four", "five", "six"] {
        kari.reads(ours, text).await;
    }
    kari.chats.say(theirs, "drei").unwrap();
    kari.chats.say(ours, "seven").unwrap();
    for (chat, text) in [(theirs, "eins"), (theirs, "zwei"), (theirs, "drei"), (ours, "seven")] {
        emil.reads(chat, text).await;
    }
    hub.running.stop().await.unwrap();
    there.running.stop().await.unwrap();
}
