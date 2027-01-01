//! What somebody takes out of the hub, and whether they can bring it to another one.

mod common;

use std::{collections::BTreeSet, path::Path};

use common::{TestHub, family, fields, owner, people::Person, refusal, set_field};
use hub_client::{
    Topic,
    messenger::{Attachment, ChatKind, Content, Text},
    protocol::{
        Audience, Bytes, NewAlbum, NewFolder, NewNote, NewPost, NoteStays, ProblemCode,
        accounts::NewAccount,
        ai::{Content as Said, EntryBody, ScheduleChange, When as Rhythm},
        attachments::{Attachable, ChangeAttachments},
        calendar::{EventDetails, EventStatus, When},
        contacts::{Contact, Way, Ways},
        mail::{Change, Fits, FolderRole, NewLabel, NewRule, RuleDetails, TemplateContent},
        search::Named,
        wiki::{AppliesTo, BringWikiPage, SaveWikiPage, Topic as About, WikiFileCopy, WikiOrigin, private_lines},
    },
};
use hub_export::{Outcome, Part, Wanted, export};
use hub_import::{Choices, Hints, Import, look};
use hub_pretend_mail::{PretendMail, Skills};
use jiff::civil::date;
use parking_lot::Mutex;
use serde_json::json;
use uuid::Uuid;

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

