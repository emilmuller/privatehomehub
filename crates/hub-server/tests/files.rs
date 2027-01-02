//! Photos, folders and private files, from the app to the disk and back.

mod common;

use std::{io::Cursor, path::Path, time::Duration};

use common::{TestHub, family, hears, owner, refusal};
use futures::StreamExt;
use hub_client::{
    Session, Topic,
    protocol::{
        Audience, ChangeFile, Changed, Crop, Deed, DeedKind, Destination, Edit, Face, FileKind, InPhotos, KeepsOrder,
        NewAlbum, NewFolder, NewTag, Person, PhotoFacts, PhotoSort, PhotosApart, PreviewSize, ProblemCode, SameName,
        Tagged, Talk, Who,
        background::{Background, Scene},
        calendar::{AgendaRequest, CalendarContent, CalendarDetails, Look, NewCalendar},
        changes::{Change, How},
    },
};
use jiff::civil::{Date, date};

/// A photo that compresses badly, turned on its side the way phones store them.
fn photo(seed: u8) -> Vec<u8> {
    let mut noise = u32::from(seed) + 1;
    let picture = image::RgbImage::from_fn(1200, 900, |x, _| {
        noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        image::Rgb([(x / 5) as u8, (noise >> 24) as u8, seed.wrapping_mul(37)])
    });
    let mut jpeg = Cursor::new(Vec::new());
    picture.write_to(&mut jpeg, image::ImageFormat::Jpeg).unwrap();
    let jpeg = jpeg.into_inner();
    // Orientation 6 and the time 2024:07:01 12:00:00+02:00, in the smallest EXIF block that can say so.
    let mut exif = b"Exif\0\0MM\0\x2a\0\0\0\x08".to_vec();
    exif.extend(b"\0\x02\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\x87\x69\0\x04\0\0\0\x01\0\0\0\x26\0\0\0\0");
    exif.extend(b"\0\x02\x90\x03\0\x02\0\0\0\x14\0\0\0\x44\x90\x11\0\x02\0\0\0\x07\0\0\0\x58\0\0\0\0");
    exif.extend(b"2024:07:01 12:00:00\0+02:00\0");
    let len = (exif.len() + 2) as u16;
    [&jpeg[..2], &[0xff, 0xe1], &len.to_be_bytes(), &exif, &jpeg[2..]].concat()
}

