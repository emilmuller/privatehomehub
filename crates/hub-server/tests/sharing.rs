//! What one home lets another see and do, whatever kind of thing it is.

mod common;

use std::time::Duration;

use common::{
    TestHub,
    friends::{Friends, friends, until, upload},
    hears, refusal, set_field,
};
use hub_client::{
    Error, Session,
    protocol::{
        Audience, ChangeFile, Destination, File, FileKind, NewAlbum, NewFolder, NewUpload, PreviewSize, ProblemCode,
        Replaces, SameName, UploadState,
        activity::{By, Filter, Item as ActivityItem},
        calendar::*,
        homes::{ALBUMS, Access, FILES, OtherHome, Received, SCREENS},
        screens::{Act, Doing, Item, Look, Part, Touch},
    },
};
use jiff::civil::{Date, date};
use serde_json::json;
use uuid::Uuid;

const HOME: &str = "Europe/Copenhagen";
const PHOTO: &[u8] = include_bytes!("../../hub-media/tests/samples/placed.jpg");

/// What a page of another home shows here. In the tests, that home has a newer version with something new everywhere
/// ([`hub_conformance::newer`]), so the last part says that something is missing.
fn of_newer_home(mut look: Look) -> Look {
    let note = look.parts.pop();
    assert!(
        matches!(&note, Some(Part::Text { text, .. }) if text.starts_with("Some of this can't be shown")),
        "{note:?}"
    );
    look
}

async fn add_calendar(session: &Session, name: &str, audience: Audience) -> Calendar {
    fill_calendar(session, name, audience, CalendarContent::Events).await
}

async fn fill_calendar(session: &Session, name: &str, audience: Audience, content: CalendarContent) -> Calendar {
    let details = CalendarDetails {
        name: name.into(),
        description: "Everything about football".into(),
        color: "#3F7AE0".into(),
        icon: None,
        people: vec![],
        content,
    };
    session.add_calendar(&NewCalendar { audience, details }).await.unwrap()
}

fn event(calendar: Uuid, title: &str, day: Date) -> EventDetails {
    EventDetails {
        calendar,
        title: title.into(),
        when: When::Times {
            start: day.at(17, 0, 0, 0),
            end: day.at(18, 0, 0, 0),
            time_zone: HOME.into(),
            end_time_zone: None,
        },
        repeat: None,
        location: "Harbour Park".into(),
        notes: "Bring the blue shirts".into(),
        color: None,
        icon: None,
        busy: true,
        status: EventStatus::Confirmed,
        reminders: vec![45],
        people: vec![],
        guests: None,
        meeting: None,
    }
}

async fn month(session: &Session, calendar: Uuid) -> Vec<Occurrence> {
    let request = AgendaRequest {
        from: date(2027, 5, 1),
        to: date(2027, 6, 1),
        time_zone: HOME.into(),
        calendars: vec![calendar],
    };
    session.agenda(&request).await.unwrap().occurrences
}

fn titles(found: &[Occurrence]) -> Vec<&str> {
    found.iter().map(|found| found.title.as_str()).collect()
}

/// Waits until a calendar has exactly these events in May 2027.
async fn has(session: &Session, calendar: Uuid, wanted: &[&str]) -> Vec<Occurrence> {
    until(&format!("{wanted:?}"), || async {
        let found = month(session, calendar).await;
        (titles(&found) == wanted).then_some(found)
    })
    .await
}

async fn there(session: &Session) -> OtherHome {
    session.homes().await.unwrap().homes.remove(0)
}

async fn gets(session: &Session, name: &str) -> Received {
    until(name, || async { there(session).await.received.into_iter().find(|got| got.name == name) }).await
}

async fn sees_calendar(session: &Session, name: &str) -> Calendar {
    until(name, || async {
        let calendars = session.calendars().await.unwrap();
        calendars.into_iter().find(|calendar| calendar.details.name == name)
    })
    .await
}

async fn change(session: &Session, id: Uuid, change: impl FnOnce(&mut EventDetails)) -> Event {
    let event = session.event(id).await.unwrap();
    let mut details = event.details;
    change(&mut details);
    let edit = EditEvent {
        version: event.version,
        scope: Scope::All,
        original: None,
        undo: None,
        details,
        attachments: Default::default(),
    };
    session.change_event(id, &edit).await.unwrap()
}

