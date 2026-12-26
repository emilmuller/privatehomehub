//! What somebody takes out of the hub, and whether they can bring it to another one.

mod common;

use std::{collections::BTreeSet, path::Path, sync::Mutex};

use common::{TestHub, family, people::Person};
use hub_client::{
    messenger::{Attachment, ChatKind, Content, Text},
    protocol::{
        Audience, NewFolder,
        calendar::{EventDetails, EventStatus, When},
        contacts::{Contact, Way, Ways},
        wiki::SaveWikiPage,
    },
};
use hub_export::{Outcome, Part, Wanted, export};
use hub_import::{Hints, look};
use jiff::civil::date;

/// Every file in a folder, by the way to it.
fn files(folder: &Path) -> BTreeSet<String> {
    fn add(folder: &Path, top: &Path, all: &mut BTreeSet<String>) {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            match path.is_dir() {
                true => add(&path, top, all),
                false => drop(all.insert(path.strip_prefix(top).unwrap().to_str().unwrap().replace('\\', "/"))),
            }
        }
    }
    let mut all = BTreeSet::new();
    add(folder, folder, &mut all);
    all
}

#[tokio::test(flavor = "multi_thread")]
async fn people_take_their_things_along() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let folder = tempfile::tempdir().unwrap();
    let on_disk = |name: &str, content: &str| {
        let path = folder.path().join(name);
        std::fs::write(&path, content).unwrap();
        path
    };

    let taxes = emil
        .create_folder(&NewFolder {
            space: Audience::Private,
            parent: None,
            name: "Taxes".into(),
            keep_out_of_photos: false,
        })
        .await
        .unwrap();
    for (name, space, parent) in
        [("letter.txt", Audience::Private, Some(taxes.id)), ("recipe.txt", Audience::Home, None)]
    {
        emil.upload(&on_disk(name, name), space, parent, |_| {}).await.unwrap();
    }
    anna.upload(&on_disk("secret.txt", "for nobody"), Audience::Private, None, |_| {}).await.unwrap();
    let personal = emil.calendars().await.unwrap().into_iter().find(|it| it.audience == Audience::Private).unwrap();
    let day = date(2027, 5, 3);
    let dentist = EventDetails {
        calendar: personal.id,
        title: "Dentist".into(),
        when: When::Days { first: day, last: day },
        repeat: None,
        location: String::new(),
        notes: String::new(),
        color: None,
        icon: None,
        busy: true,
        status: EventStatus::Confirmed,
        reminders: vec![],
        people: vec![],
        guests: None,
        about: vec![],
        meeting: None,
    };
    emil.add_event(&dentist).await.unwrap();
    let plumber = Contact {
        name: "Plumber".into(),
        ways: Ways { phones: vec![Way { label: "Work".into(), value: "+47 00 00 05 60".into() }], ..Ways::default() },
        ..Contact::new()
    };
    emil.save_contact(&plumber).await.unwrap();
    let page = |of, name: &str, text: &str| SaveWikiPage {
        of,
        id: None,
        folder: "Money".into(),
        name: name.into(),
        about: "What to deduct".into(),
        always: false,
        applies_to: None,
        private: of == Audience::Private,
        text: text.into(),
        version: 0,
        shown: vec![],
        sources: vec![],
    };
    emil.save_wiki_page(&page(Audience::Home, "Trips", "To Oslo in May")).await.unwrap();
    emil.save_wiki_page(&page(Audience::Private, "Index", "Follows [[Tax: 2026|the taxes]]")).await.unwrap();
    emil.save_wiki_page(&page(Audience::Private, "Tax: 2026", "Trips to Oslo, see the index of prices")).await.unwrap();

    let emil = Person::open(&emil, folder.path()).await;
    let anna = Person::open(&anna, folder.path()).await;
    emil.knows(2).await;
    let chat = emil.chats.start(ChatKind::Direct, "", "", &[anna.address], false).unwrap();
    emil.chats.say(chat, "Hello!\nAre you there?").unwrap();
    anna.reads(chat, "Hello!\nAre you there?").await;
    let sent = anna.session.send_chat_bytes(chat, "a cat".into()).await.unwrap();
    let cat = Attachment {
        id: sent.id,
        key: sent.key,
        name: "cat.jpg".into(),
        media: "image/jpeg".into(),
        size: 5,
        shape: None,
        glimpse: None,
        preview: None,
        seconds: None,
        waves: None,
    };
    anna.chats.say(chat, Content::Text(Text { text: "Look".into(), files: vec![cat], ..Text::default() })).unwrap();
    emil.reads(chat, "Look").await;
    let chats = emil.chats.view().borrow().chats.clone();

    // Only what is his, and what others wrote to him.
    let mine = Wanted { folder: folder.path().join("mine"), shared: false };
    let heard = Mutex::new(Vec::new());
    let outcome = export(&emil.session, &chats, &mine, |now| heard.lock().unwrap().push(now)).await.unwrap();
    let all = files(&mine.folder);
    let wanted = [
        "Calendars/Personal.ics",
        "Contacts/Private.vcf",
        "Messages/Anna/_chat.txt",
        "Messages/Anna/cat.jpg",
        "Private/Taxes/letter.txt",
        "Wiki/Private/Money/Index (2).md",
        "Wiki/Private/Money/Tax  2026.md",
        "Wiki/index.md",
    ];
    assert_eq!(all, wanted.map(str::to_owned).into());
    assert_eq!(outcome, Outcome { files: wanted.len(), left_out: vec![] });
    let heard = heard.into_inner().unwrap();
    let last = heard.last().unwrap();
    assert_eq!((last.part, last.done), (Part::Files, last.all));
    let read = |name: &str| std::fs::read_to_string(mine.folder.join(name)).unwrap();
    assert_eq!(read("Private/Taxes/letter.txt"), "letter.txt");
    // It also says who wrote it, and where each line is from. Pages that are not there are no links.
    let page = read("Wiki/Private/Money/Tax  2026.md");
    let (head, text) = page.strip_prefix("---\n").unwrap().split_once("\n---\n").unwrap();
    let begin = "type: Wiki page\ntitle: \"Tax: 2026\"\ndescription: \"What to deduct\"\ntags: [\"Money\"]\n\
                 generated: { by: \"human:Emil-Müller\", at: \"";
    assert!(head.starts_with(begin), "{head}");
    assert!(head.contains("\nsources:\n  - id: \"emil-müller\"\n    resource: \"urn:uuid:"), "{head}");
    assert!(head.contains("\n    author: \"human:Emil-Müller\"\n"), "{head}");
    let begin =
        "\n# Tax: 2026\n\nTrips to Oslo, see the index of prices [^emil-müller]\n\n[^emil-müller]: written here, ";
    assert!(text.starts_with(begin), "{text}");
    let index = read("Wiki/Private/Money/Index (2).md");
    assert!(index.contains("\nFollows [the taxes](Tax%20%202026.md) [^emil-müller]\n"), "{index}");
    let index = read("Wiki/index.md");
    assert!(index.starts_with("---\nokf_version: \"0.3\"\n"), "{index}");
    let pages = "\n# Private / Money\n\n* [Index](Private/Money/Index%20%282%29.md) - What to deduct\n\
                 * [Tax: 2026](Private/Money/Tax%20%202026.md) - What to deduct\n";
    assert!(index.ends_with(pages), "{index}");
    assert_eq!(read("Messages/Anna/cat.jpg"), "a cat");
    assert!(read("Contacts/Private.vcf").contains("FN:Plumber\r\n"));

    // Another hub understands the calendar and the chat, with who said what.
    let hints =
        Hints { names: vec!["Emil Müller".into()], today: jiff::ZonedDateTime::now().date(), month_first: false };
    let found = look(vec![mine.folder.clone()], &hints).things;
    assert_eq!(found.unreadable, []);
    assert_eq!(found.calendars.iter().map(|it| (it.name.as_str(), it.events)).collect::<Vec<_>>(), [("Personal", 1)]);
    let chat = &found.chats[0];
    assert_eq!((chat.title.as_str(), chat.is_group), ("Anna", false));
    let said: Vec<_> = chat
        .lines
        .iter()
        .map(|line| (chat.people[line.from.unwrap()].as_str(), line.text.as_str(), line.file.is_some()))
        .collect();
    assert_eq!(said, [("Emil Müller", "Hello!\nAre you there?", false), ("Anna", "", true), ("Anna", "Look", false)]);

    // What is there stays, and what is missing comes. With what everyone shares, it is more.
    std::fs::remove_file(mine.folder.join("Private/Taxes/letter.txt")).unwrap();
    let everything = Wanted { shared: true, ..mine };
    export(&emil.session, &chats, &everything, |_| {}).await.unwrap();
    let all = files(&everything.folder);
    assert!(wanted.iter().all(|name| all.contains(*name)), "{all:?}");
    assert!(all.contains("Everyone at home/recipe.txt") && !all.iter().any(|name| name.contains("secret")), "{all:?}");
    let page = std::fs::read_to_string(everything.folder.join("Wiki/Private/Money/Tax  2026.md")).unwrap();
    assert!(page.contains("\n[Trips](../../Everyone%20at%20home/Money/Trips.md) to Oslo, "), "{page}");
    drop((emil, anna));
    hub.running.stop().await.unwrap();
}