async fn with_preview(session: &Session, id: uuid::Uuid) -> hub_client::protocol::File {
    for _ in 0..200 {
        let file = session.file(id).await.unwrap();
        if file.has_preview {
            return file;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("there is still no preview");
}

fn write(folder: &Path, name: &str, content: &[u8]) -> std::path::PathBuf {
    let path = folder.join(name);
    std::fs::write(&path, content).unwrap();
    path
}

#[tokio::test]
async fn photos_from_upload_to_trash() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    // Copies would stand behind each other.
    emil.set_keeps_order(KeepsOrder { space: Audience::Home, on: false, waits: None }).await.unwrap();
    let device = tempfile::tempdir().unwrap();
    let original = photo(1);
    let path = write(device.path(), "beach.jpg", &original);

    let mut seen = Vec::new();
    let beach = emil.upload(&path, Audience::Home, None, |p| seen.push(p.sent)).await.unwrap();
    assert_eq!(seen, [0, original.len() as u64]);
    assert_eq!((beach.kind, beach.size), (FileKind::Photo, original.len() as u64));
    assert_eq!((beach.width, beach.height), (Some(900), Some(1200)));
    assert_eq!(beach.taken_at.to_string(), "2024-07-01T10:00:00Z");

    // Anna sees it, with an upright preview, and gets exactly what Emil sent.
    with_preview(&anna, beach.id).await;
    let small = anna.preview(beach.id, PreviewSize::Small).await.unwrap();
    let small = image::load_from_memory(&small).unwrap();
    assert_eq!((small.width(), small.height()), (420, 560));
    let copy = device.path().join("copy.jpg");
    anna.download(beach.id, &copy).await.unwrap();
    assert_eq!(std::fs::read(copy).unwrap(), original);
    assert_eq!(anna.content(beach.id, 1000..1010).await.unwrap(), original[1000..1010]);

    // The same photo again takes no time and no space.
    let mut sent = 0;
    let again = anna.upload(&path, Audience::Home, None, |_| sent += 1).await.unwrap();
    assert_eq!((sent, again.taken_at, again.has_preview), (0, beach.taken_at, true));

    // Folders, moving and renaming.
    let folder =
        |name: &str, parent| NewFolder { space: Audience::Home, parent, name: name.into(), keep_out_of_photos: false };
    let trips = emil.create_folder(&folder("Trips", None)).await.unwrap();
    let italy = emil.create_folder(&folder("Italy", Some(trips.id))).await.unwrap();
    let to = |space, parent| ChangeFile { move_to: Some(Destination { space, parent }), ..Default::default() };
    emil.change_file(beach.id, &to(Audience::Home, Some(italy.id))).await.unwrap();
    let rename = ChangeFile { name: Some("Beach: day 1?.jpg".into()), ..Default::default() };
    assert_eq!(emil.change_file(beach.id, &rename).await.unwrap().name, "Beach_ day 1_.jpg");
    let into_itself = emil.change_file(trips.id, &to(Audience::Home, Some(italy.id))).await.unwrap_err();
    assert_eq!(refusal(into_itself), ProblemCode::BadRequest);

    // An album and a tag.
    let album = NewAlbum { space: Audience::Home, name: "Summer".into() };
    let album = anna.create_album(&album).await.unwrap();
    anna.add_to_album(album.id, beach.id).await.unwrap();
    let albums = emil.albums().await.unwrap();
    assert_eq!((albums[0].count, albums[0].cover), (1, Some(beach.id)));
    let person = anna.me().await.unwrap().person;
    let face = Some(Face { x: 0.5, y: 0.25, width: 0.25, height: 0.25 });
    let tag = NewTag { face, ..NewTag::of(Tagged::Person(person.id)) };
    let tag = emil.add_tag(beach.id, &tag).await.unwrap();
    assert_eq!((tag.tag.name.as_str(), tag.confirmed, tag.tag.face), ("Anna", true, face));
    let friend = NewTag {
        name: "Leo".into(),
        ..NewTag::of(Tagged::Elsewhere { home: hub.running.key, person: uuid::Uuid::now_v7() })
    };
    emil.add_tag(beach.id, &friend).await.unwrap();
    assert_eq!(anna.tags(beach.id).await.unwrap().len(), 2);
    assert_eq!(anna.photos_of(person.id, 0).await.unwrap()[0].id, beach.id);

    // The wall shows everything at once, and people talk about it.
    let wall = emil.wall().await.unwrap();
    assert_eq!((wall.len(), wall[0].width, wall[0].taken_at), (2, Some(900), beach.taken_at));
    assert!(wall.iter().all(|photo| photo.glimpse.is_some() && !photo.video));
    let about = Topic::File(beach.id);
    let anna_says = Who { id: person.id, name: person.name.clone(), home: None };
    let comment = anna.add_comment(about, " What a day! ").await.unwrap();
    anna.set_heart(about, true).await.unwrap();
    anna.set_heart(about, true).await.unwrap();
    let details = emil.details(beach.id).await.unwrap();
    assert_eq!((details.talk.hearts, details.tags.len(), details.albums), (vec![anna_says.clone()], 2, vec![album.id]));
    assert_eq!((details.talk.comments[0].text.as_str(), &details.talk.comments[0].author), ("What a day!", &anna_says));
    // It is Emil's photo, so only Emil could remove what somebody else said about it.
    let answer = emil.add_comment(about, "It was").await.unwrap();
    assert_eq!(refusal(anna.remove_comment(about, answer.id).await.unwrap_err()), ProblemCode::NotFound);
    emil.remove_comment(about, answer.id).await.unwrap();
    let removable = |talk: Talk| talk.comments.iter().map(|comment| comment.removable).collect::<Vec<_>>();
    assert_eq!(removable(emil.details(beach.id).await.unwrap().talk), [true]);
    anna.remove_comment(about, comment.id).await.unwrap();
    anna.set_heart(about, false).await.unwrap();
    let details = emil.details(beach.id).await.unwrap();
    assert!(details.talk.hearts.is_empty() && details.talk.comments.is_empty());

    // A trashed folder takes its contents along and brings them back.
    anna.move_to_trash(trips.id).await.unwrap();
    assert_eq!(emil.photos(None, None).await.unwrap().iter().map(|p| p.id).collect::<Vec<_>>(), [again.id]);
    assert_eq!(emil.trash().await.unwrap().iter().map(|f| f.id).collect::<Vec<_>>(), [trips.id]);
    emil.bring_back(trips.id).await.unwrap();
    assert_eq!(emil.files(Audience::Home, Some(italy.id), 0).await.unwrap()[0].id, beach.id);

    // Deleting for good is up to the one who added it, and frees the space once nothing else uses it.
    let stored = || walk(&hub.folder.path().join("files/blobs"));
    // Previews that were made twice are gone again a moment later.
    for _ in 0..50 {
        if stored() == 3 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(stored(), 3);
    anna.move_to_trash(beach.id).await.unwrap();
    assert_eq!(refusal(anna.erase(beach.id).await.unwrap_err()), ProblemCode::NotAllowed);
    emil.erase(beach.id).await.unwrap();
    assert_eq!(stored(), 3);
    anna.move_to_trash(again.id).await.unwrap();
    anna.erase(again.id).await.unwrap();
    assert_eq!(stored(), 0);
    hub.running.stop().await.unwrap();
}

#[tokio::test]
async fn deleted_files_are_in_activity() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let folder = tempfile::tempdir().unwrap();
    let mut photos = Vec::new();
    for (seed, name) in [(1, "Beach.jpg"), (2, "Boat.jpg"), (3, "Birds.jpg")] {
        let path = write(folder.path(), name, &photo(seed));
        photos.push(emil.upload(&path, Audience::Home, None, |_| {}).await.unwrap().id);
    }
    let album = emil.create_album(&NewAlbum { space: Audience::Home, name: "Summer".into() }).await.unwrap();
    for photo in &photos[1..] {
        emil.add_to_album(album.id, *photo).await.unwrap();
    }
    let here = async |session: &Session| session.photos(None, None).await.unwrap().len();

    // The app sends one request for each photo, and people see one line.
    for photo in &photos[..2] {
        emil.move_to_trash(*photo).await.unwrap();
    }
    // Not what the hub puts in order meanwhile.
    let deletions = async |session: &Session| {
        let mut all = session.recent_changes(None).await.unwrap().changes;
        all.retain(|change| change.things[0].how == How::Deleted);
        all
    };
    let all = deletions(&emil).await;
    let names = |change: &Change| change.things.iter().map(|thing| thing.name.clone()).collect::<Vec<_>>();
    assert_eq!((all.len(), names(&all[0])), (1, vec!["Boat.jpg".into(), "Beach.jpg".into()]));
    assert!(all[0].things.iter().all(|thing| thing.how == How::Deleted && thing.kind == "photo") && all[0].can_undo);
    // Anna saw them too, so she can find out where they went. Whoever deleted them can undo it, or an administrator.
    let hers = deletions(&anna).await.remove(0);
    assert_eq!((names(&hers), hers.by.unwrap().name), (names(&all[0]), "Emil Müller".into()));
    assert_eq!((hers.audience, hers.can_undo), (Audience::Home, false));
    assert_eq!(refusal(anna.undo_change(all[0].id).await.unwrap_err()), ProblemCode::NotAllowed);
    assert_eq!(anna.trash().await.unwrap().len(), 2);

    let deleted = all[0].id;
    emil.undo_change(deleted).await.unwrap();
    assert_eq!((here(&anna).await, anna.trash().await.unwrap().len()), (3, 0));
    assert!(emil.change(deleted).await.unwrap().undone.is_some());
    emil.redo_change(deleted).await.unwrap();
    assert_eq!((here(&anna).await, deletions(&emil).await.len()), (1, 1));
    // Somebody else may be faster, and what is deleted for good is not there any more.
    anna.bring_back(photos[0]).await.unwrap();
    emil.erase(photos[1]).await.unwrap();
    let left = emil.change(deleted).await.unwrap();
    assert_eq!((names(&left), left.undone.unwrap().by.unwrap().name), (vec!["Beach.jpg".into()], "Anna".into()));

    // An album comes back with the photos that are still there. Those stay when it goes.
    let gone = anna.delete_album(album.id).await.unwrap().unwrap().change;
    assert_eq!((emil.albums().await.unwrap().len(), here(&emil).await), (0, 2));
    assert_eq!(names(&anna.change(gone).await.unwrap()), ["Summer"]);
    anna.undo_change(gone).await.unwrap();
    let back = emil.albums().await.unwrap().remove(0);
    assert_eq!((back.id, back.name.as_str(), back.count), (album.id, "Summer", 1));
    // It stays what Anna did, also when an administrator does it again.
    emil.redo_change(gone).await.unwrap();
    assert_eq!(anna.albums().await.unwrap(), []);
    assert_eq!(emil.change(gone).await.unwrap().by.unwrap().name, "Anna");

    // Nobody hears about what was private.
    let path = write(folder.path(), "Secret.jpg", &photo(4));
    let secret = emil.upload(&path, Audience::Private, None, |_| {}).await.unwrap().id;
    emil.move_to_trash(secret).await.unwrap();
    let of = |changes: Vec<Change>| changes.iter().flat_map(names).any(|name| name == "Secret.jpg");
    assert_eq!((of(deletions(&emil).await), of(deletions(&anna).await)), (true, false));
    hub.running.stop().await.unwrap();
}

fn walk(folder: &Path) -> usize {
    let Ok(entries) = std::fs::read_dir(folder) else { return 0 };
    entries.map(|e| e.unwrap().path()).map(|path| if path.is_dir() { walk(&path) } else { 1 }).sum()
}

#[tokio::test]
async fn private_files_do_not_exist_for_others() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let device = tempfile::tempdir().unwrap();
    let path = write(device.path(), "surprise.jpg", &photo(2));

    let mut sent = 0;
    let secret = anna.upload(&path, Audience::Private, None, |_| sent += 1).await.unwrap();
    assert!(sent > 0);
    with_preview(&anna, secret.id).await;
    let diary = NewFolder { space: Audience::Private, parent: None, name: "Diary".into(), keep_out_of_photos: false };
    let diary = anna.create_folder(&diary).await.unwrap();
    let album = NewAlbum { space: Audience::Private, name: "Gifts".into() };
    let album = anna.create_album(&album).await.unwrap();
    anna.add_to_album(album.id, secret.id).await.unwrap();

    // Emil runs the hub and still finds nothing, whichever way he tries.
    let not_found = |e| assert_eq!(refusal(e), ProblemCode::NotFound);
    assert!(emil.photos(None, None).await.unwrap().is_empty());
    assert!(emil.files(Audience::Private, None, 0).await.unwrap().is_empty());
    assert!(emil.files(Audience::Private, Some(diary.id), 0).await.unwrap().is_empty());
    assert!(emil.albums().await.unwrap().is_empty());
    not_found(emil.file(secret.id).await.unwrap_err());
    not_found(emil.content(secret.id, 0..10).await.unwrap_err());
    not_found(emil.preview(secret.id, PreviewSize::Small).await.unwrap_err());
    not_found(emil.tags(secret.id).await.unwrap_err());
    not_found(emil.album(album.id, 0).await.unwrap_err());
    not_found(emil.move_to_trash(secret.id).await.unwrap_err());
    not_found(emil.change_file(secret.id, &ChangeFile::default()).await.unwrap_err());
    let inside =
        NewFolder { space: Audience::Private, parent: Some(diary.id), name: "x".into(), keep_out_of_photos: false };
    not_found(emil.create_folder(&inside).await.unwrap_err());

    // Having the same photo does not tell him that she has it: everything is sent again.
    let mut sent = 0;
    let mine = emil.upload(&path, Audience::Private, None, |_| sent += 1).await.unwrap();
    assert!(sent > 0);
    // The shared database, which everyone's AI can read, has not heard of either.
    let mut home = hub.home().await;
    let known: Vec<(String, String)> =
        sqlx::query_as("select kind, name from entities where kind not in ('person', 'calendar', 'assistant', 'list')")
            .fetch_all(&mut home)
            .await
            .unwrap();
    assert_eq!(known, []);

    // Sharing works, and only the one who shared can take it back.
    let refused = anna.add_to_album(album.id, mine.id).await.unwrap_err();
    assert_eq!(refusal(refused), ProblemCode::NotFound);
    let to = |space| ChangeFile { move_to: Some(Destination { space, parent: None }), ..Default::default() };
    anna.change_file(secret.id, &to(Audience::Home)).await.unwrap();
    let shared = with_preview(&emil, secret.id).await;
    assert_eq!(shared.space, Audience::Home);
    assert_eq!(emil.content(secret.id, 0..u64::MAX).await.unwrap(), photo(2));
    let taking = emil.change_file(secret.id, &to(Audience::Private)).await.unwrap_err();
    assert_eq!(refusal(taking), ProblemCode::NotAllowed);
    entity(&hub, None, secret.id, Some("surprise.jpg")).await;
    let annas = Some(secret.uploaded_by);
    entity(&hub, annas, secret.id, None).await;
    entity(&hub, annas, album.id, Some("Gifts")).await;
    anna.change_file(secret.id, &to(Audience::Private)).await.unwrap();
    not_found(emil.file(secret.id).await.unwrap_err());
    entity(&hub, None, secret.id, None).await;
    entity(&hub, annas, secret.id, Some("surprise.jpg")).await;

    not_found(emil.details(secret.id).await.unwrap_err());
    not_found(emil.add_comment(Topic::File(secret.id), "Hello").await.unwrap_err());
    not_found(emil.set_heart(Topic::File(secret.id), true).await.unwrap_err());
    assert!(emil.wall().await.unwrap().iter().all(|photo| photo.id != secret.id));

    // Nor does searching find it for him, not even by who is in it.
    let person = anna.me().await.unwrap().person;
    let tag = NewTag::of(Tagged::Person(person.id));
    anna.add_tag(secret.id, &tag).await.unwrap();
    anna.add_to_album(album.id, secret.id).await.unwrap();
    for text in ["surprise", "Gifts", "Anna"] {
        assert_eq!(ids(&anna, text).await[0], secret.id, "{text}");
        assert!(!ids(&emil, text).await.contains(&secret.id), "{text}");
    }

    drop(home);
    hub.running.stop().await.unwrap();
}