#[tokio::test]
async fn a_calendar_of_one_home_is_live_in_another() {
    let friends = friends().await;
    let Friends { emil, anna, kari, kari_home, .. } = &friends;
    let football = add_calendar(emil, "Football", Audience::Home).await;
    let item = football.id.to_string();
    emil.add_event(&event(football.id, "Training", date(2027, 5, 4))).await.unwrap();

    // Nobody shares anything by connecting.
    let sharing = emil.sharing("calendars", &item).await.unwrap();
    assert_eq!((sharing.name.as_str(), sharing.ways.len(), sharing.with.len()), ("Football", 3, 0));
    assert!(there(kari).await.received.is_empty());

    emil.share_with_home("calendars", &item, *kari_home, Access::Read).await.unwrap();
    let got = gets(kari, "Football").await;
    assert_eq!((got.area.as_str(), got.access), ("calendars", Access::Read));
    let theirs = sees_calendar(kari, "Football").await;
    assert_eq!((theirs.id, theirs.audience), (got.id, Audience::Home));
    assert!(!theirs.details.content.can_change());
    let seen = has(kari, theirs.id, &["Training"]).await;
    let training = kari.event(seen[0].event.unwrap()).await.unwrap().details;
    assert_eq!((training.location.as_str(), training.notes.as_str()), ("Harbour Park", "Bring the blue shirts"));
    assert!(training.reminders.is_empty(), "when Emil wants to be reminded is nothing for Kari");
    assert!(kari.add_event(&event(theirs.id, "Party", date(2027, 5, 5))).await.is_err());

    // Changes arrive by themselves.
    let game = anna.add_event(&event(football.id, "Game", date(2027, 5, 9))).await.unwrap();
    has(kari, theirs.id, &["Training", "Game"]).await;
    change(anna, game.id, |game| game.title = "Final".into()).await;
    has(kari, theirs.id, &["Training", "Final"]).await;

    // Now Kari can change things too, and both sides have what the other one does.
    anna.share_with_home("calendars", &item, *kari_home, Access::Edit).await.unwrap();
    until("the right to edit", || async {
        sees_calendar(kari, "Football").await.details.content.can_change().then_some(())
    })
    .await;
    let seen = has(kari, theirs.id, &["Training", "Final"]).await;
    change(kari, seen[0].event.unwrap(), |event| {
        event.title = "Long training".into();
        event.reminders = vec![10];
    })
    .await;
    let ours = has(emil, football.id, &["Long training", "Final"]).await;
    assert_eq!(ours[0].reminders, [45], "everybody keeps their own reminders");
    kari.add_event(&event(theirs.id, "Barbecue", date(2027, 5, 20))).await.unwrap();
    let ours = has(anna, football.id, &["Long training", "Final", "Barbecue"]).await;
    assert!(ours[2].reminders.is_empty());
    assert_eq!(emil.event(ours[2].event.unwrap()).await.unwrap().created_by, None);
    change(anna, ours[2].event.unwrap(), |event| event.location = "At Kari's place".into()).await;
    until("the new place", || async {
        let seen = month(kari, theirs.id).await;
        seen.iter().any(|seen| seen.location == "At Kari's place").then_some(())
    })
    .await;
    assert_eq!(month(kari, theirs.id).await[0].reminders, [10]);

    // From here on they only see when somebody is busy.
    emil.share_with_home("calendars", &item, *kari_home, Access::Busy).await.unwrap();
    let seen = has(kari, theirs.id, &["Busy", "Busy", "Busy"]).await;
    for seen in seen {
        let event = kari.event(seen.event.unwrap()).await.unwrap().details;
        assert!(event.location.is_empty() && event.notes.is_empty());
    }
    assert!(kari.search_events("training").await.unwrap().is_empty(), "nothing of before is left");

    // What it is called follows, as long as nobody there calls it something else.
    let mut details = football.details.clone();
    details.name = "Football 2027".into();
    let version = emil.calendars().await.unwrap().iter().find(|found| found.id == football.id).unwrap().version;
    emil.change_calendar(football.id, &EditCalendar { version, details }).await.unwrap();
    let renamed = sees_calendar(kari, "Football 2027").await;
    assert_eq!(renamed.id, theirs.id);

    // Kari does not want to see it, and later does.
    kari.delete_calendar(theirs.id).await.unwrap();
    assert!(gets(kari, "Football 2027").await.is_hidden);
    kari.hide_received(theirs.id, false).await.unwrap();
    has(kari, sees_calendar(kari, "Football 2027").await.id, &["Busy", "Busy", "Busy"]).await;

    // What is only for Emil now is not for anybody else, also not for another home.
    let ours = there(anna).await.shares;
    assert!(ours.iter().any(|share| share.label == "Football 2027" && share.access == Access::Busy && share.is_mine));
    anna.unshare_with_home("calendars", &item, *kari_home).await.unwrap();
    until("the end of it", || async {
        let gone = kari.calendars().await.unwrap().iter().all(|calendar| calendar.id != theirs.id);
        (gone && there(kari).await.received.is_empty()).then_some(())
    })
    .await;
}

