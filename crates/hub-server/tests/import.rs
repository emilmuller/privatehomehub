//! What people bring along from other services, from made-up exports to the hub and to their other devices.

mod common;

use std::{
    collections::{BTreeMap, HashMap},
    io::{Cursor, Write},
    path::{Path, PathBuf},
    time::Duration,
};

use common::{TestHub, family, refusal};
use hub_client::{
    Hub as FoundHub, OldChat, OldMessage, Session,
    protocol::{
        ChangeFile, Destination, FileKind, ProblemCode, Space,
        calendar::{AgendaRequest, Calendar, DeleteEvent, Occurrence, Scope},
    },
};
use hub_import::{Choices, Hints, Import, Outcome, look, unfinished};
use jiff::civil::date;
use zip::{ZipWriter, write::SimpleFileOptions};

fn hints() -> Hints {
    Hints { names: vec!["Emil Müller".into(), "Emil".into()], today: date(2026, 12, 23), month_first: false }
}

fn zip(folder: &Path, name: &str, files: &[(&str, Vec<u8>)]) -> PathBuf {
    let path = folder.join(name);
    let mut zip = ZipWriter::new(std::fs::File::create(&path).unwrap());
    for (name, content) in files {
        zip.start_file(*name, SimpleFileOptions::default()).unwrap();
        zip.write_all(content).unwrap();
    }
    zip.finish().unwrap();
    path
}

/// Looks at files and brings everything that is in them.
async fn bring(session: &Session, folder: &Path, paths: &[&PathBuf], choices: Choices) -> Outcome {
    let found = look(paths.iter().map(|path| (*path).clone()).collect(), &hints());
    assert_eq!(found.things.unreadable, []);
    let import = Import::new(session.clone(), found, choices, folder).unwrap();
    let outcome = import.run().await.unwrap();
    assert_eq!(import.photos().len(), outcome.photos);
    assert!(unfinished(folder).is_none());
    outcome
}

fn photo(seed: u8) -> Vec<u8> {
    let mut noise = u32::from(seed) + 1;
    let picture = image::RgbImage::from_fn(300, 200, |x, _| {
        noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        image::Rgb([x as u8, (noise >> 24) as u8, seed])
    });
    let mut jpeg = Cursor::new(Vec::new());
    picture.write_to(&mut jpeg, image::ImageFormat::Jpeg).unwrap();
    jpeg.into_inner()
}