#[tokio::test]
async fn files_and_folders_of_the_same_name() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let device = tempfile::tempdir().unwrap();
    let folder = |space, name: &str| NewFolder { space, parent: None, name: name.into(), keep_out_of_photos: false };

    // Everything that goes into the same folder finds it, also at the same time.
    let bills = folder(Audience::Home, "Bills");
    let (one, other) = tokio::join!(emil.folder_called(&bills), anna.folder_called(&bills));
    let bills = one.unwrap();
    assert_eq!(other.unwrap().id, bills.id);
    assert_eq!(emil.folder_called(&folder(Audience::Home, "bills")).await.unwrap().id, bills.id);
    assert_ne!(emil.folder_called(&folder(Audience::Private, "Bills")).await.unwrap().id, bills.id);

    let to = Destination { space: Audience::Home, parent: Some(bills.id) };
    let water = write(device.path(), "Water.pdf", b"3 euro");
    let first = emil.upload_to(&water, to, SameName::Replace, |_| {}).await.unwrap();
    assert_eq!(first.name, "Water.pdf");
    let second = emil.upload_to(&water, to, SameName::Number, |_| {}).await.unwrap();
    assert_eq!((second.name.as_str(), second.id != first.id), ("Water (2).pdf", true));

    // The one that is there stays the same file, and what it held can be restored, also when somebody just saved it.
    for content in [&b"4 euro, sorry"[..], b"5 euro"] {
        let path = write(device.path(), "water.PDF", content);
        let newer = anna.upload_to(&path, to, SameName::Replace, |_| {}).await.unwrap();
        assert_eq!((newer.id, newer.name.as_str(), newer.size), (first.id, "Water.pdf", content.len() as u64));
    }
    let versions = emil.details(first.id).await.unwrap().versions;
    assert_eq!(versions.iter().map(|version| version.size).collect::<Vec<_>>(), [13, 6]);
    // The hub has this content already, so nothing is sent.
    let newer = emil.upload_to(&water, to, SameName::Replace, |_| panic!("sent again")).await.unwrap();
    assert_eq!((newer.id, newer.size), (first.id, 6));
    assert_eq!(emil.details(first.id).await.unwrap().versions.len(), 3);
    let mut names: Vec<_> = emil.files(Audience::Home, to.parent, 0).await.unwrap();
    names.sort_by(|one, other| one.name.cmp(&other.name));
    assert_eq!(names.iter().map(|file| file.name.as_str()).collect::<Vec<_>>(), ["Water (2).pdf", "Water.pdf"]);

    // Without a word about it, both have the name.
    let beach = write(device.path(), "IMG_0001.jpg", &photo(1));
    let beach = emil.upload(&beach, Audience::Home, None, |_| {}).await.unwrap();
    let other = write(device.path(), "IMG_0001.jpg", &photo(2));
    let other = emil.upload(&other, Audience::Home, None, |_| {}).await.unwrap();
    assert_eq!((beach.name == other.name, beach.id == other.id), (true, false));
    hub.running.stop().await.unwrap();
}

#[tokio::test]
async fn copying_and_the_tree_of_folders() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let device = tempfile::tempdir().unwrap();
    let folder = |space, name: &str, parent| NewFolder { space, parent, name: name.into(), keep_out_of_photos: false };
    let bills = emil.create_folder(&folder(Audience::Home, "Bills", None)).await.unwrap();
    let old = emil.create_folder(&folder(Audience::Home, "Old", Some(bills.id))).await.unwrap();
    let path = write(device.path(), "Water.pdf", b"3 euro");
    let water = emil.upload(&path, Audience::Home, Some(old.id), |_| {}).await.unwrap();

    let to = |space, parent| Destination { space, parent };
    let second = emil.copy_file(water.id, to(Audience::Home, Some(old.id))).await.unwrap();
    assert_eq!((second.name.as_str(), second.parent), ("Water (2).pdf", Some(old.id)));
    // A folder can be copied into itself, and to where only Anna sees it.
    let inner = emil.copy_file(bills.id, to(Audience::Home, Some(bills.id))).await.unwrap();
    assert_eq!((inner.name.as_str(), inner.inside), ("Bills", Some(1)));
    let mine = anna.copy_file(bills.id, to(Audience::Private, None)).await.unwrap();
    assert_eq!(
        (mine.space, mine.inside, mine.uploaded_by),
        (Audience::Private, Some(2), anna.me().await.unwrap().user_id)
    );
    let recent = anna.recent().await.unwrap();
    assert_eq!((recent.len(), recent[0].space), (8, Audience::Private));
    assert_eq!(anna.content(recent[0].id, 0..u64::MAX).await.unwrap(), b"3 euro"[..]);

    // Emil hears nothing of Anna's.
    let folders =
        |all: Vec<hub_client::protocol::FolderPlace>| all.iter().filter(|it| it.space == Audience::Private).count();
    assert_eq!(folders(anna.folders().await.unwrap()), 4);
    assert_eq!(folders(emil.folders().await.unwrap()), 0);
    assert_eq!(emil.folders().await.unwrap().len(), 4);
    assert_eq!(emil.recent().await.unwrap().len(), 4);
    let theirs = emil.copy_file(mine.id, to(Audience::Private, None)).await.unwrap_err();
    assert_eq!(refusal(theirs), ProblemCode::NotFound);

    // What is in the trash is in neither.
    emil.move_to_trash(bills.id).await.unwrap();
    assert!(emil.folders().await.unwrap().is_empty() && emil.recent().await.unwrap().is_empty());
    let gone = emil.copy_file(water.id, to(Audience::Home, None)).await.unwrap_err();
    assert_eq!(refusal(gone), ProblemCode::NotFound);
    hub.running.stop().await.unwrap();
}

async fn ids(session: &Session, text: &str) -> Vec<uuid::Uuid> {
    session.search(None, text, None).await.unwrap().files.into_iter().map(|file| file.id).collect()
}