#[tokio::test]
async fn only_what_somebody_sees_can_be_shared() {
    let friends = friends().await;
    let Friends { emil, anna, kari, kari_home, our_home, .. } = &friends;
    let secret = add_calendar(anna, "Surprises", Audience::Private).await;
    let item = secret.id.to_string();
    anna.add_event(&event(secret.id, "Balloons", date(2027, 5, 7))).await.unwrap();
    assert!(emil.sharing("calendars", &item).await.is_err());
    assert!(emil.share_with_home("calendars", &item, *kari_home, Access::Read).await.is_err());
    anna.share_with_home("calendars", &item, *kari_home, Access::Read).await.unwrap();
    let theirs = sees_calendar(kari, "Surprises").await;
    has(kari, theirs.id, &["Balloons"]).await;
    // That she does is nobody else's business at home.
    assert!(there(emil).await.shares.iter().all(|share| share.label != "Surprises"));
    assert!(there(anna).await.shares.iter().any(|share| share.label == "Surprises"));

    // It stays Anna's. Kari cannot give it to anybody, not even back.
    let refused = kari.share_with_home("calendars", &theirs.id.to_string(), *our_home, Access::Read).await;
    assert!(refused.is_err());

    // Emil shared something of the family that Anna then keeps to herself. He cannot see it any more, so neither can
    // Kari.
    let plans = add_calendar(anna, "Plans", Audience::Home).await;
    anna.add_event(&event(plans.id, "Paris", date(2027, 5, 8))).await.unwrap();
    emil.share_with_home("calendars", &plans.id.to_string(), *kari_home, Access::Read).await.unwrap();
    has(kari, sees_calendar(kari, "Plans").await.id, &["Paris"]).await;
    anna.share_calendar(plans.id, Audience::Private).await.unwrap();
    until("the end of the plans", || async {
        let calendars = kari.calendars().await.unwrap();
        calendars.iter().all(|calendar| calendar.details.name != "Plans").then_some(())
    })
    .await;

    // Whoever restores something shares it again with those who saw it when it was deleted, and with nobody else.
    let gone = async |name: &str| {
        until("the end of it", || async {
            let calendars = kari.calendars().await.unwrap();
            calendars.iter().all(|calendar| calendar.details.name != name).then_some(())
        })
        .await;
    };
    for (calendar, name) in [(plans.id, "Plans"), (secret.id, "Surprises")] {
        let deleted = anna.delete_calendar(calendar).await.unwrap().change;
        gone(name).await;
        anna.undo_change(deleted).await.unwrap();
    }
    let theirs = sees_calendar(kari, "Surprises").await;
    has(kari, theirs.id, &["Balloons"]).await;
    gone("Plans").await;

    // What another home shares goes when the connection ends.
    emil.end_home(*kari_home).await.unwrap();
    until("the end of everything", || async {
        let calendars = kari.calendars().await.unwrap();
        calendars.iter().all(|calendar| calendar.id != theirs.id).then_some(())
    })
    .await;
}

#[tokio::test]
async fn calendars_that_fill_themselves_can_be_shared_too() {
    let friends = friends().await;
    let Friends { emil, kari, kari_home, .. } = &friends;
    let content = CalendarContent::Holidays { country: Some("DK".into()), region: None, kind: None };
    let holidays = fill_calendar(emil, "Danish holidays", Audience::Home, content).await;
    let football = add_calendar(emil, "Football", Audience::Home).await;
    emil.add_event(&event(football.id, "Training", date(2027, 5, 4))).await.unwrap();
    let content = CalendarContent::Combined { calendars: vec![football.id, holidays.id] };
    let both = fill_calendar(emil, "Both", Audience::Home, content).await;

    let ways = async |id: Uuid| emil.sharing("calendars", &id.to_string()).await.unwrap().ways;
    assert_eq!(ways(holidays.id).await, [Access::Read]);
    assert_eq!(ways(both.id).await, [Access::Busy, Access::Read]);
    emil.share_with_home("calendars", &both.id.to_string(), *kari_home, Access::Read).await.unwrap();
    let theirs = sees_calendar(kari, "Both").await;
    let seen = until("both", || async {
        let seen = month(kari, theirs.id).await;
        (seen.len() > 1).then_some(seen)
    })
    .await;
    assert!(titles(&seen).contains(&"Training"), "{:?}", titles(&seen));
}

async fn folder(session: &Session, parent: Option<Uuid>, name: &str) -> File {
    let folder = NewFolder { space: Audience::Home, parent, name: name.into(), keep_out_of_photos: false };
    session.create_folder(&folder).await.unwrap()
}

async fn put(session: &Session, parent: Uuid, name: &str, content: &[u8]) -> File {
    let device = tempfile::tempdir().unwrap();
    let path = device.path().join(name);
    std::fs::write(&path, content).unwrap();
    session.upload(&path, Audience::Home, Some(parent), |_| {}).await.unwrap()
}

async fn inside(session: &Session, folder: Option<Uuid>) -> Vec<File> {
    // Page by page until there is no more, as the app does.
    let mut files = Vec::new();
    loop {
        let page = session.files(Audience::Home, folder, files.len()).await.unwrap();
        if page.is_empty() {
            return files;
        }
        files.extend(page);
        assert!(files.len() < 1000, "the list never ends");
    }
}

/// Waits until a folder holds exactly these, in any order.
async fn holds(session: &Session, folder: Option<Uuid>, names: &[&str]) -> Vec<File> {
    let mut names = names.to_vec();
    names.sort_unstable();
    until(&format!("{names:?}"), || async {
        let files = inside(session, folder).await;
        let mut there: Vec<&str> = files.iter().map(|file| file.name.as_str()).collect();
        there.sort_unstable();
        (there == names).then_some(files)
    })
    .await
}

fn called<'a>(files: &'a [File], name: &str) -> &'a File {
    files.iter().find(|file| file.name == name).unwrap()
}

fn rename(name: &str) -> ChangeFile {
    ChangeFile { name: Some(name.into()), ..Default::default() }
}

fn move_into(folder: Option<Uuid>) -> ChangeFile {
    ChangeFile { move_to: Some(Destination { space: Audience::Home, parent: folder }), ..Default::default() }
}