/// What Google writes beside a photo.
fn note(title: &str, seconds: i64, more: &str) -> Vec<u8> {
    format!(r#"{{"title": "{title}", "photoTakenTime": {{"timestamp": "{seconds}", "formatted": "x"}}{more}}}"#).into()
}

const YEAR: &str = "Takeout/Google Photos/Photos from 2023";
const ALBUM: &str = "Takeout/Google Photos/Summer at the lake";

/// An export in two parts. The notes about some photos are in the other one, as Google does it.
fn takeout(folder: &Path) -> [PathBuf; 2] {
    let at = |folder: &str, name: &str| format!("{folder}/{name}");
    let told = r#", "description": "The first swim", "favorited": true, "geoData": {"latitude": 59.5, "longitude": 10.25, "altitude": 1.0}"#;
    let first = [
        (at(YEAR, "IMG_1.jpg"), photo(1)),
        (at(YEAR, "IMG_2.jpg"), photo(2)),
        (at(YEAR, "IMG_2-edited.jpg"), photo(3)),
        (at(YEAR, "IMG_3.jpg"), photo(4)),
        (at(YEAR, "IMG_3.MP4"), b"a clip that moves".to_vec()),
        (
            at(YEAR, "IMG_2.jpg.supplemental-metadata.json"),
            note("IMG_2.jpg", 1_688_000_200, r#", "geoData": {"latitude": 0.0, "longitude": 0.0, "altitude": 0.0}"#),
        ),
        (at(ALBUM, "metadata.json"), br#"{"title": "Summer at the lake"}"#.to_vec()),
        (at(ALBUM, "IMG_1.jpg"), photo(1)),
    ];
    let second = [
        (at(YEAR, "IMG_1.jpg.supplemental-metadata.json"), note("IMG_1.jpg", 1_688_000_100, told)),
        (at(YEAR, "IMG_3.jpg.supplemental-metadata.json"), note("IMG_3.jpg", 1_688_000_300, "")),
        (at(YEAR, "IMG_4.jpg"), photo(5)),
        (at(YEAR, "IMG_4.jpg.supplemental-metadata.json"), note("IMG_4.jpg", 1_688_000_400, "")),
        (at(YEAR, "IMG_5.jpg"), photo(6)),
        (at(YEAR, "IMG_5.jpg.supplemental-metadata.json"), note("IMG_5.jpg", 1_688_000_500, r#", "trashed": true"#)),
    ];
    let write = |name: &str, files: &[(String, Vec<u8>)]| {
        let files: Vec<_> = files.iter().map(|(name, content)| (name.as_str(), content.clone())).collect();
        zip(folder, name, &files)
    };
    [write("takeout-20261201T101500Z-1-001.zip", &first), write("takeout-20261201T101500Z-1-002.zip", &second)]
}

async fn photos(session: &Session) -> Vec<(String, String)> {
    let all = session.photos(None, None).await.unwrap();
    all.into_iter().map(|file| (file.name, file.taken_at.to_string())).collect()
}

#[tokio::test]
async fn google_photos() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let device = tempfile::tempdir().unwrap();
    let memory = device.path().join("import");
    let [first, second] = takeout(device.path());

    let found = look(vec![second.clone()], &hints());
    assert_eq!((found.missing_parts, found.things.in_trash), (vec![1], 1));
    assert!(found.things.left_out.is_empty());

    // One part alone already works, although it does not know much.
    let outcome = bring(&emil, &memory, &[&first], Choices::default()).await;
    assert_eq!((outcome.photos, outcome.failed.len()), (3, 0));
    let outcome = bring(&emil, &memory, &[&first, &second], Choices::default()).await;
    assert_eq!((outcome.photos, outcome.failed.len()), (4, 0));
    let all = [
        ("IMG_4.jpg".into(), "2023-06-29T01:00:00Z".into()),
        ("IMG_3.jpg".into(), "2023-06-29T00:58:20Z".into()),
        ("IMG_2.jpg".into(), "2023-06-29T00:56:40Z".into()),
        ("IMG_1.jpg".into(), "2023-06-29T00:55:00Z".into()),
    ];
    assert_eq!(photos(&emil).await, all);

    // What Google knew is here too.
    let files = emil.photos(None, None).await.unwrap();
    let lake = emil.details(files[3].id).await.unwrap();
    assert_eq!(lake.file.place, Some((59.5, 10.25)));
    assert_eq!(
        (lake.talk.comments[0].text.as_str(), lake.talk.hearts.len(), lake.albums.len()),
        ("The first swim", 1, 1)
    );
    let album = &emil.albums().await.unwrap()[0];
    assert_eq!((album.name.as_str(), album.count), ("Summer at the lake", 1));
    let parts = async |at: usize| {
        let parts = emil.details(files[at].id).await.unwrap().parts;
        parts.into_iter().map(|part| (part.name, part.kind)).collect::<Vec<_>>()
    };
    assert_eq!(parts(1).await, [("IMG_3.MP4".into(), FileKind::Part)]);
    assert_eq!(parts(2).await, [("IMG_2.jpg".into(), FileKind::Part)]);
    let clip = emil.details(files[1].id).await.unwrap().parts[0].id;
    assert_eq!(emil.content(clip, 0..100).await.unwrap(), "a clip that moves");

    // It belongs to Emil alone until he shares it. A part goes where its photo goes.
    assert!(anna.photos(None, None).await.unwrap().is_empty() && anna.albums().await.unwrap().is_empty());
    assert_eq!(refusal(anna.file(clip).await.unwrap_err()), ProblemCode::NotFound);
    let share =
        ChangeFile { move_to: Some(Destination { space: Space::Household, parent: None }), ..Default::default() };
    emil.change_file(files[1].id, &share).await.unwrap();
    assert_eq!(anna.content(clip, 0..100).await.unwrap(), "a clip that moves");

    // Once more, with another device that remembers nothing. Whatever changed here stays.
    let rename = ChangeFile { name: Some("Swim.jpg".into()), ..Default::default() };
    emil.change_file(files[3].id, &rename).await.unwrap();
    emil.remove_from_album(album.id, files[3].id).await.unwrap();
    emil.move_to_trash(files[0].id).await.unwrap();
    emil.move_to_trash(files[2].id).await.unwrap();
    emil.erase(files[2].id).await.unwrap();
    let outcome = bring(&emil, &device.path().join("other"), &[&second, &first], Choices::default()).await;
    assert_eq!((outcome.photos, outcome.deleted, outcome.failed.len()), (2, 2, 0));
    assert_eq!(photos(&emil).await, [all[1].clone(), ("Swim.jpg".into(), all[3].1.clone())]);
    assert_eq!(emil.details(files[3].id).await.unwrap().talk.comments.len(), 1);
    assert_eq!(emil.albums().await.unwrap()[0].count, 0);
    assert_eq!(emil.trash().await.unwrap().len(), 1);

    // Somebody else with the same photos gets their own.
    let outcome = bring(&anna, &device.path().join("anna"), &[&first, &second], Choices::default()).await;
    assert_eq!((outcome.photos, outcome.failed.len()), (4, 0));
    assert_eq!(anna.photos(None, None).await.unwrap().len(), 4);
    assert_eq!(emil.photos(None, None).await.unwrap().len(), 2);
    hub.running.stop().await.unwrap();
}

#[tokio::test]
async fn an_import_goes_on_after_any_interruption() {
    let hub = TestHub::start().await;
    let (emil, _) = family(&hub).await;
    let device = tempfile::tempdir().unwrap();
    let memory = device.path().join("import");
    // One that takes more than a moment.
    let long: Vec<u8> = noise(24 << 20);
    let files: Vec<(String, Vec<u8>)> = (0..30)
        .map(|number| (format!("Phone/IMG_{number}.jpg"), photo(number)))
        // The same photo several times, which are on their way at the same moment.
        .chain((0..5).map(|copy| (format!("Copies/{copy}.jpg"), photo(200))))
        .chain([("Phone/long.mov".to_owned(), long.clone())])
        .collect();
    let files: Vec<_> = files.iter().map(|(name, content)| (name.as_str(), content.clone())).collect();
    let phone = zip(device.path(), "phone.zip", &files);
    let chat = zip(device.path(), "WhatsApp Chat with Anna.zip", &[("WhatsApp Chat with Anna.txt", talk(0..900))]);

    // The app is closed again and again, wherever it is.
    let mut plan = Some((vec![phone, chat], Choices::default()));
    let mut patience = Duration::from_millis(10);
    let mut stops = 0;
    while let Some((paths, choices)) = plan {
        let import = Import::new(emil.clone(), look(paths, &hints()), choices, &memory).unwrap();
        if tokio::time::timeout(patience, import.run()).await.is_err() {
            stops += 1;
            patience = patience * 5 / 4;
        }
        plan = unfinished(&memory).map(|plan| (plan.paths, plan.choices));
    }
    assert!(stops > 5, "{stops}");
    let all = emil.photos(None, None).await.unwrap();
    assert_eq!(all.len(), 32);
    let clip = all.iter().find(|file| file.kind == FileKind::Video).unwrap();
    let copy = device.path().join("copy");
    emil.download(clip.id, &copy).await.unwrap();
    assert!(std::fs::read(copy).unwrap() == long);
    let chats = emil.old_chats().await.unwrap();
    assert_eq!((chats.len(), chats[0].count()), (1, 901));

    // The hub goes away in the middle. The import waits and nobody has to do anything.
    let more: Vec<(String, Vec<u8>)> = (100..160).map(|n| (format!("IMG_{n}.jpg"), photo(n))).collect();
    let more: Vec<_> = more.iter().map(|(name, content)| (name.as_str(), content.clone())).collect();
    let more = zip(device.path(), "more.zip", &more);
    let import = Import::new(emil.clone(), look(vec![more], &hints()), Choices::default(), &memory).unwrap();
    let mut progress = import.progress();
    let (outcome, hub) = tokio::join!(import.run(), async {
        progress.wait_for(|progress| progress.photos.done > 5).await.unwrap();
        hub.restart().await
    });
    let outcome = outcome.unwrap();
    assert_eq!((outcome.photos, outcome.failed), (60, vec![]));
    assert_eq!(emil.photos(None, None).await.unwrap().len(), 92);
    hub.running.stop().await.unwrap();
}

/// Content that cannot be made smaller.
fn noise(len: usize) -> Vec<u8> {
    let mut noise = 1_u64;
    let next = std::iter::repeat_with(|| {
        noise ^= noise << 13;
        noise ^= noise >> 7;
        noise ^= noise << 17;
        noise.to_le_bytes()
    });
    next.take(len / 8).flatten().collect()
}

fn ics(name: &str, events: &[(&str, &str, &str)]) -> Vec<u8> {
    let events: String = events
        .iter()
        .map(|(uid, title, day)| {
            format!(
                "BEGIN:VEVENT\r\nUID:{uid}@google.com\r\nDTSTAMP:20261201T101500Z\r\nSUMMARY:{title}\r\n\
                 DTSTART:{day}T100000Z\r\nDTEND:{day}T110000Z\r\nEND:VEVENT\r\n"
            )
        })
        .collect();
    format!(
        "BEGIN:VCALENDAR\r\nPRODID:-//Google Inc//Google Calendar 70.9054//EN\r\nVERSION:2.0\r\n\
         X-WR-CALNAME:{name}\r\nX-WR-TIMEZONE:Europe/Oslo\r\n{events}END:VCALENDAR\r\n"
    )
    .into()
}

async fn agenda(session: &Session) -> Vec<Occurrence> {
    let (from, to) = (date(2027, 5, 1), date(2027, 5, 31));
    let request = AgendaRequest { from, to, time_zone: "UTC".into(), calendars: vec![] };
    session.agenda(&request).await.unwrap().occurrences
}

#[tokio::test]
async fn google_calendar() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let device = tempfile::tempdir().unwrap();
    let memory = device.path().join("import");
    let titles = async || {
        let mut titles: Vec<String> = agenda(&emil).await.into_iter().map(|event| event.title).collect();
        titles.sort_unstable();
        titles
    };
    let work = [("a", "Dentist", "20270503"), ("b", "Meeting", "20270504"), ("c", "Lunch", "20270505")];
    let export = zip(
        device.path(),
        "emil@example.com.ical.zip",
        &[
            ("emil@example.com.ics", ics("emil@example.com", &work)),
            ("Football.ics", ics("Football", &[("d", "Training", "20270506")])),
            ("Boring.ics", ics("Boring", &[("e", "Nothing", "20270507")])),
        ],
    );
    let choices = Choices { without_calendars: ["Boring".to_owned()].into(), ..Default::default() };
    let outcome = bring(&emil, &memory, &[&export], choices.clone()).await;
    assert_eq!((outcome.events, outcome.failed), (4, vec![]));
    assert_eq!(titles().await, ["Dentist", "Lunch", "Meeting", "Training"]);
    let names = |calendars: Vec<Calendar>| -> Vec<String> {
        calendars.into_iter().map(|calendar| calendar.details.name).collect()
    };
    let before = names(emil.calendars().await.unwrap());
    assert!(before.contains(&"Football".to_owned()) && !before.iter().any(|name| name.contains('@')), "{before:?}");
    assert!(agenda(&anna).await.is_empty());
    assert!(!names(anna.calendars().await.unwrap()).contains(&"Football".to_owned()));

    // One is deleted here. Weeks later, a new export has one that moved and one more.
    let lunch = agenda(&emil).await.into_iter().find(|event| event.title == "Lunch").unwrap();
    let whole = DeleteEvent { scope: Scope::All, original: None, undo: None };
    emil.delete_event(lunch.event.unwrap(), &whole).await.unwrap();
    let work = [
        ("a", "Dentist (new)", "20270513"),
        ("b", "Meeting", "20270504"),
        ("c", "Lunch", "20270505"),
        ("f", "Party", "20270520"),
    ];
    let newer = zip(device.path(), "newer.zip", &[("emil@example.com.ics", ics("emil@example.com", &work))]);
    let outcome = bring(&emil, &memory, &[&newer], choices).await;
    assert_eq!(outcome.events, 1);
    assert_eq!(titles().await, ["Dentist (new)", "Meeting", "Party", "Training"]);
    assert_eq!(names(emil.calendars().await.unwrap()), before);
    hub.running.stop().await.unwrap();
}

/// A message every ten minutes, as an Android phone exports it. Every hundredth has a photo.
fn talk(numbers: std::ops::Range<i64>) -> Vec<u8> {
    talk_with(numbers, true)
}

fn talk_with(numbers: std::ops::Range<i64>, with_files: bool) -> Vec<u8> {
    let start = date(2023, 1, 1).at(0, 0, 0, 0);
    let mut text = "01/01/2023, 00:00 - Messages and calls are end-to-end encrypted. Tap to learn more.\n".to_owned();
    for number in numbers {
        let at = start.checked_add(jiff::Span::new().minutes(number * 10)).unwrap().strftime("%d/%m/%Y, %H:%M");
        let who = if number % 3 == 0 { "Emil" } else { "Anna Berg" };
        let what = match number % 100 {
            50 if with_files => format!("IMG-{number}.jpg (file attached)\nLook at {number}"),
            50 => "<Media omitted>".into(),
            _ => format!("Message {number}\nwith more"),
        };
        text += &format!("{at} - {who}: {what}\n");
    }
    text.into()
}

async fn messages(session: &Session, chat: &OldChat) -> Vec<OldMessage> {
    let mut all = Vec::new();
    for page in &chat.pages {
        all.extend(session.old_page(chat.id, page.id).await.unwrap());
    }
    all
}

fn walk(folder: &Path) -> usize {
    let Ok(entries) = std::fs::read_dir(folder) else { return 0 };
    entries.map(|e| e.unwrap().path()).map(|path| if path.is_dir() { walk(&path) } else { 1 }).sum()
}

#[tokio::test]
async fn whatsapp_chats() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let device = tempfile::tempdir().unwrap();
    let memory = device.path().join("import");
    const TEXT: &str = "WhatsApp Chat with Anna Berg.txt";
    // With photos, WhatsApp only hands out the newest messages. Without, it goes back further.
    let mut files = vec![(TEXT.to_owned(), talk(1000..2000))];
    files.extend((1050..2000).step_by(100).map(|n| (format!("IMG-{n}.jpg"), photo((n / 100) as u8))));
    let files: Vec<_> = files.iter().map(|(name, content)| (name.as_str(), content.clone())).collect();
    let with = zip(device.path(), "WhatsApp Chat with Anna Berg.zip", &files);
    let without = zip(device.path(), "old.zip", &[(TEXT, talk_with(0..2100, false))]);

    let outcome = bring(&emil, &memory, &[&with], Choices::default()).await;
    assert_eq!((outcome.photos, outcome.messages, outcome.failed), (0, 1001, vec![]));
    let outcome = bring(&emil, &memory, &[&without], Choices::default()).await;
    assert_eq!((outcome.messages, outcome.failed), (1100, vec![]));

    // Another device of the same person reads it.
    let found = FoundHub::from_link(&hub.setup_link()).await.unwrap();
    let phone = found.sign_in("emil", "correct horse").await.unwrap();
    let chats = phone.old_chats().await.unwrap();
    let [chat] = chats.as_slice() else { panic!("{chats:?}") };
    let people: BTreeMap<_, _> = chat.people.iter().map(|who| (who.name.as_str(), who.is_me)).collect();
    assert_eq!((chat.title.as_str(), chat.is_group, chat.service.as_str()), ("Anna Berg", false, "WhatsApp"));
    assert_eq!(people, BTreeMap::from([("Anna Berg", false), ("Emil", true)]));
    let all = messages(&phone, chat).await;
    assert_eq!((all.len(), chat.count()), (2101, 2101));
    assert!(all.is_sorted_by_key(|message| message.at));
    let (there, gone): (Vec<_>, Vec<_>) =
        all.iter().filter(|m| m.is_left_out || !m.files.is_empty()).partition(|message| !message.is_left_out);
    assert_eq!((there.len(), gone.len()), (10, 11));
    assert_eq!(there[0].text, "Look at 1050");
    let content = phone.chat_file(chat.id, &(&there[0].files[0]).into()).await.unwrap();
    assert!(content == photo(10));

    // The older photos turn up. They go where they belong.
    let mut files = vec![(TEXT.to_owned(), talk(0..1000))];
    files.extend((50..1000).step_by(100).map(|n| (format!("IMG-{n}.jpg"), photo((n / 100) as u8))));
    let files: Vec<_> = files.iter().map(|(name, content)| (name.as_str(), content.clone())).collect();
    let older = zip(device.path(), "WhatsApp Chat with Anna Berg (1).zip", &files);
    let outcome = bring(&emil, &memory, &[&older], Choices::default()).await;
    assert_eq!((outcome.messages, outcome.failed), (10, vec![]));
    let stored = walk(&hub.folder.path().join("files"));
    let outcome = bring(&emil, &device.path().join("other"), &[&with, &without, &older], Choices::default()).await;
    assert_eq!((outcome.messages, outcome.failed), (0, vec![]));
    assert_eq!(walk(&hub.folder.path().join("files")), stored);
    let chats = emil.old_chats().await.unwrap();
    let all = messages(&emil, &chats[0]).await;
    assert_eq!((chats.len(), all.len()), (1, 2101));
    assert_eq!(all.iter().filter(|message| message.is_left_out).count(), 1);

    // Nobody else gets near it, not even knowing the names of everything.
    let (chat, page) = (&chats[0], chats[0].pages[0].id);
    let not_found = |error| assert_eq!(refusal(error), ProblemCode::NotFound);
    assert!(anna.old_chats().await.unwrap().is_empty());
    not_found(anna.old_page(chat.id, page).await.unwrap_err());
    let file = all.iter().find_map(|message| message.files.first()).unwrap();
    not_found(anna.chat_file(chat.id, &file.into()).await.unwrap_err());
    // Deleting what is not there is nothing to complain about, and does nothing.
    let _ = anna.delete_old_chat(chat.id).await;
    assert_eq!(emil.old_chats().await.unwrap().len(), 1);

    // Another chat of the same people at another time is another one. Nobody can tell who exported it.
    let text = "05/05/2025, 10:00 - Kari: Hi\n05/05/2025, 10:01 - Ola: Hello\n05/05/2025, 10:02 - Kari: Coming?\n";
    let group = device.path().join("WhatsApp Chat with Cabin.txt");
    std::fs::write(&group, text).unwrap();
    let found = look(vec![group.clone()], &hints());
    assert_eq!(found.things.chats[0].me, None);
    let me = HashMap::from([("Cabin".to_owned(), "Ola".to_owned())]).into_iter().collect();
    bring(&emil, &memory, &[&group], Choices { me, ..Default::default() }).await;
    let chats = emil.old_chats().await.unwrap();
    assert_eq!(chats.iter().map(|chat| chat.title.as_str()).collect::<Vec<_>>(), ["Cabin", "Anna Berg"]);
    assert_eq!(chats[0].people.iter().find(|who| who.is_me).unwrap().name, "Ola");

    // Deleting takes everything along.
    for chat in &chats {
        emil.delete_old_chat(chat.id).await.unwrap();
    }
    assert!(emil.old_chats().await.unwrap().is_empty());
    not_found(emil.old_page(chat.id, page).await.unwrap_err());
    not_found(emil.chat_file(chat.id, &file.into()).await.unwrap_err());
    hub.running.stop().await.unwrap();
}

#[tokio::test]
async fn a_whole_folder() {
    let hub = TestHub::start().await;
    let (emil, _) = family(&hub).await;
    let device = tempfile::tempdir().unwrap();
    // More only to measure.
    let count: usize = std::env::var("HUB_TEST_PHOTOS").ok().and_then(|count| count.parse().ok()).unwrap_or(120);
    let folder = device.path().join("Our photos");
    let one = photo(0);
    for number in 0..count {
        let place = folder.join(if number % 2 == 0 { "Lofoten/DCIM/100APPLE" } else { "Garden/2024" });
        std::fs::create_dir_all(&place).unwrap();
        let content = [one.as_slice(), &number.to_le_bytes()].concat();
        std::fs::write(place.join(format!("IMG_{number}.jpg")), content).unwrap();
    }
    std::fs::write(folder.join("Thumbs.db"), "x").unwrap();
    std::fs::write(folder.join("notes.docx"), "x").unwrap();
    std::fs::write(folder.join("IMG_1.aae"), "x").unwrap();
    assert_eq!(look(vec![folder.clone()], &hints()).things.left_out, ["notes.docx"]);
    let choices = Choices { folders_as_albums: true, ..Default::default() };
    let memory = device.path().join("import");
    for round in ["the first time", "again", "with nothing remembered"] {
        if round == "with nothing remembered" {
            std::fs::remove_dir_all(&memory).unwrap();
        }
        let start = std::time::Instant::now();
        let outcome = bring(&emil, &memory, &[&folder], choices.clone()).await;
        assert_eq!((outcome.photos, outcome.failed), (count, vec![]));
        println!("{count} photos {round}: {:?}", start.elapsed());
    }
    let mut albums: Vec<_> = emil.albums().await.unwrap().into_iter().map(|a| (a.name, a.count as usize)).collect();
    albums.sort_unstable();
    assert_eq!(albums, [("Garden".into(), count / 2), ("Lofoten".into(), count.div_ceil(2))]);
    hub.running.stop().await.unwrap();
}
