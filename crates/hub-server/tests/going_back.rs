//! A hub that was restored is as it was when the backup was made. Everything that happened after that is still known
//! to the devices of the family and to other homes, and all of it has to fit together again.

mod common;

use std::{pin::pin, time::Duration};

use common::{
    TestHub, back_up, connect, family,
    friends::{Friends, friends, until, upload},
    people::Person,
    role,
};
use futures::StreamExt;
use hub_client::{
    Hub as FoundHub, Session,
    messenger::{ChatKind, Content, Wish},
    protocol::{Audience, Changed, chats::ARCHIVE},
};
use uuid::Uuid;

/// Signs in on one more device.
async fn another_device(hub: &TestHub, username: &str, password: &str) -> Session {
    let found = FoundHub::find(&hub.running.address.to_string()).await.unwrap();
    found.sign_in(username, password).await.unwrap()
}

/// Until the archives on the hub have as much as these people read.
async fn is_put_away(hub: &TestHub, people: &[(&Person, i64)]) {
    let mut messages = connect(&role(hub.folder.path(), "messages", "hub_messages")).await;
    for (person, count) in people {
        let is_there = async {
            let archived = "select count(*) from archive where account = $1";
            let account = person.address.account;
            while sqlx::query_scalar::<_, i64>(archived).bind(account).fetch_one(&mut messages).await.unwrap() < *count
            {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(10), is_there).await.expect("the archive misses messages");
    }
}

/// Until the hub has it.
async fn says(person: &Person, chat: Uuid, text: &str) {
    person.chats.say(chat, text).unwrap();
    person
        .sees("it is sent", |view| {
            view.chat(chat)?.messages.iter().all(|message| message.number.is_some()).then_some(())
        })
        .await;
}

/// Such as when the old one notices only later that the hub went back.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_device_sees_what_another_one_brings_back() {
    let hub = TestHub::start().await;
    let devices = tempfile::tempdir().unwrap();
    let (emil, anna) = family(&hub).await;
    let anna = Person::open(&anna, devices.path()).await;
    let old = Person::open_without_news(&emil, devices.path()).await;
    anna.knows(2).await;
    let chat = anna.chats.start(ChatKind::Group, "Plans", "", &[old.address], false).unwrap();
    says(&anna, chat, "one").await;
    old.looks();
    old.reads(chat, "one").await;
    is_put_away(&hub, &[(&old, 1)]).await;
    let disk = tempfile::tempdir().unwrap();
    let key = back_up(&old.session, disk.path()).await;
    let lost = ["two", "three"];
    for text in lost {
        says(&anna, chat, text).await;
        old.looks();
        old.reads(chat, text).await;
    }
    is_put_away(&hub, &[(&old, 3)]).await;
    // She would send her messages once more.
    anna.close().await;

    let hub = hub.restore_from(disk.path(), &key).await;
    old.chats.say(chat, "four").unwrap();
    is_put_away(&hub, &[(&old, 2)]).await;
    let new = Person::open_without_news(&another_device(&hub, "emil", "correct horse").await, devices.path()).await;
    for text in ["one", "four"] {
        new.reads(chat, text).await;
    }
    let mut changes = pin!(new.session.changes());
    // It is connected.
    changes.next().await.unwrap();
    old.looks();
    let hears = async {
        while let Some(changed) = changes.next().await {
            // Other news come before the messages are in the archive, or not at all.
            if changed.topics.is_some() && changed.concerns(&[ARCHIVE]) {
                new.chats.hear(&Changed { topics: Some(vec![ARCHIVE.into()]), ..Changed::EVERYTHING });
            }
        }
    };
    let reads = async {
        for text in lost {
            new.reads(chat, text).await;
        }
    };
    tokio::select! {
        () = reads => {}
        () = hears => panic!("the connection is gone"),
    }
    hub.running.stop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn chats_go_on_after_a_restore() {
    let hub = TestHub::start().await;
    let devices = tempfile::tempdir().unwrap();
    let (emil, anna) = family(&hub).await;
    let tablet = another_device(&hub, "anna", "battery staple").await;
    let (emil, anna) = (Person::open(&emil, devices.path()).await, Person::open(&anna, devices.path()).await);
    let tablet = Person::open(&tablet, devices.path()).await;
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
    is_put_away(&hub, &[(&emil, 2)]).await;
    let disk = tempfile::tempdir().unwrap();
    let key = back_up(&emil.session, disk.path()).await;

    // All of this happens after the backup, and the hub will know nothing of it.
    anna.chats.say(chat, "two").unwrap();
    emil.reads(chat, "two").await;
    emil.chats.change(chat, Wish::Rename("Our plans".into())).unwrap();
    anna.sees("the new name", |view| (view.chat(chat)?.title == "Our plans").then_some(())).await;
    emil.chats.say(chat, "three").unwrap();
    anna.reads(chat, "three").await;
    is_put_away(&hub, &[(&emil, 5), (&anna, 5)]).await;
    let anna = anna.close().await;

    // Emil is the first one back, and writes more than there was.
    let hub = hub.restore_from(disk.path(), &key).await;
    for text in ["four", "five", "six", "seven", "eight"] {
        says(&emil, chat, text).await;
    }
    let anna = Person::open(&anna, devices.path()).await;
    let tablet = Person::open(&tablet, devices.path()).await;
    let new = Person::open(&another_device(&hub, "emil", "correct horse").await, devices.path()).await;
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
    let before = upload(&emil, Audience::Private, "before.txt", b"before").await;
    let disk = tempfile::tempdir().unwrap();
    let key = back_up(&emil, disk.path()).await;
    let after = upload(&emil, Audience::Private, "after.txt", b"after").await;
    let tree = emil.tree(None).await.unwrap();
    assert_eq!(tree.items.len(), 2);

    let hub = hub.restore_from(disk.path(), &key).await;
    // Enough to be past everything the folder on this computer knows.
    for n in 0..30 {
        upload(&emil, Audience::Private, &format!("{n}.txt"), format!("content {n}").as_bytes()).await;
    }
    let now = emil.tree(Some(&tree.cursor)).await.unwrap();
    assert!(now.complete, "the folder would go on thinking that {} is safe on the hub", after.name);
    assert!(now.items.iter().any(|item| item.id == before.id));
    assert!(!now.items.iter().any(|item| item.id == after.id));
    // It says some of it twice while anything else in the hub is still being written.
    until("a folder that knows everything", async || {
        let same = emil.tree(Some(&now.cursor)).await.unwrap();
        assert!(!same.complete);
        emil.tree(Some(&same.cursor)).await.unwrap().items.is_empty().then_some(())
    })
    .await;
    hub.running.stop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn another_home_notices_that_the_hub_went_back() {
    let Friends { hub, mut other, emil, kari, kari_home, our_home, .. } = friends().await;
    emil.let_find(kari_home, emil.me().await.unwrap().person.id, true).await.unwrap();
    kari.let_find(our_home, kari.me().await.unwrap().person.id, true).await.unwrap();
    let device = tempfile::tempdir().unwrap();
    let (emil, kari) = (Person::open(&emil, device.path()).await, Person::open(&kari, device.path()).await);
    emil.knows(2).await;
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
    emil.chats.change(ours, Wish::Rename("Still here".into())).unwrap();
    kari.sees("the new name", |view| (view.chat(ours)?.title == "Still here").then_some(())).await;
    kari.chats.say(theirs, "zwei").unwrap();
    emil.reads(theirs, "zwei").await;
    let kari = kari.close().await;
    other.switch_off().await;
    other.switch_on().await;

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
    other.stop().await;
}