#[tokio::test]
async fn a_folder_of_one_home_is_open_to_another() {
    let friends = friends().await;
    let Friends { emil, anna, kari, kari_home, our_home, .. } = &friends;
    let cabin = folder(emil, None, "Cabin").await;
    let plans = folder(emil, Some(cabin.id), "Plans").await;
    let keys = put(emil, cabin.id, "keys.txt", b"Under the red stone").await;
    let photo = put(emil, cabin.id, "placed.jpg", PHOTO).await;
    let map = put(emil, plans.id, "map.txt", b"Left at the lake").await;
    let other = upload(emil, Audience::Home, "budget.txt", b"Nothing for Kari").await;
    assert!(emil.file(photo.id).await.unwrap().place.is_some());

    let item = cabin.id.to_string();
    emil.share_with_home(FILES, &item, *kari_home, Access::Read).await.unwrap();
    let got = gets(kari, "Cabin").await;
    assert_eq!((got.area.as_str(), got.icon.as_deref()), (FILES, Some("folder")));
    let top = holds(kari, None, &["Cabin"]).await;
    let theirs = &top[0];
    let home = theirs.home.as_ref().unwrap();
    assert_eq!((theirs.id, theirs.kind, theirs.inside), (got.id, FileKind::Folder, Some(3)));
    assert_eq!((home.id, home.can_edit), (*our_home, false));
    let files = holds(kari, Some(theirs.id), &["Plans", "keys.txt", "placed.jpg"]).await;
    let (their_plans, their_photo) = (called(&files, "Plans"), called(&files, "placed.jpg"));
    assert_eq!((their_photo.place, their_photo.parent), (None, Some(theirs.id)));
    assert_eq!(&kari.content(called(&files, "keys.txt").id, 0..100).await.unwrap()[..], b"Under the red stone");
    // The other hub makes it while it goes on with something else.
    until("the small version", || async { kari.preview(their_photo.id, PreviewSize::Small).await.ok() }).await;
    let deeper = holds(kari, Some(their_plans.id), &["map.txt"]).await;
    assert_eq!(&kari.content(deeper[0].id, 0..100).await.unwrap()[..], b"Left at the lake");

    // To look is all that Kari can do.
    let no = |refused: Result<File, _>| refusal(refused.unwrap_err());
    assert_eq!(no(kari.change_file(deeper[0].id, &rename("way.txt")).await), ProblemCode::NotAllowed);
    assert_eq!(refusal(kari.move_to_trash(deeper[0].id).await.unwrap_err()), ProblemCode::NotAllowed);
    let mine = upload(kari, Audience::Private, "mine.txt", b"Something of Kari").await;
    let into = Destination { space: Audience::Home, parent: Some(theirs.id) };
    assert_eq!(no(kari.copy_file(mine.id, into).await), ProblemCode::NotAllowed);

    // Now she can change things, and everybody sees it.
    anna.share_with_home(FILES, &item, *kari_home, Access::Edit).await.unwrap();
    until("the right to edit", || async {
        inside(kari, None).await[0].home.as_ref().is_some_and(|home| home.can_edit).then_some(())
    })
    .await;
    let renamed = kari.change_file(deeper[0].id, &rename("way.txt")).await.unwrap();
    assert_eq!((renamed.id, renamed.name.as_str()), (deeper[0].id, "way.txt"));
    assert_eq!(emil.file(map.id).await.unwrap().name, "way.txt");
    kari.change_file(deeper[0].id, &move_into(Some(theirs.id))).await.unwrap();
    holds(anna, Some(cabin.id), &["Plans", "keys.txt", "placed.jpg", "way.txt"]).await;
    holds(kari, Some(their_plans.id), &[]).await;
    let added = put(kari, their_plans.id, "beach.jpg", PHOTO).await;
    assert_eq!((added.name.as_str(), added.home.as_ref().map(|home| home.id)), ("beach.jpg", Some(*our_home)));
    let ours = holds(emil, Some(plans.id), &["beach.jpg"]).await;
    assert_eq!((ours[0].place, ours[0].size), (None, PHOTO.len() as u64), "where Kari was stays with Kari");
    kari.copy_file(mine.id, into).await.unwrap();
    let wood = folder(kari, Some(their_plans.id), "Wood").await;
    put(kari, wood.id, "list.txt", b"Birch").await;
    let ours = holds(emil, Some(plans.id), &["beach.jpg", "Wood"]).await;
    holds(emil, Some(called(&ours, "Wood").id), &["list.txt"]).await;

    // New content, unless somebody was quicker.
    let write = async |session: &Session, file: &File, content: &[u8]| {
        let was = blake3::hash(b"Under the red stone").as_bytes().to_vec();
        let new = NewUpload {
            space: Audience::Home,
            parent: file.parent,
            name: "keys.txt".into(),
            mime: String::new(),
            size: content.len() as u64,
            content: blake3::hash(content).as_bytes().to_vec().into(),
            modified_at: None,
            replaces: Some(Replaces { file: file.id, content: was.into() }),
            history: None,
            unsorted: false,
            same_name: SameName::Both,
        };
        let mut file = tempfile::tempfile().unwrap();
        std::io::Write::write_all(&mut file, content).unwrap();
        match session.begin_upload(&new).await? {
            UploadState::Send { upload, offset } => {
                let mut file = tokio::fs::File::from_std(file);
                session.continue_upload(&mut file, upload, offset, |_| {}).await
            }
            other => panic!("{other:?}"),
        }
    };
    let their_keys = called(&files, "keys.txt");
    write(kari, their_keys, b"With the neighbour").await.unwrap();
    assert_eq!(&emil.content(keys.id, 0..100).await.unwrap()[..], b"With the neighbour");
    assert_eq!(refusal(write(kari, their_keys, b"In the shed").await.unwrap_err()), ProblemCode::Conflict);

    // Only within what is shared.
    let refused = kari.change_file(their_keys.id, &move_into(None)).await;
    assert!(refused.is_err());
    assert!(kari.change_file(theirs.id, &rename("Mine")).await.is_err());
    kari.move_to_trash(their_keys.id).await.unwrap();
    holds(emil, Some(cabin.id), &["Plans", "placed.jpg", "way.txt", "mine.txt"]).await;
    assert!(emil.trash().await.unwrap().iter().any(|file| file.id == keys.id));

    // What leaves the folder is out of reach at once.
    let way = holds(kari, Some(theirs.id), &["Plans", "placed.jpg", "way.txt", "mine.txt"]).await;
    emil.change_file(map.id, &move_into(None)).await.unwrap();
    assert!(kari.content(called(&way, "way.txt").id, 0..10).await.is_err());

    // Kari keeps a copy of all of it, which stays.
    let kept = kari.copy_file(theirs.id, Destination { space: Audience::Home, parent: None }).await.unwrap();
    assert!(kept.home.is_none());
    let files = holds(kari, Some(kept.id), &["Plans", "placed.jpg", "mine.txt"]).await;
    holds(kari, Some(called(&files, "Plans").id), &["beach.jpg", "Wood"]).await;

    // She does not want to see it, and later does.
    kari.move_to_trash(theirs.id).await.unwrap();
    until("only the copy", || async { inside(kari, None).await.iter().all(|file| file.home.is_none()).then_some(()) })
        .await;
    assert!(emil.file(cabin.id).await.is_ok(), "nothing happens to it at home");
    kari.hide_received(got.id, false).await.unwrap();
    until("both", || async { inside(kari, None).await.iter().any(|file| file.home.is_some()).then_some(()) }).await;

    // A single file, and the end of the folder.
    emil.share_with_home(FILES, &other.id.to_string(), *kari_home, Access::Read).await.unwrap();
    emil.move_to_trash(cabin.id).await.unwrap();
    let only = until("only the budget", || async {
        let files = inside(kari, None).await;
        let theirs: Vec<File> = files.into_iter().filter(|file| file.home.is_some()).collect();
        matches!(&theirs[..], [file] if file.name == "budget.txt").then_some(theirs)
    })
    .await;
    assert_eq!(&kari.content(only[0].id, 0..100).await.unwrap()[..], b"Nothing for Kari");
    assert!(kari.content(their_photo.id, 0..10).await.is_err());
    // Restored, it is back there as well, and Kari can still change what is in it.
    emil.bring_back(cabin.id).await.unwrap();
    until("the folder again", || async {
        let files = inside(kari, None).await;
        let there = files.iter().find(|file| file.kind == FileKind::Folder && file.home.is_some())?;
        there.home.as_ref().unwrap().can_edit.then_some(())
    })
    .await;
}

