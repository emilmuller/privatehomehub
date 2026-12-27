//! Storage services get everything a hub has, and may not learn anything from it.

mod common;

use std::{io::Cursor, time::Duration};

use common::{TestHub, family};
use hub_client::{
    Session,
    protocol::{
        Audience, BackupOverview, MoveFiles, NewBackup, NewFolder, PlaceConfig, S3, Secret, WebDav,
        ai::{AiProtocol, AiProvider, AiSettings},
        calendar::{EventDetails, EventStatus, When},
    },
};
use hub_pretend_storage::Storage;
use hub_server::{Config, Hub};
use jiff::civil::date;

async fn done(owner: &Session) -> BackupOverview {
    for _ in 0..600 {
        let overview = owner.backups().await.unwrap();
        if !overview.running && overview.home.moving.is_none() {
            return overview;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("the backup does not finish");
}

fn photo() -> Vec<u8> {
    let mut noise = 1u32;
    let picture = image::RgbImage::from_fn(1200, 900, |x, _| {
        noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        image::Rgb([(x / 5) as u8, (noise >> 24) as u8, 90])
    });
    let mut jpeg = Cursor::new(Vec::new());
    picture.write_to(&mut jpeg, image::ImageFormat::Jpeg).unwrap();
    jpeg.into_inner()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_service_cannot_read_what_it_keeps() {
    let service = Storage::start().await.unwrap();
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let device = tempfile::tempdir().unwrap();
    let write = |name: &str, content: &[u8]| {
        let path = device.path().join(name);
        std::fs::write(&path, content).unwrap();
        path
    };

    // Something of every kind, before the files move to a service and after it.
    let folder =
        NewFolder { space: Audience::Private, parent: None, name: "Divorce papers".into(), keep_out_of_photos: false };
    let folder = anna.create_folder(&folder).await.unwrap();
    let letter = "Nobody may know about the treasure. ".repeat(60_000);
    let letter_there = write("Letter to the lawyer.txt", letter.as_bytes());
    let letter_there = anna.upload(&letter_there, Audience::Private, Some(folder.id), |_| ()).await.unwrap();
    let service_for_files = MoveFiles { name: "Service".into(), place: Some(service.s3("files", None)) };
    emil.move_files(&service_for_files).await.unwrap();
    done(&emil).await;
    let photo = photo();
    let photo_there = write("Summer in Lisbon.jpg", &photo);
    let photo_there = anna.upload(&photo_there, Audience::Home, None, |_| ()).await.unwrap();
    for _ in 0..200 {
        if anna.file(photo_there.id).await.unwrap().has_preview {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    let calendar = emil.calendars().await.unwrap()[0].id;
    let day = date(2027, 5, 7);
    let appointment = EventDetails {
        calendar,
        title: "Appointment with the surgeon".into(),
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
    emil.add_event(&appointment).await.unwrap();
    let provider = AiProvider {
        name: "Claude".into(),
        protocol: AiProtocol::Claude,
        address: None,
        key: Some("the key for the AI".into()),
        has_key: true,
        account: None,
        passes_on: false,
    };
    emil.ai().change_settings(&AiSettings { providers: vec![provider], ..AiSettings::default() }).await.unwrap();

    let backups = [
        ("Copy", service.s3("copy", None)),
        ("Frozen", service.s3("frozen", Some("DEEP_ARCHIVE"))),
        ("Storage box", service.web_dav("copy")),
    ];
    for (name, place) in backups {
        emil.add_backup(&NewBackup { name: name.into(), place }).await.unwrap();
    }
    let overview = done(&emil).await;
    for backup in &overview.backups {
        assert_eq!(backup.state.problem, None, "{}", backup.name);
        assert!(backup.state.databases_at.is_some(), "{}", backup.name);
        // What is new waits before it goes into a frozen place.
        assert_eq!(backup.state.files == 0, backup.frozen, "{}", backup.name);
    }

    let key = emil.recovery_key().await.unwrap().key;
    let secrets = [
        "Divorce papers",
        "Letter to the lawyer",
        "treasure",
        "Summer in Lisbon",
        "surgeon",
        "Müller",
        "the key for the AI",
        "the password of the storage service",
        key.expose(),
        // How photos, compressed files, archives and databases begin.
        "JFIF\0",
        "secrets/",
        "postgres",
    ];
    assert_eq!(service.readable(&secrets), [""; 0]);
    let files = service.files();
    for kind in ["bucket/files/blobs", "bucket/copy/blobs", "bucket/copy/catalogue", "bucket/frozen/catalogue"] {
        assert!(files.keys().any(|name| name.starts_with(kind)), "{kind}");
    }
    for kind in ["dav/copy/blobs", "dav/copy/catalogue"] {
        assert!(files.keys().any(|name| name.starts_with(kind)), "{kind}");
    }
    // Names only say when a copy of the databases was made.
    for name in files.keys() {
        let (_, name) = name.split_once('/').unwrap();
        let parts: Vec<_> = name.split('/').skip(1).collect();
        let is_hex = |name: &str, len: usize| name.len() == len && name.bytes().all(|byte| byte.is_ascii_hexdigit());
        let says_nothing = match parts[..] {
            ["blobs", start, name] => is_hex(name, 64) && name.starts_with(start),
            ["catalogue", time] => {
                time.parse::<jiff::civil::Date>().is_ok() || time[..10].parse::<jiff::civil::Date>().is_ok()
            }
            _ => false,
        };
        assert!(says_nothing, "{name}");
    }
    // Nor does a size give away what somebody else has as well.
    for len in [letter.len(), photo.len()] {
        assert!(!files.values().any(|file| (len..len + len / 5000 + 200).contains(&file.len())), "{len}");
    }

    // An address on the internet has to be secure.
    let open = [
        PlaceConfig::WebDav(WebDav {
            url: "http://files.example.com/dav".into(),
            username: "emil".into(),
            password: Secret::new("password"),
            prefix: String::new(),
        }),
        PlaceConfig::S3(S3 {
            endpoint: Some("http://s3.example.com".into()),
            region: "auto".into(),
            bucket: "ours".into(),
            prefix: String::new(),
            access_key_id: "id".into(),
            secret_access_key: Secret::new("password"),
            storage_class: None,
        }),
    ];
    for place in open {
        let problem = emil.add_backup(&NewBackup { name: "Open".into(), place }).await.unwrap_err();
        assert!(problem.to_string().contains("isn't secure"), "{problem}");
    }

    // And all of it comes back with the recovery key, on a computer that has nothing else.
    let (hub_key, saved, address) = (hub.running.key, anna.save(), hub.running.address);
    let TestHub { config, running, folder } = hub;
    running.stop().await.unwrap();
    drop(folder);
    let new_computer = tempfile::tempdir().unwrap();
    let config = Config { data: Some(new_computer.path().join("hub")), listen: address, ..config };
    hub_server::restore_here(&config, service.web_dav("copy"), key.expose()).await.unwrap();
    let running = Hub::start(&config).await.unwrap();
    assert_eq!(running.key, hub_key);
    let anna = Session::restore(saved).await.unwrap();
    assert_eq!(anna.content(letter_there.id, 0..u64::MAX).await.unwrap(), letter.as_bytes());
    assert_eq!(anna.content(photo_there.id, 0..u64::MAX).await.unwrap(), photo);
    running.stop().await.unwrap();
}