/// Waits until a file has this name in a home database, or is not in it. `None` stands for the shared one.
async fn entity(hub: &TestHub, user: Option<uuid::Uuid>, id: uuid::Uuid, name: Option<&str>) {
    let mut home = hub.home().await;
    let private = match user {
        None => None,
        Some(user) => Some(hub.running.private_homes().open(user).await.unwrap()),
    };
    let mut found = None;
    for _ in 0..100 {
        let name_of = sqlx::query_scalar::<_, String>("select name from entities where id = $1").bind(id);
        found = match &private {
            None => name_of.fetch_optional(&mut home).await.unwrap(),
            Some(private) => name_of.fetch_optional(&mut *private.home.connection().await.unwrap()).await.unwrap(),
        };
        if found.as_deref() == name {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the home database has {found:?} instead of {name:?}");
}

#[tokio::test]
async fn going_back_leaves_files_the_way_they_are() {
    let hub = TestHub::start().await;
    let emil = owner(&hub).await;
    let folder =
        |name: &str| NewFolder { space: Audience::Home, parent: None, name: name.into(), keep_out_of_photos: false };
    let early = emil.create_folder(&folder("Early")).await.unwrap();
    entity(&hub, None, early.id, Some("Early")).await;
    let point = emil.create_restore_point("Then").await.unwrap();

    emil.move_to_trash(early.id).await.unwrap();
    emil.erase(early.id).await.unwrap();
    let late = emil.create_folder(&folder("Late")).await.unwrap();
    entity(&hub, None, late.id, Some("Late")).await;
    entity(&hub, None, early.id, None).await;
    emil.go_back_to(point.id).await.unwrap();

    // They are not in the restore point, so what is known about them has to fit what there is now.
    entity(&hub, None, late.id, Some("Late")).await;
    entity(&hub, None, early.id, None).await;
    hub.running.stop().await.unwrap();
}

#[tokio::test]
#[ignore = "needs HUB_TEST_VISION, a folder with the model and the pictures of the reference in hub-vision"]
async fn finding_photos_by_what_they_show() {
    let pictures = std::path::PathBuf::from(std::env::var_os("HUB_TEST_VISION").unwrap());
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let mut uploaded = Vec::new();
    let device = tempfile::tempdir().unwrap();
    for (n, name) in ["cow_beach2", "fried_fish", "caffeine"].into_iter().enumerate() {
        // The names must not help.
        let path =
            write(device.path(), &format!("{n}.png"), &std::fs::read(pictures.join(format!("{name}.png"))).unwrap());
        let space = if n == 2 { Audience::Private } else { Audience::Home };
        uploaded.push(anna.upload(&path, space, None, |_| ()).await.unwrap().id);
    }
    while anna.search(None, "anything", None).await.unwrap().unseen > 0 {
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    for (text, n) in [("Cow on the beach", 0), ("en ko på stranden", 0), ("fried fish", 1), ("two cups of coffee", 2)]
    {
        assert_eq!(ids(&anna, text).await, [uploaded[n]], "{text}");
        assert_eq!(
            ids(&emil, text).await,
            uploaded[n..=n].iter().filter(|_| n < 2).copied().collect::<Vec<_>>(),
            "{text}"
        );
    }
    assert!(ids(&anna, "a birthday cake").await.is_empty());
    hub.running.stop().await.unwrap();
}

#[tokio::test]
#[ignore = "needs HUB_TEST_VISION, a folder with the model and the pictures of the reference in hub-vision"]
async fn the_best_of_nearly_equal_photos() {
    let pictures = std::path::PathBuf::from(std::env::var_os("HUB_TEST_VISION").unwrap());
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let device = tempfile::tempdir().unwrap();
    let mut shots = Vec::new();
    for (n, name) in ["cow_beach2", "cow_beach2", "cow_beach2", "fried_fish"].into_iter().enumerate() {
        let picture = image::open(pictures.join(format!("{name}.png"))).unwrap();
        let moved = picture.crop_imm(n as u32 * 4, 0, picture.width() - 12, picture.height());
        let path = device.path().join(format!("IMG_20261005_15000{n}.png"));
        moved.save(&path).unwrap();
        shots.push(emil.upload(&path, Audience::Home, None, |_| ()).await.unwrap().id);
    }
    while anna.search(None, "anything", None).await.unwrap().unseen > 0 {
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    let deed = put_in_order(&emil, Audience::Home, DeedKind::Alike).await.unwrap();
    assert_eq!(deed.count, 3);
    // How many there are of each photo that is shown, except for the fish.
    let wall = async || {
        let shown = anna.wall().await.unwrap();
        assert!(shown.iter().any(|photo| photo.id == shots[3] && photo.alike == 0));
        shown.iter().filter(|photo| photo.id != shots[3]).map(|photo| (photo.id, photo.alike)).collect::<Vec<_>>()
    };
    let [(best, 2)] = wall().await[..] else { panic!("one should stand for all") };
    let others: Vec<_> = shots[..3].iter().copied().filter(|id| *id != best).collect();

    emil.choose_best(others[0]).await.unwrap();
    assert_eq!(wall().await, [(others[0], 2)]);
    // Whichever is left takes the place of the best, and the others find back to it, in any order.
    emil.move_photo_to_trash(others[0]).await.unwrap();
    assert!(matches!(wall().await[..], [(id, 1)] if id != others[0]));
    emil.move_photo_to_trash(others[1]).await.unwrap();
    assert_eq!(wall().await, [(best, 0)]);
    emil.move_photo_to_trash(best).await.unwrap();
    assert_eq!(wall().await, []);
    emil.bring_back(others[1]).await.unwrap();
    assert_eq!(wall().await, [(others[1], 0)]);
    emil.bring_back(best).await.unwrap();
    emil.bring_back(others[0]).await.unwrap();
    assert_eq!(wall().await, [(others[1], 2)]);

    emil.show_alone(others[1]).await.unwrap();
    let mut left = wall().await;
    left.sort_by_key(|(_, alike)| *alike);
    assert!(left.len() == 2 && left[0] == (others[1], 0) && left[1].1 == 1);
    // All of them stand on their own again, for good.
    emil.undo_deed(deed.id, true).await.unwrap();
    assert_eq!(wall().await.len(), 3);
    assert!(put_in_order(&emil, Audience::Home, DeedKind::Alike).await.is_none());
    hub.running.stop().await.unwrap();
}

#[tokio::test]
#[ignore = "needs HUB_TEST_HEARING, a folder with the models of hub-hearing and a voice message, country.ogg"]
async fn recordings_are_found_by_what_is_said() {
    let sound = std::path::PathBuf::from(std::env::var_os("HUB_TEST_HEARING").unwrap()).join("country.ogg");
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let recording = emil.upload(&sound, Audience::Private, None, |_| ()).await.unwrap().id;
    for _ in 0..300 {
        if !ids(&emil, "ask not").await.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    assert_eq!(ids(&emil, "ask not").await, [recording]);
    assert!(ids(&anna, "ask not").await.is_empty());
    hub.running.stop().await.unwrap();
}

/// Nobody is recognised who did not say so, and nothing is left when they change their mind.
#[tokio::test]
#[ignore = "needs HUB_TEST_VISION, a folder with the models, and in `photos` those of the test in hub-vision"]
async fn recognising_those_who_want_it() {
    let photos = std::path::PathBuf::from(std::env::var_os("HUB_TEST_VISION").unwrap()).join("photos");
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let people = emil.people().await.unwrap();
    let annas_person = people.iter().find(|it| it.person.name == "Anna").unwrap().person.clone();
    let child = emil.add_person("Leo").await.unwrap();
    let upload = async |name: &str, space| {
        let photo = anna.upload(&photos.join(name), space, None, |_| ()).await.unwrap().id;
        while !anna.file(photo).await.unwrap().has_preview {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        photo
    };
    let first = upload("obama.jpg", Audience::Home).await;
    let second = upload("obama2.jpg", Audience::Home).await;
    let group = upload("t1.jpg", Audience::Home).await;
    let secret = upload("biden.jpg", Audience::Private).await;
    assert_eq!(anna.faces(group).await.unwrap().len(), 6);
    assert!(emil.faces(secret).await.is_err());

    // Everybody decides for themselves, and the owner for a child.
    assert_eq!(refusal(emil.recognise(annas_person.id, true).await.unwrap_err()), ProblemCode::NotAllowed);
    assert_eq!(refusal(anna.recognise(child.id, true).await.unwrap_err()), ProblemCode::NotAllowed);
    let choice = |all: Vec<InPhotos>, id| all.into_iter().find(|it| it.person == id).unwrap();
    let before = choice(anna.people_in_photos().await.unwrap(), annas_person.id);
    assert_eq!((before.recognised, before.may_decide), (false, true));

    let tag = |person: &Person, face| NewTag { face, ..NewTag::of(Tagged::Person(person.id)) };
    let guesses = async |photo| {
        let tags = anna.tags(photo).await.unwrap().into_iter().filter(|tag| !tag.confirmed);
        tags.map(|tag| tag.tag.who.id()).collect::<Vec<_>>()
    };
    let settled = || tokio::time::sleep(Duration::from_secs(4));
    // Without a yes, a tag teaches nothing.
    anna.add_tag(first, &tag(&annas_person, None)).await.unwrap();
    settled().await;
    assert!(guesses(second).await.is_empty());

    anna.recognise(annas_person.id, true).await.unwrap();
    settled().await;
    assert_eq!(guesses(second).await, [annas_person.id]);
    assert!(guesses(group).await.is_empty() && guesses(secret).await.is_empty());
    let known = choice(anna.people_in_photos().await.unwrap(), annas_person.id);
    assert_eq!((known.count, known.portrait.unwrap().file, known.guesses[0].file), (2, first, second));
    // It found out where the face is that somebody only gave a name.
    assert!(anna.tags(first).await.unwrap()[0].tag.face.is_some());

    // Private photos only teach about private ones.
    emil.recognise(child.id, true).await.unwrap();
    let face = anna.faces(secret).await.unwrap()[0];
    anna.add_tag(secret, &tag(&child, Some(face))).await.unwrap();
    let shared = upload("biden.jpg", Audience::Home).await;
    settled().await;
    assert!(guesses(shared).await.is_empty());

    // A wrong guess is not made again.
    let wrong = anna.tags(second).await.unwrap()[0].id;
    anna.remove_tag(second, wrong).await.unwrap();
    anna.add_tag(shared, &tag(&child, None)).await.unwrap();
    settled().await;
    assert!(guesses(second).await.is_empty());

    let third = upload("obama3.jpg", Audience::Home).await;
    settled().await;
    assert_eq!(guesses(third).await, [annas_person.id]);
    anna.recognise(annas_person.id, false).await.unwrap();
    assert!(guesses(third).await.is_empty());
    let last = upload("obama_partial_face.jpg", Audience::Home).await;
    settled().await;
    assert!(guesses(last).await.is_empty());
    // What people said themselves stays.
    assert_eq!(anna.tags(first).await.unwrap().len(), 1);
    hub.running.stop().await.unwrap();
}

/// Everybody sees at once what changes in the household's files, and nobody hears about anyone's private ones.
#[tokio::test]
async fn changes_to_files_are_heard() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let mut annas = anna.changes();
    assert_eq!(annas.next().await, Some(Changed::EVERYTHING));

    let folder = |space, name: &str| NewFolder { space, parent: None, name: name.into(), keep_out_of_photos: false };
    emil.create_folder(&folder(Audience::Private, "Presents")).await.unwrap();
    assert!(!hears(&mut annas, "files").await);

    let long = "A very long name ".repeat(12) + ".pdf";
    let shared = emil.create_folder(&folder(Audience::Home, &long)).await.unwrap();
    assert!(hears(&mut annas, "files").await);
    assert_eq!(shared.name, long);
    emil.add_comment(Topic::File(shared.id), "Soup is missing").await.unwrap();
    assert!(hears(&mut annas, "talk").await);
    emil.create_album(&NewAlbum { space: Audience::Home, name: "Summer".into() }).await.unwrap();
    assert!(hears(&mut annas, "albums").await);
    // Taking something back concerns those who lose it.
    let mine = Destination { space: Audience::Private, parent: None };
    emil.change_file(shared.id, &ChangeFile { move_to: Some(mine), ..Default::default() }).await.unwrap();
    assert!(hears(&mut annas, "files").await);
    hub.running.stop().await.unwrap();
}

#[tokio::test]
async fn texts_that_people_write_in() {
    let hub = TestHub::start().await;
    let (emil, alice) = family(&hub).await;
    let mark = |text: &str| blake3::hash(text.as_bytes()).as_bytes().to_vec().into();
    let read = async |session: &Session, id| session.content(id, 0..64).await.unwrap();

    // Everything that is empty has the same content. What somebody makes now is still new, and has a kind of its own.
    let empty = emil.add_content(Audience::Home, None, "Empty".into(), Vec::new()).await.unwrap();
    let note = emil.add_content(Audience::Home, None, "New note.md".into(), Vec::new()).await.unwrap();
    assert_eq!((note.size, &*note.mime), (0, "text/markdown"));
    assert!(note.taken_at > empty.taken_at);
    let first = emil.replace_content(&note, mark(""), b"- [ ] Tent".to_vec()).await.unwrap();
    assert_eq!((first.id, first.size), (note.id, 10));
    assert!(first.taken_at > note.taken_at, "this is how others see that it has changed");
    assert_eq!(&read(&alice, note.id).await[..], b"- [ ] Tent");

    // Whoever knows only what was there before has to look first.
    alice.replace_content(&first, mark("- [ ] Tent"), b"- [x] Tent".to_vec()).await.unwrap();
    let late = emil.replace_content(&first, mark("- [ ] Tent"), b"- [ ] Tent, Map".to_vec()).await.unwrap_err();
    assert!(late.is_conflict());
    assert_eq!(&read(&emil, note.id).await[..], b"- [x] Tent");
    // Back to what the hub has had already.
    emil.replace_content(&first, mark("- [x] Tent"), b"- [ ] Tent".to_vec()).await.unwrap();
    assert_eq!(&read(&alice, note.id).await[..], b"- [ ] Tent");

    let secret = emil.add_content(Audience::Private, None, "Secret.md".into(), b"Hush".to_vec()).await.unwrap();
    assert!(alice.replace_content(&secret, mark("Hush"), b"Ha".to_vec()).await.is_err());
    assert_eq!(&read(&emil, secret.id).await[..], b"Hush");
}

#[tokio::test]
async fn videos_and_photos_of_phones_have_previews() {
    let hub = TestHub::start().await;
    let emil = owner(&hub).await;
    let device = tempfile::tempdir().unwrap();
    let video = write(device.path(), "turned.mov", include_bytes!("../../hub-media/tests/samples/turned.mov"));
    let photo = write(device.path(), "phone.heic", include_bytes!("../../hub-media/tests/samples/phone.heic"));
    let turned = emil.upload(&video, Audience::Private, None, |_| ()).await.unwrap();
    assert_eq!((turned.kind, turned.seconds), (FileKind::Video, Some(1.)));
    assert_eq!((turned.width, turned.height), (Some(96), Some(128)));
    let heic = emil.upload(&photo, Audience::Private, None, |_| ()).await.unwrap();
    for (file, size) in [(turned, (96, 128)), (heic, (300, 400))] {
        with_preview(&emil, file.id).await;
        let preview = emil.preview(file.id, PreviewSize::Small).await.unwrap();
        let preview = image::load_from_memory(&preview).unwrap();
        assert_eq!((preview.width(), preview.height()), size, "{}", file.name);
        assert_eq!((file.width, file.height), (Some(size.0), Some(size.1)));
    }
}

/// A photo and its video, as an iPhone makes them. The two only have a name in common that the iPhone wrote into them.
#[tokio::test]
async fn photos_that_move() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let device = tempfile::tempdir().unwrap();
    let video = include_bytes!("../../hub-media/tests/samples/live.mov");
    let clip = write(device.path(), "IMG_1.MOV", video);
    let wall = async |session: &Session| {
        let photos = session.wall().await.unwrap();
        photos.iter().map(|photo| (photo.id, photo.moves)).collect::<Vec<_>>()
    };

    // The video may come first, and is a video as long as it is alone.
    let folder = NewFolder { space: Audience::Home, parent: None, name: "iPhone".into(), keep_out_of_photos: false };
    let folder = emil.create_folder(&folder).await.unwrap().id;
    let motion = emil.upload(&clip, Audience::Home, Some(folder), |_| ()).await.unwrap();
    let cursor = anna.photos_since(None, None).await.unwrap().cursor;
    assert_eq!(wall(&emil).await, [(motion.id, false)]);
    let still = write(device.path(), "IMG_1.JPG", include_bytes!("../../hub-media/tests/samples/live.jpg"));
    let still = emil.upload(&still, Audience::Home, Some(folder), |_| ()).await.unwrap();
    assert_eq!((still.moves, still.motion), (true, Some(motion.id)));
    assert_eq!(wall(&emil).await, [(still.id, true)]);
    let news = anna.photos_since(cursor.as_deref(), None).await.unwrap();
    assert!(!news.photos.iter().any(|photo| photo.id == motion.id));
    assert_eq!(emil.motion(still.id).await.unwrap(), video.as_slice());
    // Programs that keep their files here still find both.
    assert_eq!(emil.files(Audience::Home, Some(folder), 0).await.unwrap().len(), 2);

    // In Photos they are one.
    let private = Destination { space: Audience::Private, parent: None };
    let change = ChangeFile { move_to: Some(private), whole: true, ..Default::default() };
    assert!(emil.change_file(still.id, &change).await.unwrap().moves);
    assert_eq!((wall(&emil).await, wall(&anna).await), (vec![(still.id, true)], vec![]));
    emil.move_photo_to_trash(still.id).await.unwrap();
    assert_eq!(wall(&emil).await, []);
    let trash: Vec<_> = emil.trash().await.unwrap().iter().map(|file| file.id).collect();
    assert_eq!(trash, [still.id]);
    assert!(emil.bring_back(still.id).await.unwrap().moves);
    assert_eq!(wall(&emil).await, [(still.id, true)]);
    // Among the files they are two.
    emil.move_to_trash(still.id).await.unwrap();
    assert_eq!(wall(&emil).await, [(motion.id, false)]);
    emil.bring_back(still.id).await.unwrap();
    emil.move_to_trash(motion.id).await.unwrap();
    assert_eq!(wall(&emil).await, [(still.id, false)]);
    emil.erase(motion.id).await.unwrap();

    // Other phones put the video into the photo.
    let both = [photo(2).as_slice(), video].concat();
    let both = write(device.path(), "PXL_2.MP.jpg", &both);
    let both = emil.upload(&both, Audience::Private, None, |_| ()).await.unwrap();
    assert_eq!((both.moves, both.motion), (true, None));
    assert_eq!(emil.motion(both.id).await.unwrap(), video.as_slice());
    assert_eq!(refusal(anna.motion(both.id).await.unwrap_err()), ProblemCode::NotFound);
}

/// Letters are kept as photos, but nobody wants to see them among the photos.
#[tokio::test]
async fn folders_that_stay_out_of_photos() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let device = tempfile::tempdir().unwrap();
    let new = |parent, name: &str, keep_out_of_photos| NewFolder {
        space: Audience::Home,
        parent,
        name: name.into(),
        keep_out_of_photos,
    };
    let paper = emil.create_folder(&new(None, "Paperwork", true)).await.unwrap();
    assert!(paper.keep_out_of_photos);
    let taxes = emil.create_folder(&new(Some(paper.id), "Taxes", false)).await.unwrap();
    let letter = write(device.path(), "letter.png", &landscape(1, true));
    let letter = emil.upload(&letter, Audience::Home, Some(taxes.id), |_| ()).await.unwrap();
    let beach = write(device.path(), "beach.png", &landscape(2, true));
    let beach = emil.upload(&beach, Audience::Home, None, |_| ()).await.unwrap();
    for id in [letter.id, beach.id] {
        with_preview(&anna, id).await;
    }

    let wall = async || -> Vec<uuid::Uuid> { anna.wall().await.unwrap().iter().map(|photo| photo.id).collect() };
    assert_eq!(wall().await, [beach.id]);
    let home = anna.home_photos().await.unwrap().photos;
    assert_eq!(home.iter().map(|it| it.photo.id).collect::<Vec<_>>(), [beach.id]);
    assert_eq!(ids(&anna, "letter").await, [letter.id]);
    assert_eq!(anna.files(Audience::Home, Some(taxes.id), 0).await.unwrap().len(), 1);

    let change = |keep| ChangeFile { keep_out_of_photos: Some(keep), ..Default::default() };
    emil.change_file(paper.id, &change(false)).await.unwrap();
    assert_eq!(wall().await.len(), 2);
    emil.change_file(taxes.id, &change(true)).await.unwrap();
    assert_eq!(wall().await, [beach.id]);
    let problem = emil.change_file(beach.id, &change(true)).await.unwrap_err();
    assert_eq!(refusal(problem), ProblemCode::BadRequest);
}

#[tokio::test]
async fn only_what_changed_comes_to_the_wall() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let device = tempfile::tempdir().unwrap();
    let add = async |session: &Session, seed, space, parent| {
        let path = write(device.path(), &format!("{seed}.jpg"), &photo(seed));
        let file = session.upload(&path, space, parent, |_| ()).await.unwrap();
        with_preview(session, file.id).await.id
    };
    let (one, two) = (add(&emil, 1, Audience::Home, None).await, add(&emil, 2, Audience::Home, None).await);
    let secret = add(&emil, 3, Audience::Private, None).await;
    // What is new, what is gone, and the cursor for the next time. What came the last time comes again if something else
    // wrote into the database at that moment, which doesn't count here.
    let last = std::cell::RefCell::new((vec![], vec![]));
    let ask = async |cursor: &Option<String>| {
        let photos = anna.photos_since(cursor.as_deref(), None).await.unwrap();
        let ids: Vec<uuid::Uuid> = photos.photos.iter().map(|photo| photo.id).collect();
        assert!(!ids.contains(&secret) && !photos.gone.contains(&secret));
        let (had, had_gone) = last.replace((ids.clone(), photos.gone.clone()));
        let only_new = |ids: Vec<uuid::Uuid>, had: Vec<uuid::Uuid>| -> Vec<_> {
            ids.into_iter().filter(|id| photos.complete || !had.contains(id)).collect()
        };
        (only_new(ids, had), only_new(photos.gone, had_gone), photos.cursor, photos.complete)
    };

    let first = anna.photos_since(None, Some(1)).await.unwrap();
    assert_eq!((first.photos.len(), first.complete, first.cursor), (1, false, None));
    let (all, _, cursor, complete) = ask(&None).await;
    assert_eq!((all.len(), complete), (2, true));
    let (none, gone, cursor, complete) = ask(&cursor).await;
    assert_eq!((none, gone, complete), (vec![], vec![], false));

    let three = add(&emil, 4, Audience::Home, None).await;
    emil.move_to_trash(one).await.unwrap();
    let (new, gone, cursor, _) = ask(&cursor).await;
    assert_eq!((new, gone), (vec![three], vec![one]));
    // What becomes private is gone for everybody else.
    let to = |space, parent| ChangeFile { move_to: Some(Destination { space, parent }), ..Default::default() };
    emil.change_file(two, &to(Audience::Private, None)).await.unwrap();
    emil.bring_back(one).await.unwrap();
    let (new, gone, cursor, _) = ask(&cursor).await;
    assert_eq!((new, gone), (vec![one], vec![two]));
    // A folder can hold anything, so everything comes again.
    let folder = NewFolder { space: Audience::Home, parent: None, name: "Paperwork".into(), keep_out_of_photos: true };
    let folder = emil.create_folder(&folder).await.unwrap();
    emil.change_file(three, &to(Audience::Home, Some(folder.id))).await.unwrap();
    let (all, _, _, complete) = ask(&cursor).await;
    assert_eq!((all, complete), (vec![one], true));
}

/// Lets the hub look at the photos again, and waits until it did something like that.
async fn put_in_order(session: &Session, space: Audience, what: DeedKind) -> Option<Deed> {
    for on in [false, true] {
        session.set_keeps_order(KeepsOrder { space, on, waits: None }).await.unwrap();
    }
    for _ in 0..30 {
        let deeds = session.deeds().await.unwrap();
        if let Some(deed) = deeds.into_iter().find(|deed| (deed.space, deed.what, deed.undone) == (space, what, false))
        {
            return Some(deed);
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    None
}

#[tokio::test]
async fn copies_stand_behind_the_original() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let device = tempfile::tempdir().unwrap();
    let whole = photo(1);
    // It came back out of a chat, smaller and without a word about when it was taken.
    let mut small = Cursor::new(Vec::new());
    let picture = image::load_from_memory(&whole).unwrap().rotate90().thumbnail(500, 500);
    picture.write_to(&mut small, image::ImageFormat::Jpeg).unwrap();
    let small = write(device.path(), "IMG-20260104-WA0003.jpg", &small.into_inner());
    let small = anna.upload(&small, Audience::Home, None, |_| ()).await.unwrap();
    let original = emil.upload(&write(device.path(), "a.jpg", &whole), Audience::Home, None, |_| ()).await.unwrap();
    // The same file in a folder, from the other phone.
    let folder = NewFolder { space: Audience::Home, parent: None, name: "Phone".into(), keep_out_of_photos: false };
    let folder = anna.create_folder(&folder).await.unwrap().id;
    let again = write(device.path(), "b.jpg", &whole);
    let again = anna.upload(&again, Audience::Home, Some(folder), |_| ()).await.unwrap();
    // This one is another photo, and nobody hears of the private one.
    let other = emil.upload(&write(device.path(), "c.jpg", &photo(2)), Audience::Home, None, |_| ()).await.unwrap();
    let own = emil.upload(&write(device.path(), "d.jpg", &whole), Audience::Private, None, |_| ()).await.unwrap();
    for id in [small.id, original.id, again.id, other.id, own.id] {
        with_preview(&emil, id).await;
    }

    let deed = async || {
        for _ in 0..100 {
            let deed = put_in_order(&anna, Audience::Home, DeedKind::Copies).await;
            if let Some(deed) = deed.filter(|deed| deed.count == 2) {
                return deed;
            }
        }
        panic!("the hub should have found the copies");
    };
    let deed = deed().await;
    // The one with the same content takes no room of its own.
    assert_eq!(deed.bytes, small.size);
    let wall = async |session: &Session| {
        let mut wall: Vec<_> =
            session.wall().await.unwrap().iter().map(|photo| (photo.id, photo.alike)).collect::<Vec<_>>();
        wall.sort();
        wall
    };
    let best = if original.id > again.id { again.id } else { original.id };
    let mut shown = vec![(best, 2), (other.id, 0)];
    shown.sort();
    assert_eq!(wall(&anna).await, shown);
    assert_eq!(wall(&emil).await.len(), 3);

    let album = NewAlbum { space: Audience::Home, name: "Beach".into() };
    let album = anna.create_album(&album).await.unwrap().id;
    anna.add_to_album(album, small.id).await.unwrap();
    let mut gone = anna.clear_copies(deed.id).await.unwrap();
    gone.sort();
    let mut copies = [small.id, original.id, again.id].into_iter().filter(|id| *id != best).collect::<Vec<_>>();
    copies.sort();
    assert_eq!(gone, copies);
    // The original takes the place of the copy.
    assert_eq!(anna.album(album, 0).await.unwrap().iter().map(|photo| photo.id).collect::<Vec<_>>(), [best]);
    shown.iter_mut().for_each(|(_, alike)| *alike = 0);
    assert_eq!(wall(&anna).await, shown);
    assert!(anna.clear_copies(deed.id).await.is_err());

    for id in gone {
        anna.bring_back(id).await.unwrap();
    }
    assert_eq!(wall(&anna).await.len(), 2);
    // Somebody wants to see all of them.
    anna.undo_deed(deed.id, true).await.unwrap();
    assert_eq!(wall(&anna).await.len(), 4);
    assert!(put_in_order(&anna, Audience::Home, DeedKind::Copies).await.is_none());
}

#[tokio::test]
async fn albums_that_make_themselves() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let device = tempfile::tempdir().unwrap();
    let me = emil.me().await.unwrap().person.id;
    emil.set_birthday(me, Some(date(1990, 2, 28))).await.unwrap();
    let mut party = Vec::new();
    for n in 0..9 {
        // Nothing but the name says when it was.
        let photo = write(device.path(), &format!("IMG_20260228_15{:02}00.png", n * 5), &landscape(n, true));
        party.push(emil.upload(&photo, Audience::Home, None, |_| ()).await.unwrap().id);
    }
    let deed = put_in_order(&anna, Audience::Home, DeedKind::Album).await.expect("there should be an album");
    let name = deed.name.clone().unwrap();
    assert!(name.contains("birthday") && name.ends_with("2026"), "{name}");
    assert_eq!((deed.count, deed.photos.len()), (9, 8));
    let [album] = &anna.albums().await.unwrap()[..] else { panic!("there should be one album") };
    assert_eq!((Some(album.id), album.count), (deed.album, 9));

    // What people change stays that way, when more photos come too.
    anna.rename_album(album.id, "Cake!").await.unwrap();
    anna.remove_from_album(album.id, party[0]).await.unwrap();
    let late = write(device.path(), "IMG_20260228_155000.png", &landscape(20, true));
    let late = emil.upload(&late, Audience::Home, None, |_| ()).await.unwrap().id;
    put_in_order(&anna, Audience::Home, DeedKind::Album).await.unwrap();
    let there = async || {
        let photos = anna.album(album.id, 0).await.unwrap();
        photos.iter().map(|photo| photo.id).collect::<Vec<_>>()
    };
    for _ in 0..50 {
        if there().await.contains(&late) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let there = there().await;
    assert!(there.len() == 9 && there.contains(&late) && !there.contains(&party[0]));
    let albums = anna.albums().await.unwrap();
    assert_eq!((albums.len(), albums[0].name.as_str()), (1, "Cake!"));

    // Taken back, it does not come again, unless somebody wants it.
    anna.undo_deed(deed.id, true).await.unwrap();
    assert!(anna.albums().await.unwrap().is_empty());
    assert!(put_in_order(&anna, Audience::Home, DeedKind::Album).await.is_none());
    emil.undo_deed(deed.id, false).await.unwrap();
    assert_eq!(emil.albums().await.unwrap().len(), 1);

    // What is private is put in order as well, but nobody else hears of it.
    for (n, id) in party.iter().chain([&late]).enumerate() {
        let private = Destination { space: Audience::Private, parent: None };
        let change = ChangeFile { move_to: Some(private), whole: true, ..Default::default() };
        emil.change_file(*id, &change).await.unwrap_or_else(|error| panic!("{n}: {error}"));
    }
    assert!(put_in_order(&emil, Audience::Private, DeedKind::Album).await.is_some());
    assert!(!anna.deeds().await.unwrap().iter().any(|deed| deed.space == Audience::Private || deed.count > 0));

    // Somebody says what a photo is.
    emil.sort_photo(late, Some(PhotoSort::Paper)).await.unwrap();
    assert!(!emil.wall().await.unwrap().iter().any(|photo| photo.id == late));
    assert_eq!(emil.photos_apart(PhotoSort::Paper).await.unwrap()[0].id, late);
    assert_eq!(emil.count_photos_apart().await.unwrap(), PhotosApart { screenshots: 0, papers: 1 });
    emil.sort_photo(late, None).await.unwrap();
    assert!(emil.wall().await.unwrap().iter().any(|photo| photo.id == late));
}

/// A wide landscape with a calm sky, or with a lot going on where the words of Home are. So much that the luck of the day
/// cannot make up for it.
fn landscape(seed: u8, calm: bool) -> Vec<u8> {
    let picture = image::RgbImage::from_fn(1500, 900, |x, y| {
        let busy = if calm { y > 500 } else { y <= 500 };
        let stripes = (x / 15 + y / 15) % 2 == 0;
        let stripe = if calm { [200, seed.wrapping_mul(25), 40] } else { [255; 3] };
        image::Rgb(if busy && stripes { stripe } else { [60, 90, 120] })
    });
    let mut png = Cursor::new(Vec::new());
    picture.write_to(&mut png, image::ImageFormat::Png).unwrap();
    png.into_inner()
}

#[tokio::test]
async fn photos_for_home() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let device = tempfile::tempdir().unwrap();
    let mut news = emil.changes();
    let mut add = Vec::new();
    for (name, content, space) in [
        ("busy.png", landscape(1, false), Audience::Home),
        ("calm.png", landscape(2, true), Audience::Home),
        ("Screenshot 1.png", landscape(3, true), Audience::Home),
        ("upright.jpg", photo(4), Audience::Home),
        ("secret.png", landscape(5, true), Audience::Private),
    ] {
        let path = write(device.path(), name, &content);
        // Photos taken in the same moment are one for Home.
        let days = add.len() as i64 * 3 + 100;
        let taken = std::time::SystemTime::now() - Duration::from_secs(days as u64 * 86_400);
        std::fs::OpenOptions::new().write(true).open(&path).unwrap().set_modified(taken).unwrap();
        add.push(with_preview(&emil, emil.upload(&path, space, None, |_| ()).await.unwrap().id).await.id);
    }
    let [busy, calm, _, upright, secret] = add[..] else { panic!() };
    let ids = async |session: &Session| -> Vec<uuid::Uuid> {
        session.home_photos().await.unwrap().photos.iter().map(|it| it.photo.id).collect()
    };
    let sorted = |mut ids: Vec<uuid::Uuid>| {
        ids.sort();
        ids
    };

    // What everyone at home may see, and nothing that is private, upright or a picture of a screen.
    assert_eq!(emil.home_photos().await.unwrap().kept, None);
    for session in [&emil, &anna] {
        assert_eq!(sorted(ids(session).await), sorted(vec![busy, calm]));
    }
    // Measuring takes a moment. Then the calm one always wins.
    for _ in 0..100 {
        if ids(&emil).await == [calm, busy] && ids(&anna).await == [calm, busy] {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(ids(&anna).await, [calm, busy]);

    // Each decides for themselves.
    assert_eq!(news.next().await, Some(Changed::EVERYTHING));
    emil.never_on_home(calm, true).await.unwrap();
    assert!(hears(&mut news, "home_photos").await);
    assert_eq!((ids(&emil).await, ids(&anna).await), (vec![busy], vec![calm, busy]));

    // One photo that stays, whatever it looks like, also a private one. Choosing it takes back that it should never be
    // there.
    emil.keep_on_home(Some(secret)).await.unwrap();
    assert_eq!(ids(&emil).await, [secret]);
    assert_eq!(refusal(anna.keep_on_home(Some(secret)).await.unwrap_err()), ProblemCode::NotFound);
    emil.keep_on_home(Some(calm)).await.unwrap();
    assert_eq!(ids(&emil).await, [calm]);
    // While it is in the trash, the others are there.
    anna.move_to_trash(calm).await.unwrap();
    assert_eq!(ids(&emil).await, [busy]);
    anna.bring_back(calm).await.unwrap();
    assert_eq!(ids(&emil).await, [calm]);
    emil.never_on_home(calm, true).await.unwrap();
    let home = emil.home_photos().await.unwrap();
    assert_eq!((home.kept, home.photos.len()), (None, 1));
    emil.keep_on_home(Some(upright)).await.unwrap();
    emil.keep_on_home(None).await.unwrap();
    assert_eq!(ids(&emil).await, [busy]);
}

#[tokio::test]
async fn everybody_has_a_background_of_their_own() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let device = tempfile::tempdir().unwrap();
    let add = async |name: &str, content: &[u8], space| {
        let path = write(device.path(), name, content);
        emil.upload(&path, space, None, |_| ()).await.unwrap().id
    };
    let shared = with_preview(&emil, add("lake.png", &landscape(1, true), Audience::Home).await).await.id;
    let secret = with_preview(&emil, add("secret.jpg", &photo(2), Audience::Private).await).await.id;
    let letter = add("letter.txt", b"Dear Anna", Audience::Home).await;
    let mut news = emil.changes();
    assert_eq!(news.next().await, Some(Changed::EVERYTHING));

    assert_eq!(emil.background().await.unwrap(), Background::PhotoOfTheDay);
    let church = Background::Scene(Scene::SnowyChurch);
    emil.choose_background(church).await.unwrap();
    assert!(hears(&mut news, "background").await);
    assert_eq!(
        (emil.background().await.unwrap(), anna.background().await.unwrap()),
        (church, Background::PhotoOfTheDay)
    );

    // Also a photo that nobody else may see, and which is not among the photos of the day.
    emil.choose_background(Background::Photo(secret)).await.unwrap();
    let photos = emil.photos_of_the_day(Some(secret)).await.unwrap();
    assert_eq!((photos.kept, photos.photos.len(), photos.photos[0].photo.id), (Some(secret), 1, secret));
    let of_the_day = emil.photos_of_the_day(None).await.unwrap().photos;
    assert_eq!(of_the_day.iter().map(|it| it.photo.id).collect::<Vec<_>>(), [shared]);
    // The widget has its own.
    assert_eq!(emil.home_photos().await.unwrap().kept, None);
    assert_eq!(refusal(anna.choose_background(Background::Photo(secret)).await.unwrap_err()), ProblemCode::NotFound);
    let theirs = anna.photos_of_the_day(Some(secret)).await.unwrap().photos;
    assert!(theirs.iter().all(|it| it.photo.id == shared));
    assert_eq!(refusal(emil.choose_background(Background::Photo(letter)).await.unwrap_err()), ProblemCode::BadRequest);
    assert_eq!(emil.background().await.unwrap(), Background::Photo(secret));

    // It goes together with the photo.
    emil.never_on_home(secret, true).await.unwrap();
    assert_eq!(emil.background().await.unwrap(), Background::PhotoOfTheDay);
}

/// The best photos of each day in a calendar that everybody shares. Everybody sees only what they may see anyway.
#[tokio::test]
async fn photos_in_the_calendar() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let device = tempfile::tempdir().unwrap();
    let mut add = Vec::new();
    for (name, seed, space, day, second) in [
        ("one.png", 1, Audience::Home, 10, 0),
        ("Screenshot.png", 2, Audience::Home, 10, 60),
        ("secret.png", 3, Audience::Private, 10, 120),
        ("private.png", 4, Audience::Private, 12, 0),
        ("Scan.png", 5, Audience::Home, 14, 0),
        ("late.png", 6, Audience::Home, 20, 0),
    ] {
        let path = write(device.path(), name, &landscape(seed, true));
        // Half past eleven in the evening in London is the next day in Copenhagen.
        let taken = format!("2026-03-{day}T{}:00Z", if name == "late.png" { "23:30" } else { "12:00" });
        let taken = taken.parse::<jiff::Timestamp>().unwrap().as_second() as u64 + second;
        let taken = std::time::UNIX_EPOCH + Duration::from_secs(taken);
        std::fs::OpenOptions::new().write(true).open(&path).unwrap().set_modified(taken).unwrap();
        add.push(with_preview(&emil, emil.upload(&path, space, None, |_| ()).await.unwrap().id).await.id);
    }
    let [one, screenshot, secret, private, _, late] = add[..] else { panic!() };

    // It is there without anybody adding it.
    let photos = async |session: &Session| {
        let all = session.calendars().await.unwrap();
        all.into_iter().find(|calendar| calendar.details.name == "Photos").unwrap()
    };
    let shown = async |session: &Session, calendar: uuid::Uuid, from: Date, to: Date| {
        let request = AgendaRequest { from, to, time_zone: "Europe/Copenhagen".into(), calendars: vec![calendar] };
        let agenda = session.agenda(&request).await.unwrap();
        assert_eq!(agenda.problems, []);
        let shown = agenda.occurrences.into_iter().map(|day| match day.look {
            Look::Photos { photos, count } => {
                let photos: Vec<_> = photos.into_iter().map(|photo| photo.id).collect();
                (day.when.start().date().day(), photos, count)
            }
            other => panic!("{other:?}"),
        });
        shown.collect::<Vec<_>>()
    };
    let (march, april) = (date(2026, 3, 1), date(2026, 4, 1));
    let calendar = photos(&anna).await;
    let hers = shown(&anna, calendar.id, march, april).await;
    assert_eq!(hers, [(10, vec![one], 2), (21, vec![late], 1)]);
    let his = shown(&emil, calendar.id, march, april).await;
    assert_eq!(his.iter().map(|(day, _, count)| (*day, *count)).collect::<Vec<_>>(), [(10, 3), (12, 1), (21, 1)]);
    assert_eq!((his[0].1.len(), his[0].1.contains(&secret), &his[1].1), (2, true, &vec![private]));
    // Whoever looks at a single day gets all of them.
    let his = shown(&emil, calendar.id, date(2026, 3, 10), date(2026, 3, 11)).await;
    assert_eq!((his[0].1.len(), his[0].1.last()), (3, Some(&screenshot)));

    // Where a photo is cut, the faces in it stay in view.
    let me = emil.me().await.unwrap().person.id;
    let face = Some(Face { x: 0.6, y: 0.1, width: 0.2, height: 0.2 });
    emil.add_tag(one, &NewTag { face, ..NewTag::of(Tagged::Person(me)) }).await.unwrap();
    let request =
        AgendaRequest { from: march, to: april, time_zone: "Europe/Copenhagen".into(), calendars: vec![calendar.id] };
    let agenda = anna.agenda(&request).await.unwrap();
    let Look::Photos { photos: march_10, .. } = &agenda.occurrences[0].look else { panic!() };
    let (x, y) = march_10.iter().find(|photo| photo.id == one).unwrap().focus.unwrap();
    assert!((x - 0.7).abs() < 0.001 && (y - 0.2).abs() < 0.001, "{x} {y}");

    // An album that only one of them has is empty for the others, also in a calendar for everybody.
    let album = emil.create_album(&NewAlbum { space: Audience::Private, name: "Mine".into() }).await.unwrap();
    for photo in [secret, private] {
        emil.add_to_album(album.id, photo).await.unwrap();
    }
    let content = CalendarContent::Provided {
        by: "photos".into(),
        options: serde_json::json!({ "album": album.id.to_string() }),
    };
    let details = CalendarDetails { name: "Album".into(), content, ..calendar.details };
    let of_album = emil.add_calendar(&NewCalendar { audience: Audience::Home, details }).await.unwrap().id;
    assert_eq!(shown(&emil, of_album, march, april).await, [(10, vec![secret], 1), (12, vec![private], 1)]);
    assert_eq!(shown(&anna, of_album, march, april).await, []);

    // Apps with the calendar open hear of new photos.
    let mut news = anna.changes();
    let path = write(device.path(), "new.png", &landscape(7, true));
    emil.upload(&path, Audience::Home, None, |_| ()).await.unwrap();
    assert!(hears(&mut news, "calendars").await);
}

#[tokio::test(flavor = "multi_thread")]
async fn photos_that_do_not_know_when_and_where() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let device = tempfile::tempdir().unwrap();
    // One that moves with a video of its own, one that does not, and one that is private.
    let video: &[u8] = include_bytes!("../../hub-media/tests/samples/live.mov");
    let clip = emil.upload(&write(device.path(), "IMG_1.MOV", video), Audience::Home, None, |_| ()).await.unwrap();
    let live = write(device.path(), "IMG_1.JPG", include_bytes!("../../hub-media/tests/samples/live.jpg"));
    let live = emil.upload(&live, Audience::Home, None, |_| ()).await.unwrap();
    let still = write(device.path(), "beach.jpg", &photo(3));
    let still = emil.upload(&still, Audience::Home, None, |_| ()).await.unwrap();
    let own = write(device.path(), "own.jpg", &photo(4));
    let own = emil.upload(&own, Audience::Private, None, |_| ()).await.unwrap();

    // The clock of the camera was wrong. The time between the photos was not.
    let photos = [(live.id, live.taken_at), (still.id, still.taken_at)];
    let first: jiff::Timestamp = "1999-12-31T23:00:00Z".parse().unwrap();
    let before = anna.set_facts(&PhotoFacts::moved(&photos, first)).await.unwrap();
    let after = [emil.file(live.id).await.unwrap(), emil.file(still.id).await.unwrap()];
    assert_eq!(after.iter().map(|file| file.taken_at).min(), Some(first));
    let apart = still.taken_at.duration_since(live.taken_at);
    assert_eq!(after[1].taken_at.duration_since(after[0].taken_at), apart);
    // It still moves, because its video came along.
    assert!(after[0].moves);
    let clip_after = emil.file(clip.id).await.unwrap();
    assert_eq!(clip_after.taken_at.duration_since(clip.taken_at), after[0].taken_at.duration_since(live.taken_at));

    let rome = &emil.find_towns("rome, ital", None).await.unwrap()[0];
    assert_eq!(rome.address, "Rome, Latium, Italy");
    let there = Some((rome.latitude, rome.longitude));
    let nowhere = emil.set_facts(&PhotoFacts::taken_in([still.id], there)).await.unwrap();
    let now = emil.file(still.id).await.unwrap();
    assert_eq!((now.location.as_str(), now.place), ("Rome, Latium, Italy", there));
    assert_eq!(now.taken_at, after[1].taken_at);

    // Others from the same days were probably taken there too.
    let near = emil.find_towns("", Some(after[1].taken_at)).await.unwrap();
    assert_eq!(near.iter().map(|place| place.address.as_str()).next(), Some("Rome, Latium, Italy"));
    assert_eq!(emil.find_towns("59.913, 10.752", None).await.unwrap()[0].address, "Oslo, Norway");

    // Everything can be taken back.
    emil.set_facts(&nowhere).await.unwrap();
    emil.set_facts(&before).await.unwrap();
    let back = emil.file(still.id).await.unwrap();
    assert_eq!((back.taken_at, back.place, back.location.as_str()), (still.taken_at, still.place, ""));

    // All or nothing, and nobody learns about private photos of others.
    let mixed = PhotoFacts::taken_in([still.id, own.id], there);
    assert!(anna.set_facts(&mixed).await.is_err());
    assert_eq!(emil.file(still.id).await.unwrap().place, still.place);
    assert!(emil.set_facts(&PhotoFacts::taken_in([still.id], Some((95., 0.)))).await.is_err());
}

#[tokio::test]
async fn photos_that_are_turned_and_cropped() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let device = tempfile::tempdir().unwrap();
    // 900 × 1200 the right way up.
    let id = emil.upload(&write(device.path(), "beach.jpg", &photo(3)), Audience::Home, None, |_| ()).await.unwrap().id;
    let before = with_preview(&emil, id).await;
    let me = emil.me().await.unwrap().person;
    let face = Some(Face { x: 0.6, y: 0.1, width: 0.2, height: 0.1 });
    emil.add_tag(id, &NewTag { face, ..NewTag::of(Tagged::Person(me.id)) }).await.unwrap();

    // Computers with a folder of all files only notice another picture if it also has another date.
    let edited_at = async |id| {
        let tree = emil.tree(None).await.unwrap();
        tree.items.iter().find(|item| item.id == id).unwrap().edited_at
    };
    assert_eq!(edited_at(id).await, None);

    // Everybody at home may do it. The upper half, turned to the right.
    let crop = Crop { x: 0.5, y: 0., width: 0.5, height: 1. };
    let edit = Edit { turns: 1, tilt: 0., crop };
    let edited = anna.edit_photo(id, &edit).await.unwrap();
    assert_eq!((edited.width, edited.height, edited.id), (Some(600), Some(900), id));
    assert_eq!((edited.taken_at, edited.name.as_str()), (before.taken_at, "beach.jpg"));
    let first = edited_at(id).await.unwrap();
    // What others get is a whole photo that says when it was taken, with the pixels the right way up.
    let copy = device.path().join("copy.jpg");
    emil.download(id, &copy).await.unwrap();
    let facts = hub_media::facts(&copy);
    assert_eq!((facts.width, facts.height, facts.taken_at), (Some(600), Some(900), Some(before.taken_at)));
    let preview = image::load_from_memory(&emil.preview(id, PreviewSize::Large).await.unwrap()).unwrap();
    assert_eq!((preview.width(), preview.height()), (600, 900));
    let details = emil.details(id).await.unwrap();
    assert_eq!(details.edited.unwrap().edit, edit);
    // The photo as it was taken can still be looked at, to decide differently.
    let taken = image::load_from_memory(&emil.preview(details.edited.unwrap().from, PreviewSize::Large).await.unwrap());
    assert_eq!(taken.unwrap().height(), 1200);
    let face = details.tags[0].tag.face.unwrap();
    assert!((face.x - 0.6).abs() < 0.01 && (face.y - 0.6).abs() < 0.01, "{face:?}");

    // Again from the start, and not from what was left. Now the face is cut off, but Emil is still in the photo.
    let crop = Crop { x: 0., y: 0.5, width: 1., height: 0.5 };
    let edited = emil.edit_photo(id, &Edit { turns: 0, tilt: 0., crop }).await.unwrap();
    assert_eq!((edited.width, edited.height), (Some(900), Some(600)));
    assert!(edited_at(id).await.unwrap() > first);
    assert_eq!(emil.details(id).await.unwrap().tags[0].tag.face, None);
    // A copy can go back as well.
    let to = Destination { space: Audience::Private, parent: None };
    let copied = emil.copy_file(id, to).await.unwrap().id;
    for id in [id, copied] {
        let back = emil.edit_photo(id, &Edit::default()).await.unwrap();
        assert_eq!((back.width, back.height, back.size), (Some(900), Some(1200), before.size));
        let details = emil.details(id).await.unwrap();
        assert!(details.edited.is_none() && details.parts.is_empty());
    }
    assert_eq!(edited_at(id).await, None);
    let nonsense = Edit { turns: 9, ..Edit::default() };
    assert!(emil.edit_photo(id, &nonsense).await.is_err());
}