#[tokio::test]
async fn two_homes_fill_an_album() {
    let friends = friends().await;
    let Friends { emil, anna, kari, kari_home, .. } = &friends;
    let album = emil.create_album(&NewAlbum { space: Audience::Home, name: "Summer".into() }).await.unwrap();
    let ours = upload(emil, Audience::Home, "ours.jpg", PHOTO).await;
    emil.add_to_album(album.id, ours.id).await.unwrap();
    emil.share_with_home(ALBUMS, &album.id.to_string(), *kari_home, Access::Edit).await.unwrap();
    let theirs = until("the album", || async {
        kari.albums().await.unwrap().into_iter().find(|album| album.name == "Summer" && album.count == 1)
    })
    .await;
    assert!(theirs.home.as_ref().unwrap().can_edit);

    // It can be a private photo of Kari. Where it was taken stays with her.
    let png = include_bytes!("../../hub-media/tests/samples/placed.mov");
    let mine = upload(kari, Audience::Private, "waves.mov", png).await;
    kari.add_to_album(theirs.id, mine.id).await.unwrap();
    let both = until("both", || async {
        let photos = anna.album(album.id, 0).await.unwrap();
        (photos.len() == 2).then_some(photos)
    })
    .await;
    let added = called(&both, "waves.mov");
    assert_eq!((added.place, added.space), (None, Audience::Home));
    let from = holds(emil, added.parent, &["waves.mov"]).await;
    assert_eq!(emil.file(from[0].parent.unwrap()).await.unwrap().name, "From Kari's place");
    let seen = until("both there", || async {
        let photos = kari.album(theirs.id, 0).await.unwrap();
        (photos.len() == 2).then_some(photos)
    })
    .await;

    // Twice is once.
    kari.add_to_album(theirs.id, mine.id).await.unwrap();
    assert_eq!(anna.album(album.id, 0).await.unwrap().len(), 2);
    // Taken out of the album, it is still there.
    kari.remove_from_album(theirs.id, called(&seen, "ours.jpg").id).await.unwrap();
    until("one", || async { (anna.album(album.id, 0).await.unwrap().len() == 1).then_some(()) }).await;
    assert!(emil.file(ours.id).await.unwrap().trashed_at.is_none());
    // The album is Emil's.
    assert!(kari.rename_album(theirs.id, "Mine").await.is_err());
    kari.delete_album(theirs.id).await.unwrap();
    until("nothing", || async { kari.albums().await.unwrap().is_empty().then_some(()) }).await;
    assert_eq!(emil.albums().await.unwrap().len(), 1);
}