fn dentist(calendar: Uuid) -> EventDetails {
    let day = date(2027, 5, 3);
    EventDetails {
        calendar,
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
        meeting: None,
    }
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
    let dentist = dentist(personal.id);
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
    let about = |applies_to, page| SaveWikiPage { applies_to: Some(applies_to), ..page };
    let mail = page(Audience::Private, "Mail", "Keep what the [[Tax: 2026]] is about");
    emil.save_wiki_page(&about(AppliesTo::Topic(About::mail()), mail)).await.unwrap();
    let skill = page(Audience::Private, "File taxes", "1. Look at [[Tax: 2026|the taxes]].");
    emil.save_wiki_page(&about(AppliesTo::WhenAsked, skill)).await.unwrap();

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
    let outcome = export(&emil.session, &chats, &mine, |now| heard.lock().push(now)).await.unwrap();
    let all = files(&mine.folder);
    let wanted = [
        "Assistant/Instructions/Private/Mail.md",
        "Assistant/Skills/Private/file-taxes/SKILL.md",
        "Calendars/Personal.ics",
        "Contacts/Private.vcf",
        "Messages/Anna/_chat.txt",
        "Messages/Anna/cat.jpg",
        "Private/Taxes/letter.txt",
        "Wiki/Private/Money/Index (2).md",
        "Wiki/Private/Money/Tax  2026.md",
        "Wiki/index.md",
    ];
    let is_for_a_hub = |name: &&String| name.starts_with("Data/") || name.starts_with("For another hub/");
    let (tables, rest): (BTreeSet<String>, BTreeSet<String>) =
        all.iter().cloned().partition(|name| is_for_a_hub(&name));
    assert_eq!(rest, wanted.map(str::to_owned).into());
    let known = [
        // Everybody starts with one.
        "Data/Private/To do lists.csv",
        "For another hub/Data/Private.json",
        "For another hub/Files.json",
        "For another hub/Messages.json",
        "For another hub/Wiki.json",
    ];
    assert_eq!(tables, known.map(str::to_owned).into());
    assert_eq!(outcome, Outcome { files: all.len(), left_out: vec![] });
    let heard = heard.into_inner();
    let last = heard.iter().rfind(|now| now.part == Part::Files).unwrap();
    assert_eq!(last.done, last.all);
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
    // What says how the assistant works is with the assistant. A skill is what other programs take.
    let mail = read("Assistant/Instructions/Private/Mail.md");
    assert!(
        mail.contains("\nKeep what the [Tax: 2026](../../../Wiki/Private/Money/Tax%20%202026.md) is about "),
        "{mail}"
    );
    let skill = "---\nname: file-taxes\ndescription: \"What to deduct\"\ndisable-model-invocation: true\n---\n\n\
                 1. Look at the taxes.\n";
    assert_eq!(read("Assistant/Skills/Private/file-taxes/SKILL.md"), skill);
    assert_eq!(read("Messages/Anna/cat.jpg"), "a cat");
    assert!(read("Contacts/Private.vcf").contains("FN:Plumber\r\n"));

    // Another hub understands the event, the contact and the chat, with who said what.
    let hints =
        Hints { names: vec!["Emil Müller".into()], today: jiff::ZonedDateTime::now().date(), month_first: false };
    let found = look(vec![mine.folder.clone()], &hints).things;
    assert_eq!(found.unreadable, []);
    let kinds = &found.data[0].kinds;
    assert_eq!((found.data[0].name.as_str(), kinds["event"], kinds["person"]), ("Private", 1, 1));
    let chat = &found.chats[0];
    assert_eq!((chat.title.as_str(), chat.is_group, chat.service.as_str()), ("Anna", false, "Private Home Hub"));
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

fn photo(seed: u8) -> Vec<u8> {
    let picture = image::RgbImage::from_fn(300, 200, |x, y| image::Rgb([x as u8, y as u8, seed]));
    let mut jpeg = std::io::Cursor::new(Vec::new());
    picture.write_to(&mut jpeg, image::ImageFormat::Jpeg).unwrap();
    jpeg.into_inner()
}

async fn one<T>(database: &mut sqlx::PgConnection, query: &str) -> T
where
    T: for<'r> sqlx::Decode<'r, sqlx::Postgres> + sqlx::Type<sqlx::Postgres> + Send + Unpin,
{
    let rows = sqlx::query_scalar(sqlx::AssertSqlSafe(query.to_owned())).fetch_all(database).await;
    let mut rows: Vec<T> = rows.unwrap_or_else(|error| panic!("{query}: {error}"));
    assert_eq!(rows.len(), 1, "{query}");
    rows.pop().unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn everything_comes_along_to_another_hub() {
    let (old, new) = tokio::join!(TestHub::start(), TestHub::start());
    let (emil, anna) = family(&old).await;
    let folder = tempfile::tempdir().unwrap();
    let on_disk = |name: &str, content: &[u8]| {
        let path = folder.path().join(name);
        std::fs::write(&path, content).unwrap();
        path
    };
    let (me, her) = (emil.me().await.unwrap(), anna.me().await.unwrap());

    // Files, and a photo with everything that people say about one.
    let new_folder =
        NewFolder { space: Audience::Private, parent: None, name: "Taxes".into(), keep_out_of_photos: false };
    let taxes = emil.create_folder(&new_folder).await.unwrap();
    let letter = on_disk("letter.txt", b"Dear Emil");
    let letter = emil.upload(&letter, Audience::Private, Some(taxes.id), |_| {}).await.unwrap();
    let lake = emil.upload(&on_disk("lake.jpg", &photo(7)), Audience::Private, None, |_| {}).await.unwrap();
    let sea = emil.upload(&on_disk("sea.jpg", &photo(9)), Audience::Private, None, |_| {}).await.unwrap();
    let album = NewAlbum { space: Audience::Private, name: "Summer".into() };
    emil.add_to_album(emil.create_album(&album).await.unwrap().id, lake.id).await.unwrap();
    emil.add_comment(Topic::File(lake.id), "The first swim").await.unwrap();
    emil.set_heart(Topic::File(lake.id), true).await.unwrap();

    // What is in tables: some that every hub has, and one that the assistant made.
    let personal = emil.calendars().await.unwrap().into_iter().find(|it| it.audience == Audience::Private).unwrap();
    let mut dentist = dentist(personal.id);
    dentist.notes = "Bring the card".into();
    let dentist = emil.add_event(&dentist).await.unwrap().id;
    let phones = vec![Way { label: "Work".into(), value: "+47 00 00 05 60".into() }];
    let plumber = Contact { name: "Plumber".into(), ways: Ways { phones, ..Ways::default() }, ..Contact::new() };
    emil.save_contact(&plumber).await.unwrap();
    let made = format!(
        "insert into to_dos (list, name, who)
             select id, 'Call the bank', '{me}' from entities where kind = 'list' and name = 'Tasks';
         create table plants (id int generated always as identity primary key, name text not null, photo uuid);
         comment on table plants is 'What grows in the garden';
         insert into plants (name, photo) values ('Rose', '{lake}');",
        me = me.person.id,
        lake = lake.id,
    );
    old.assists(Some(me.user_id), &made).await;
    set_field(&emil, her.person.id, Audience::Private, "Shoe size", "39").await;
    let milk =
        "insert into to_dos (list, name) select id, 'Milk' from entities where kind = 'list' and name = 'Shopping'";
    sqlx::query(milk).execute(&mut old.home().await).await.unwrap();

    // A chat with the assistant, written down the way the hub does it.
    let (chat, asked) = (Uuid::now_v7(), Uuid::now_v7());
    let made = format!(
        "insert into conversations (id, title, head_id, project_id) values ('{chat}', 'My photos', '{asked}', null);
         insert into entries (id, conversation_id, kind, body)
             values ('{asked}', '{chat}', 'person', json_build_object('kind', 'person', 'note', '', 'content',
                 json_build_array(json_build_object('type', 'text', 'text', 'Where was this?'),
                                  json_build_object('type', 'file', 'id', '{lake}', 'name', 'lake.jpg'))))",
        lake = lake.id,
    );
    let mut books = common::books(&old, me.user_id).await;
    sqlx::raw_sql(sqlx::AssertSqlSafe(made)).execute(&mut books).await.unwrap();

    let page = SaveWikiPage {
        of: Audience::Private,
        id: None,
        folder: "House".into(),
        name: "Boiler".into(),
        about: "How it works".into(),
        always: false,
        applies_to: None,
        private: true,
        text: "Turn the left valve first".into(),
        version: 0,
        shown: vec![],
        sources: vec![],
    };
    let boiler = emil.save_wiki_page(&page).await.unwrap().page.card.id;
    let skill = SaveWikiPage {
        folder: "Skills".into(),
        name: "Plan a week".into(),
        applies_to: Some(AppliesTo::Never),
        text: "Run `scripts/plan.py`".into(),
        ..page
    };
    let script = WikiFileCopy { path: "scripts/plan.py".into(), content: Bytes(b"print('Fish')".to_vec()) };
    let origin = WikiOrigin {
        from: "https://menu.example/".into(),
        version: "2".into(),
        digest: "a".into(),
        license: None,
        head: json!({ "compatibility": "Python" }).as_object().unwrap().clone(),
    };
    let skill = BringWikiPage { page: skill, files: vec![script], origin: Some(origin.clone()) };
    emil.bring_wiki_page(&skill).await.unwrap();

    // What the assistant does by itself, and what it has done once.
    let talk = Uuid::now_v7();
    let made = format!(
        r#"insert into conversations (id, kind, title) values ('{talk}', 'task', 'Morning');
           insert into schedules (conversation_id, title, instructions, words, rule, time_zone, own, enabled) values
               ('{talk}', 'Morning', 'Look at the calendar', 'Tell me what is on', '{{"cron": "0 7 * * MON-FRI"}}', 'UTC', true, true),
               ('{talk}', 'Trip', 'Book it', '', '{{"once": "2026-01-01T00:00:00Z"}}', 'UTC', true, false)"#
    );
    sqlx::raw_sql(sqlx::AssertSqlSafe(made)).execute(&mut books).await.unwrap();
    let boiler = Named::wiki_page(private_lines(boiler));
    let web = |address: &str| Attachable::Web { address: address.into(), title: "How to get there".into() };
    for (to, what) in [
        (Named::thing(dentist), vec![Attachable::file(letter.id), web("https://example.com/map")]),
        (Named::thing(plumber.id), vec![Attachable::file(lake.id), Attachable::Thing(boiler.clone())]),
        (boiler, vec![Attachable::file(letter.id)]),
    ] {
        emil.change_attachments(&to, &ChangeAttachments::add(what)).await.unwrap();
    }
    let swim = NewPost { text: "What a day".into(), photos: vec![sea.id], ..NewPost::default() };
    let swim = emil.write_post(&swim).await.unwrap();
    anna.add_comment(Topic::Post(swim.id), "Lovely").await.unwrap();
    let note = |text: &str| NewNote { text: text.into(), stays: NoteStays::UntilRemoved, ..NewNote::default() };
    let clean = emil.write_note(&note("The dishwasher is clean")).await.unwrap();
    let store = emil.write_note(&note("At the store")).await.unwrap();
    anna.remove_note(store.id).await.unwrap();

    let wanted = Wanted { folder: folder.path().join("out"), shared: true };
    let outcome = export(&emil, &[], &wanted, |_| {}).await.unwrap();
    assert_eq!(outcome.left_out, Vec::<String>::new());
    let all = files(&wanted.folder);
    let read =
        |name: &str| std::fs::read_to_string(wanted.folder.join(name)).unwrap_or_else(|_| panic!("{name}: {all:?}"));
    let to_dos = read("Data/Private/To dos.csv");
    assert!(to_dos.contains("Tasks,Call the bank,Emil Müller,"), "{to_dos}");
    assert_eq!(read("Data/Private/People details.csv"), "\u{feff}Name,Shoe size\r\nAnna,39\r\n");
    assert_eq!(read("Data/Private/Plants.csv"), "\u{feff}Name,Photo\r\nRose,lake.jpg\r\n");
    let photos = read("Data/Photos.csv");
    assert!(photos.contains(",Summer,,Emil Müller,Emil Müller: The first swim\r\n"), "{photos}");
    let attached = read("Data/Attachments.csv");
    let lake_is = attached.lines().find_map(|line| line.strip_prefix("Plumber,lake.jpg,")).unwrap();
    assert!(lake_is.starts_with("Photos (Private)/") && lake_is.ends_with("/lake.jpg"), "{lake_is}");
    let rows = [
        "\u{feff}Attached to,Attachment,Location",
        "Boiler,letter.txt,Private/Taxes/letter.txt",
        "Dentist,letter.txt,Private/Taxes/letter.txt",
        "Dentist,How to get there,https://example.com/map",
        &format!("Plumber,lake.jpg,{lake_is}"),
        "Plumber,Boiler,",
    ];
    assert_eq!(attached.lines().collect::<Vec<_>>(), rows);
    let post = all.iter().find(|name| name.starts_with("Posts/") && name.ends_with("What a day.md")).unwrap();
    let post = read(post);
    assert!(post.contains("\nWhat a day\n") && post.contains("sea.jpg)") && post.contains("\nLovely\n"), "{post}");
    let tasks = read("Assistant/Scheduled tasks.md");
    let morning =
        "# Scheduled tasks\n\n## Morning\n\nEvery weekday at 07:00\n\nTell me what is on\n\nLook at the calendar\n";
    assert_eq!(tasks, morning);
    assert_eq!(read("Assistant/Skills/Private/plan-a-week/scripts/plan.py"), "print('Fish')");
    let skill = "---\nname: plan-a-week\ndescription: \"How it works\"\ncompatibility: \"Python\"\n---\n\n\
                 Run `scripts/plan.py`\n";
    assert_eq!(read("Assistant/Skills/Private/plan-a-week/SKILL.md"), skill);
    let store_is_there =
        all.iter().find(|name| name.starts_with("Posts/") && name.ends_with("At the store.md")).unwrap();
    assert!(read(store_is_there).contains("\nNote, removed from the wall "));

    // Somebody else set up the other hub, and in it Emil goes by the same name.
    let there = owner(&new).await;
    let hints =
        Hints { names: vec!["Emil Müller".into()], today: jiff::ZonedDateTime::now().date(), month_first: false };
    let bring = async |choices: &Choices| {
        let found = look(vec![wanted.folder.clone()], &hints);
        assert_eq!((found.things.unreadable.len(), found.things.left_out.len()), (0, 0));
        assert!(found.things.calendars.is_empty(), "they are in the tables");
        let import = Import::new(there.clone(), found, choices.clone(), &folder.path().join("import")).unwrap();
        import.run().await.unwrap()
    };
    let choices = Choices { with_posts: true, ..Choices::default() };
    let outcome = bring(&choices).await;
    assert_eq!(outcome.failed, []);
    assert_eq!((outcome.photos, outcome.files, outcome.pages, outcome.posts, outcome.assistant), (2, 1, 2, 2, 1));
    assert_eq!(outcome.tasks, 1);
    assert!(outcome.entries > 0);

    let me = there.me().await.unwrap();
    let mut private = new.private(me.user_id).await;
    let lists = "select string_agg(e.name || ': ' || t.name, ', ' order by e.name) from to_dos t join entities e on e.id = t.list";
    assert_eq!(one::<String>(&mut private, lists).await, "Shopping: Milk, Tasks: Call the bank");
    let tasks = "select count(*) from entities where kind = 'list' and name = 'Tasks'";
    assert_eq!(one::<i64>(&mut private, tasks).await, 1, "there was one with this name already");
    let who = "select who from to_dos where name = 'Call the bank'";
    assert_eq!(one::<Uuid>(&mut private, who).await, me.person.id);
    let event = "select c.name || ': ' || e.name || ', ' || v.notes from events v join entities e on e.id = v.id
        join entities c on c.id = v.calendar_id";
    assert_eq!(one::<String>(&mut private, event).await, "Personal: Dentist, Bring the card");
    let contacts = there.contacts().await.unwrap().contacts;
    let mut names: Vec<_> = contacts.iter().map(|contact| contact.name.as_str()).collect();
    names.sort_unstable();
    assert_eq!(names, ["Anna", "Plumber"]);
    // Whoever does not live here comes along with everything that somebody has added about them.
    let shoes = (Audience::Private, "Shoe size".to_owned(), "39".to_owned());
    assert_eq!(fields(&there, her.person.id).await, [shoes]);

    let tree = there.tree(None).await.unwrap().items;
    let letter = tree.iter().find(|item| item.name == "letter.txt").unwrap();
    assert_eq!(tree.iter().find(|item| Some(item.id) == letter.parent).unwrap().name, "Taxes");
    let [lake, sea] = ["lake.jpg", "sea.jpg"].map(|name| tree.iter().find(|item| item.name == name).unwrap());
    // Everyone at home sees a post, and nothing else that came along.
    assert_eq!((lake.space, sea.space), (Audience::Private, Audience::Home));
    assert_eq!(new.finds::<Uuid>(Some(me.user_id), "select photo from plants where name = 'Rose'").await, lake.id);
    let details = there.details(lake.id).await.unwrap();
    assert_eq!((details.albums.len(), details.talk.hearts.len()), (1, 1));
    assert_eq!(details.talk.comments[0].text, "The first swim");
    let pages = there.wiki().await.unwrap();
    assert!(pages.iter().any(|page| page.folder == "House" && page.name == "Boiler" && page.of == Audience::Private));
    let attached = there.all_attachments().await.unwrap();
    let attached =
        attached.iter().flat_map(|with| with.attachments.iter().map(|it| (&*with.thing.title, it.what.name())));
    let pairs = [
        ("Boiler", "letter.txt"),
        ("Dentist", "letter.txt"),
        ("Dentist", "How to get there"),
        ("Plumber", "lake.jpg"),
        ("Plumber", "Boiler"),
    ];
    assert_eq!(attached.collect::<Vec<_>>(), pairs);
    let skill = pages.iter().find(|page| page.name == "Plan a week").unwrap();
    assert_eq!(skill.applies_to, Some(AppliesTo::Never));
    assert_eq!(there.wiki_page(skill.of, skill.id).await.unwrap().origin, Some(origin));
    assert_eq!(there.wiki_file(skill.of, skill.id, "scripts/plan.py", None).await.unwrap(), b"print('Fish')");
    // The other hub may still do it, so it does nothing here before somebody turns it on.
    let tasks = there.ai().schedules().await.unwrap();
    let [task] = tasks.as_slice() else { panic!("{tasks:?}") };
    assert_eq!((task.title.as_str(), task.words.as_str(), task.enabled), ("Morning", "Tell me what is on", false));
    assert_eq!((&task.when, task.next_at), (&Rhythm::Cron("0 7 * * MON-FRI".into()), None));
    let on = ScheduleChange { enabled: Some(true), ..ScheduleChange::default() };
    let task = there.ai().change_schedule(task.id, &on).await.unwrap();
    assert!(task.enabled && task.next_at.is_some());
    // What somebody has deleted does not come back.
    there.ai().remove_schedule(task.id).await.unwrap();
    let posts = there.all_posts().await.unwrap();
    assert_eq!((posts.len(), posts[0].text.as_str(), posts[0].at), (1, "What a day", swim.at));
    assert_eq!(posts[0].photos[0].id, sea.id);
    // Only what is on the wall comes along, and nobody has to write it again.
    let wall = there.notes().await.unwrap().notes;
    assert_eq!((wall.len(), wall[0].id, wall[0].at), (1, clean.id, clean.at));

    let asked = there.ai().conversation(chat).await.unwrap().entries.remove(0).body;
    let EntryBody::Person { content } = asked else { panic!("{asked:?}") };
    assert!(matches!(&content[1], Said::File { id, .. } if *id == lake.id), "{content:?}");

    // Once more, and there is nothing new. Whoever wants it can share what others saw in the other home.
    let again = bring(&choices).await;
    assert_eq!((again.entries, again.pages, again.assistant, again.failed.len()), (0, 0, 0, 0), "{again:?}");
    assert_eq!((again.tasks, there.ai().schedules().await.unwrap().len()), (0, 0));
    assert_eq!((there.all_posts().await.unwrap().len(), there.notes().await.unwrap().notes.len()), (1, 1));
    let shared = Choices { shared_data: ["Everyone at home".to_owned()].into(), ..Choices::default() };
    bring(&shared).await;
    let milk = "select e.name from to_dos t join entities e on e.id = t.list where t.name = 'Milk'";
    assert_eq!(one::<String>(&mut new.home().await, milk).await, "Shopping");

    // Nobody gets at what belongs to others.
    let circle = Audience::Circle(Uuid::now_v7());
    assert_eq!(refusal(there.take_data(circle).await.unwrap_err()), ProblemCode::NotFound);
    let (old, new) = tokio::join!(old.running.stop(), new.running.stop());
    old.and(new).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn labels_rules_and_templates_for_email_come_along() {
    const EMIL: &str = "emil@post.example";
    let service = PretendMail::start(Skills::ALL).await.unwrap();
    service.add_mailbox(EMIL, "abcd efgh");
    let start = || TestHub::start_with(|config| config.mail_service = Some(service.address().to_owned()));
    let (old, new) = tokio::join!(start(), start());
    let (emil, there) = tokio::join!(owner(&old), owner(&new));

    let mailbox = emil.add_mailbox(&NewAccount::mailbox(EMIL, "abcd efgh")).await.unwrap();
    let bills = emil.add_mail_label(&NewLabel { name: "Bills".into(), color: Some("#0088FF".into()) }).await.unwrap();
    let from = |who: &str| Fits { from: vec![who.into()], ..Fits::default() };
    let label = vec![Change::Label { label: bills.id, on: true }, Change::Move(FolderRole::Archive)];
    let everywhere = RuleDetails { mailbox: None, fits: from("@power.example"), changes: label, is_on: true };
    let read = vec![Change::Read(true)];
    let only_here = RuleDetails { mailbox: Some(mailbox.id), fits: from("@news.example"), changes: read, is_on: false };
    for details in [everywhere, only_here] {
        emil.add_mail_rule(&NewRule { details, also_old: false, task: None }).await.unwrap();
    }
    let thanks = TemplateContent { name: "Thanks".into(), subject: "Thank you".into(), text: "Dear all".into() };
    emil.add_mail_template(&thanks).await.unwrap();

    let folder = tempfile::tempdir().unwrap();
    let wanted = Wanted { folder: folder.path().join("out"), shared: true };
    export(&emil, &[], &wanted, |_| {}).await.unwrap();
    let text = std::fs::read_to_string(wanted.folder.join("Mail/Labels, rules and templates.md")).unwrap();
    let all = "## Labels\n\n- Bills\n\n## Rules\n\n- From @power.example: label “Bills”, archive\n\
               - From @news.example: mark as read (only in emil@post.example, turned off)\n\n\
               ## Templates\n\n### Thanks\n\nThank you\n\nDear all\n";
    assert_eq!(text, all);

    let hints = Hints { names: vec![], today: jiff::ZonedDateTime::now().date(), month_first: false };
    let bring = async || {
        let found = look(vec![wanted.folder.clone()], &hints);
        assert_eq!((found.things.mail[0].count, found.things.left_out.len()), (4, 0));
        let import = Import::new(there.clone(), found, Choices::default(), &folder.path().join("import")).unwrap();
        import.run().await.unwrap()
    };
    // Without the mailbox, everything comes along that does not need it. The rest says what to do.
    let first = bring().await;
    assert_eq!(first.mail, 3);
    let why = "Connect emil@post.example in Mail, and then import again";
    assert_eq!(first.failed, [("From @news.example".to_owned(), why.to_owned())]);
    let mailbox = there.add_mailbox(&NewAccount::mailbox(EMIL, "abcd efgh")).await.unwrap();
    let second = bring().await;
    assert_eq!((second.mail, second.failed), (1, vec![]));
    let labels = there.mail_labels().await.unwrap();
    let bills = labels.iter().find(|label| label.name == "Bills").unwrap();
    assert_eq!(bills.color, "#0088FF");
    let rules = there.mail_rules().await.unwrap();
    let [everywhere, only_here] = rules.as_slice() else { panic!("{rules:?}") };
    assert_eq!(everywhere.details.changes[0], Change::Label { label: bills.id, on: true });
    assert!(everywhere.details.is_on && !only_here.details.is_on);
    assert_eq!((everywhere.details.mailbox, only_here.details.mailbox), (None, Some(mailbox.id)));
    let templates = there.mail_templates().await.unwrap();
    assert_eq!(templates[0].content, thanks);

    // What somebody has changed or deleted here stays that way.
    let changed = RuleDetails { is_on: true, fits: from("@paper.example"), ..only_here.details.clone() };
    there.change_mail_rule(only_here.id, &changed).await.unwrap();
    there.remove_mail_rule(everywhere.id).await.unwrap();
    there.remove_mail_template(templates[0].id).await.unwrap();
    let third = bring().await;
    assert_eq!((third.mail, third.failed), (0, vec![]));
    let rules = there.mail_rules().await.unwrap();
    assert_eq!(rules.iter().map(|rule| &rule.details).collect::<Vec<_>>(), [&changed]);
    assert_eq!(there.mail_templates().await.unwrap(), []);
}