/// Saves a page the way the assistant does. It is about what is on the packing lists, because those are there.
async fn build(hub: &TestHub, screen: Uuid, view: &str) {
    let code = format!(
        "const things = () => sql`select id, name, done_at is not null as done from to_dos order by id`;
        const actions = {{
            add: ({{ name }}) => {{ if (!name) throw new Error('What is it?'); sql`insert into to_dos (name) values (${{name}})`; return me.name + ' added ' + name; }},
            tick: ({{ id }}) => {{ sql`update to_dos set done_at = now() where id = ${{id}}`; }},
        }};
        const view = () => [{view}];"
    );
    let save =
        "insert into screens (screen, name, icon, about, code) values ($1, 'Wishes', 'gift', 'What we want', $2)";
    sqlx::query(save).bind(screen).bind(code).execute(&mut hub.home().await).await.unwrap();
}

fn why(answer: Result<Look, Error>) -> String {
    match answer {
        Err(Error::Refused(problem)) => problem.title,
        other => panic!("{other:?}"),
    }
}

fn listed(look: &Look) -> Vec<&Item> {
    let lists =
        look.parts.iter().filter_map(|part| if let Part::List { items, .. } = part { Some(items) } else { None });
    lists.flatten().collect()
}

fn wishes(look: &Look) -> Vec<&str> {
    listed(look).into_iter().map(|item| item.title.as_str()).collect()
}

/// Presses what runs this action, as an app does.
fn press(act: &Act) -> Touch {
    let Act::Run { action, with, .. } = act else { panic!("{act:?}") };
    let doing = Doing { action: action.clone(), with: with.clone(), ..Doing::default() };
    Touch { act: Some(doing), ..Touch::default() }
}

fn add(name: &str) -> Touch {
    press(&serde_json::from_value(json!({ "run": { "action": "add", "with": { "name": name } } })).unwrap())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_page_the_assistant_built_is_live_in_both_homes() {
    let friends = friends().await;
    let Friends { hub, emil, anna, kari, kari_home, .. } = &friends;
    let wish = Uuid::now_v7();
    let plain =
        "list(things().map(t => ({ title: t.name, checked: t.done, check: act('tick', { id: t.id }) }))), ask_us()";
    let plain = plain.replace("ask_us()", "button('Ideas', ask('Think of something')), agenda(today, today)");
    build(hub, wish, &plain).await;
    emil.screen(wish, &add("A kite")).await.unwrap();

    // With read only they see it, and nothing that anybody could press.
    emil.share_with_home(SCREENS, &wish.to_string(), *kari_home, Access::Read).await.unwrap();
    let id = gets(kari, "Wishes").await.id;
    let page = kari.screens().await.unwrap().into_iter().find(|screen| screen.id == id).unwrap();
    assert!(page.page && page.home.as_ref().is_some_and(|home| !home.can_edit), "{page:?}");
    let seen = of_newer_home(kari.screen(id, &Touch::default()).await.unwrap());
    assert_eq!((wishes(&seen), seen.parts.len()), (vec!["A kite"], 1), "{seen:?}");
    assert!(listed(&seen)[0].check.is_none());
    let tick = press(listed(&anna.screen(wish, &Touch::default()).await.unwrap())[0].check.as_ref().unwrap());
    assert_eq!(refusal(kari.screen(id, &tick).await.unwrap_err()), ProblemCode::NotAllowed);

    // What changes here is there right away, and the other way round.
    let mut changes = std::pin::pin!(kari.changes());
    emil.screen(wish, &add("A drum")).await.unwrap();
    assert!(hears(&mut changes, "screens").await);
    let two = |look: Look| (wishes(&look) == ["A kite", "A drum"]).then_some(());
    until("the drum", || async { two(kari.screen(id, &Touch::default()).await.unwrap()) }).await;
    emil.share_with_home(SCREENS, &wish.to_string(), *kari_home, Access::Edit).await.unwrap();
    until("something to press", || async {
        listed(&kari.screen(id, &Touch::default()).await.unwrap())[0].check.is_some().then_some(())
    })
    .await;
    assert_eq!(why(kari.screen(id, &add("")).await), "What is it?");
    let done = kari.screen(id, &add("A boat")).await.unwrap();
    assert_eq!(done.say.as_deref(), Some("Kari added A boat"));
    assert_eq!(of_newer_home(kari.screen(id, &tick).await.unwrap()).parts.len(), 1);
    let here = anna.screen(wish, &Touch::default()).await.unwrap();
    assert_eq!((wishes(&here), listed(&here)[0].checked), (vec!["A kite", "A drum", "A boat"], Some(true)));

    // Whoever may not see a thing cannot find out about it either.
    assert_eq!(refusal(kari.screen(wish, &Touch::default()).await.unwrap_err()), ProblemCode::NotFound);
    emil.unshare_with_home(SCREENS, &wish.to_string(), *kari_home).await.unwrap();
    assert_eq!(refusal(kari.screen(id, &tick).await.unwrap_err()), ProblemCode::NotFound);
    until("the end of it", || async {
        kari.screens().await.unwrap().iter().all(|screen| screen.name != "Wishes").then_some(())
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_page_that_shows_more_waits_for_a_new_yes() {
    let friends = friends().await;
    let Friends { hub, emil, kari, kari_home, .. } = &friends;
    let wish = Uuid::now_v7();
    let plain = "list(things().map(t => t.name))";
    build(hub, wish, plain).await;
    emil.screen(wish, &add("A kite")).await.unwrap();
    emil.share_with_home(SCREENS, &wish.to_string(), *kari_home, Access::Edit).await.unwrap();
    let id = gets(kari, "Wishes").await.id;
    let look = async || of_newer_home(kari.screen(id, &Touch::default()).await.unwrap());
    let waits = |look: &Look| matches!(&look.parts[..], [Part::Empty { button: None, .. }]);
    assert_eq!(wishes(&look().await), ["A kite"]);

    // The assistant puts something on it that nobody has agreed to.
    build(hub, wish, &format!("{plain}, list(sql`select name from entities where kind = 'person'`.map(p => p.name))"))
        .await;
    assert!(waits(&look().await));
    assert!(waits(&of_newer_home(kari.screen(id, &add("A drum")).await.unwrap())), "nothing can be done there either");
    let sharing = emil.sharing(SCREENS, &wish.to_string()).await.unwrap();
    assert!(sharing.with[0].shows_more);
    emil.share_with_home(SCREENS, &wish.to_string(), *kari_home, Access::Edit).await.unwrap();
    assert_eq!(wishes(&look().await).len(), 3, "a wish, and two people");

    // Hiding the name of a table does not help.
    let hidden =
        format!("{plain}, list(sql(['select id::text as name from cal' + 'endars']).map(p => p.name)), text('Hi')");
    build(hub, wish, &hidden).await;
    assert!(waits(&look().await));
    // What was changed lately says what is in other tables, so no page can read it.
    build(hub, wish, &format!("{plain}, list(sql`select became::text as name from hub.changes`.map(c => c.name))"))
        .await;
    assert!(kari.screen(id, &Touch::default()).await.is_err());
    let caught =
        "(() => { try { sql(['select 1 / (count(*) - count(*)) from cal' + 'endars']); } catch { return 'No'; } })()";
    build(hub, wish, &format!("{plain}, {caught}")).await;
    assert!(kari.screen(id, &Touch::default()).await.is_err());
    build(hub, wish, plain).await;
    assert_eq!(wishes(&look().await), ["A kite"]);
}

/// Whoever wants another home to know a personal number has to tell them. No page and no calendar does it for them.
#[tokio::test(flavor = "multi_thread")]
async fn details_about_people_never_leave_the_home() {
    let friends = friends().await;
    let Friends { hub, emil, kari, kari_home, .. } = &friends;
    let me = emil.me().await.unwrap().person.id;
    set_field(emil, me, Audience::Home, "Shoe size", "44").await;
    let wish = Uuid::now_v7();
    let item = wish.to_string();
    let plain = "list(things().map(t => t.name))";
    let share = async || emil.share_with_home(SCREENS, &item, *kari_home, Access::Read).await;
    let refused = |answer: Result<(), Error>| match answer {
        Err(Error::Refused(problem)) => assert!(problem.title.starts_with("Details about people"), "{problem:?}"),
        other => panic!("{other:?}"),
    };

    // A page that shows them is for this home only, also if it is shared already.
    let telling = format!("{plain}, list(sql`select shoe_size from people_details`.map(f => f.shoe_size))");
    build(hub, wish, &telling).await;
    refused(share().await);
    let sharing = emil.sharing(SCREENS, &item).await.unwrap();
    assert!(sharing.ways.is_empty() && sharing.why_not.is_some(), "{sharing:?}");
    build(hub, wish, plain).await;
    share().await.unwrap();
    let id = gets(kari, "Wishes").await.id;
    let look = async || kari.screen(id, &Touch::default()).await.map(of_newer_home);
    assert_eq!(look().await.unwrap().parts.len(), 1);
    build(
        hub,
        wish,
        &format!("{plain}, list(sql(['select shoe_size from people_det' + 'ails']).map(f => f.shoe_size))"),
    )
    .await;
    for _ in 0..2 {
        assert!(matches!(&look().await.unwrap().parts[..], [Part::Empty { button: None, .. }]));
        // Agreeing to it changes nothing.
        share().await.unwrap();
    }
    build(hub, wish, &telling).await;
    assert!(!format!("{:?}", look().await).contains("44"));
    emil.screen(wish, &add("A kite")).await.unwrap();
    until("the end of it", || async { emil.sharing(SCREENS, &item).await.unwrap().with.is_empty().then_some(()) })
        .await;

    // A calendar can be made of anything, too.
    let view = "create view calendar_sizes as
        select id, name || ' ' || shoe_size as title, current_date as day from people_details join entities using (id)";
    hub.assists(None, view).await;
    let content = CalendarContent::Live { view: "calendar_sizes".into() };
    let live = fill_calendar(emil, "Details", Audience::Home, content).await;
    let content = CalendarContent::Combined { calendars: vec![live.id] };
    let both = fill_calendar(emil, "Everything", Audience::Home, content).await;
    for calendar in [live, both] {
        refused(emil.share_with_home("calendars", &calendar.id.to_string(), *kari_home, Access::Busy).await);
    }
}

/// Waits for a line on the page Activity. The hub gathers what happens many times for a moment before it writes it.
async fn reads(session: &Session, title: &str) -> ActivityItem {
    for _ in 0..150 {
        let all = session.activity(None, Filter::Everything).await.unwrap().items;
        if let Some(found) = all.into_iter().find(|item| item.title == title) {
            return found;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    let all = session.activity(None, Filter::Everything).await.unwrap().items;
    panic!("nobody reads “{title}” in {:?}", all.iter().map(|item| &item.title).collect::<Vec<_>>())
}

fn who(item: &ActivityItem) -> Option<&str> {
    item.person.as_ref().map(|person| person.name.as_str())
}

/// What left the home, and where it went.
fn sent(item: &ActivityItem) -> Vec<(&str, &str)> {
    item.sent.iter().flatten().map(|sent| (sent.to.as_str(), sent.what.as_str())).collect()
}

#[tokio::test]
async fn people_read_what_went_to_another_home() {
    let friends = friends().await;
    let Friends { emil, anna, kari, kari_home, .. } = &friends;
    let ours = emil.hub().info().name.clone();
    let name = "Kari's place";

    // Connecting tells the other home something as well.
    let connected = reads(emil, &format!("Connected with {name}")).await;
    assert_eq!(
        (connected.by, connected.reason.as_deref()),
        (By::Hub, Some("Someone there accepted an invitation from Emil Müller"))
    );
    let introduction = "The name of this home, its address on the internet, and the version and features of its hub";
    assert_eq!(sent(&connected), [(name, introduction)]);
    let connected = reads(kari, &format!("Connected with {ours}")).await;
    assert_eq!((connected.by, who(&connected)), (By::Person, Some("Kari")));

    let football = add_calendar(emil, "Football", Audience::Home).await;
    emil.share_with_home("calendars", &football.id.to_string(), *kari_home, Access::Edit).await.unwrap();
    let shared = reads(anna, &format!("Shared the calendar Football with {name}")).await;
    assert_eq!((shared.by, who(&shared), shared.audience), (By::Person, Some("Emil Müller"), Audience::Home));
    assert_eq!(sent(&shared), [(name, "The calendar Football, to view and edit")]);

    // Whom others see is something that people decide for themselves.
    let me = anna.me().await.unwrap().person.id;
    for (on, said) in [(true, "Became visible"), (false, "Stopped being visible")] {
        anna.let_find(*kari_home, me, on).await.unwrap();
        assert_eq!(who(&reads(emil, &format!("{said} to {name}")).await), Some("Anna"));
    }

    // What Anna keeps to herself is only in her own list.
    let photo = upload(anna, Audience::Private, "placed.jpg", PHOTO).await;
    let album = NewAlbum { space: Audience::Private, name: "Gifts".into() };
    let album = anna.create_album(&album).await.unwrap();
    anna.add_to_album(album.id, photo.id).await.unwrap();
    anna.share_with_home(ALBUMS, &album.id.to_string(), *kari_home, Access::Read).await.unwrap();
    let shared = reads(anna, &format!("Shared the album Gifts with {name}")).await;
    assert_eq!((who(&shared), shared.audience), (Some("Anna"), Audience::Private));
    let theirs = until("the photo", || async {
        let albums = kari.albums().await.unwrap();
        let album = albums.into_iter().find(|album| album.name == "Gifts")?;
        kari.album(album.id, 0).await.unwrap().pop().filter(|photo| photo.has_preview)
    })
    .await;
    // The same photo twice is one photo.
    kari.preview(theirs.id, PreviewSize::Small).await.unwrap();
    kari.preview(theirs.id, PreviewSize::Large).await.unwrap();

    // Somebody there changes something here.
    let calendar = sees_calendar(kari, "Football").await;
    kari.add_event(&event(calendar.id, "Barbecue", date(2027, 5, 20))).await.unwrap();
    has(emil, football.id, &["Barbecue"]).await;
    let all = emil.activity(None, Filter::People).await.unwrap().items;
    let added = all.iter().flat_map(|item| &item.changes);
    let added = added.filter(|change| change.things.iter().any(|thing| thing.name == "Barbecue")).last().unwrap();
    assert_eq!((&added.by, added.home.as_deref()), (&None, Some(name)));

    let photos = reads(anna, &format!("Sent photos to {name}")).await;
    assert_eq!((photos.by, photos.amount.as_ref().unwrap().number), (By::Hub, 1));
    assert_eq!(sent(&photos), [(name, "Photos in the album Gifts, without the location")]);
    let updates = reads(emil, &format!("Sent updates to {name}")).await;
    assert!(sent(&updates).contains(&(name, "The calendar Football")), "{updates:?}");
    let changes = reads(kari, &format!("Sent changes to {ours}")).await;
    assert_eq!(sent(&changes), [(ours.as_str(), "Changes to the calendar Football")]);

    emil.unshare_with_home("calendars", &football.id.to_string(), *kari_home).await.unwrap();
    let stopped = reads(anna, &format!("Stopped sharing the calendar Football with {name}")).await;
    assert_eq!((who(&stopped), sent(&stopped).len()), (Some("Emil Müller"), 0));
    emil.end_home(*kari_home).await.unwrap();
    assert_eq!(who(&reads(anna, &format!("Disconnected from {name}")).await), Some("Emil Müller"));
    assert_eq!(reads(kari, &format!("{ours} disconnected")).await.by, By::Hub);

    for session in [emil, kari] {
        let all = session.activity(None, Filter::Everything).await.unwrap().items;
        assert!(all.iter().all(|item| !format!("{item:?}").contains("Gifts")), "{all:?}");
    }
}
