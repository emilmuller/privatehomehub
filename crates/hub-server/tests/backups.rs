//! Copies a hub to another disk, loses it, and brings it back.

mod common;

use std::{path::Path, time::Duration};

use common::{TestHub, back_up, family, finished, refusal};
use hub_client::{
    Session,
    messenger::{ChatKind, View},
    protocol::{
        Audience, BackupOverview, Folder, KeyCopy, MoveFiles, NewBackup, NewFolder, PlaceConfig, ProblemCode, Secret,
        ai::{AiProtocol, AiProvider, AiSettings},
    },
};
use hub_server::{Config, Hub};
use uuid::Uuid;

fn blobs(folder: &Path) -> Vec<std::path::PathBuf> {
    let Ok(entries) = std::fs::read_dir(folder) else { return vec![] };
    entries
        .flat_map(|entry| {
            let path = entry.unwrap().path();
            if path.is_dir() { blobs(&path) } else { vec![path] }
        })
        .collect()
}

/// A chat of these two, which the hub knows about.
async fn chat(one: &Session, other: &Session, folder: &Path) -> Uuid {
    let mut opened = Vec::new();
    for session in [one, other] {
        let chats = session.chats(folder).await.unwrap();
        let (session, open) = (session.clone(), chats.clone());
        tokio::spawn(async move { session.keep_up(&open).await });
        opened.push(chats);
    }
    let other = opened[1].me();
    let mut view = opened[0].view();
    let known = |view: &View| view.contacts.iter().any(|it| it.address == other && it.identity.is_some());
    view.wait_for(known).await.unwrap();
    let chat = opened[0].start(ChatKind::Direct, "", "", &[other], false).unwrap();
    opened[0].say(chat, "Look").unwrap();
    let arrived = |view: &View| view.chat(chat).is_some_and(|it| it.messages.iter().any(|it| it.number.is_some()));
    view.wait_for(arrived).await.unwrap();
    chat
}

#[tokio::test(flavor = "multi_thread")]
async fn a_hub_survives_the_loss_of_its_computer() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let device = tempfile::tempdir().unwrap();
    let mut files = Vec::new();
    for (n, space) in [Audience::Home, Audience::Private, Audience::Private].into_iter().enumerate() {
        let path = device.path().join(format!("{n}.txt"));
        std::fs::write(&path, format!("content {n} ").repeat(50_000)).unwrap();
        files.push(anna.upload(&path, space, None, |_| ()).await.unwrap());
    }

    let chat = chat(&anna, &emil, device.path()).await;
    let sent = anna.send_chat_bytes(chat, "a photo for you".into()).await.unwrap();
    let regretted = anna.send_chat_bytes(chat, "a silly photo".into()).await.unwrap();

    let provider = AiProvider {
        name: "Claude".into(),
        protocol: AiProtocol::Claude,
        address: None,
        key: Some("key for the AI".into()),
        has_key: true,
        account: None,
        passes_on: false,
    };
    let ai = AiSettings { providers: vec![provider], ..AiSettings::default() };
    emil.ai().change_settings(&ai).await.unwrap();
    for file in blobs(&hub.folder.path().join("secrets")) {
        let content = String::from_utf8_lossy(&std::fs::read(&file).unwrap()).into_owned();
        assert!(!content.contains("key for the AI"), "{} is not sealed", file.display());
    }

    let disk = tempfile::tempdir().unwrap();
    let place = |path: &Path| PlaceConfig::Folder(Folder { path: path.into() });
    let new = |path: &Path| NewBackup { name: "Second disk".into(), place: place(path) };
    assert_eq!(refusal(anna.add_backup(&new(disk.path())).await.unwrap_err()), ProblemCode::NotAllowed);
    assert_eq!(refusal(anna.recovery_key().await.unwrap_err()), ProblemCode::NotAllowed);
    assert!(emil.add_backup(&new(&hub.folder.path().join("files"))).await.is_err());
    let backup = emil.add_backup(&new(disk.path())).await.unwrap();
    let overview = finished(&emil).await;
    assert_eq!((overview.files, overview.lost, overview.backups[0].state.files), (5, 0, 5));
    assert_eq!(overview.backups[0].state.problem, None);
    assert!(overview.backups[0].state.databases_at.is_some());
    let names = emil.backup_offers(None).await.unwrap();
    assert_eq!(names[0].id, "home");
    let later = emil.backup_offers(Some(2_000_000_000_000)).await.unwrap();
    assert_eq!((later[1].id.as_str(), later[1].frozen), ("aws-deep-archive-stockholm", true));
    assert!(emil.backup_disks().await.is_ok());

    // A file that vanishes at home comes back. One that was deleted on purpose also leaves the backup.
    let here = blobs(&hub.folder.path().join("files/blobs"));
    assert_eq!(here.len(), 5);
    std::fs::remove_file(&here[0]).unwrap();
    anna.move_to_trash(files[2].id).await.unwrap();
    anna.erase(files[2].id).await.unwrap();
    anna.take_back_chat_file(chat, regretted.id).await.unwrap();
    emil.run_backups().await.unwrap();
    let overview = finished(&emil).await;
    assert_eq!((overview.files, overview.lost, overview.backups[0].state.files), (3, 0, 3));
    assert_eq!(blobs(&hub.folder.path().join("files/blobs")).len(), 3);
    assert_eq!(blobs(&disk.path().join("blobs")).len(), 3);

    // Whoever asks for a backup gets one of right now, even if no file is new.
    let before = overview.backups[0].state.databases_at;
    // The name of a snapshot says to the second when it was made.
    tokio::time::sleep(Duration::from_secs(1)).await;
    emil.run_backups().await.unwrap();
    assert!(finished(&emil).await.backups[0].state.databases_at > before);

    // An empty folder in place of the disk is not a disk that has lost everything.
    let away = tempfile::tempdir().unwrap();
    std::fs::rename(disk.path(), away.path().join("disk")).unwrap();
    std::fs::create_dir(disk.path()).unwrap();
    emil.run_backups().await.unwrap();
    let overview = finished(&emil).await;
    assert_eq!(overview.backups[0].state.problem.as_deref(), Some("The disk isn't connected"));
    assert_eq!(std::fs::read_dir(disk.path()).unwrap().count(), 0);
    let disk = away.path().join("disk");

    // Databases are small once compressed, so copying them often is no burden.
    let snapshots = blobs(&disk.join("catalogue"));
    let sizes: Vec<u64> = snapshots.iter().map(|path| path.metadata().unwrap().len()).collect();
    assert!(!sizes.is_empty() && sizes.iter().all(|size| *size < 30_000_000), "{sizes:?}");

    // The computer is gone. What is left is the disk, which has another name now, and a piece of paper.
    let key = emil.recovery_key().await.unwrap().key;
    let (hub_key, saved) = (hub.running.key, anna.save());
    let address = hub.running.address;
    let TestHub { config, running, folder } = hub;
    running.stop().await.unwrap();
    drop(folder);
    let new_computer = tempfile::tempdir().unwrap();
    let config = Config { data: Some(new_computer.path().join("hub")), listen: address, ..config };
    let wrong = "0000-".repeat(14);
    assert!(hub_server::restore_here(&config, place(&disk), &wrong).await.is_err());
    hub_server::restore_here(&config, place(&disk), key.expose()).await.unwrap();
    // What the old computer protected does not open here.
    let safe = new_computer.path().join("hub/secrets/safe");
    for name in ["key", "key.bare"] {
        std::fs::write(safe.join(name), "of another computer").unwrap();
    }

    // Everyone's apps find the same hub, still signed in, and all files are there.
    let running = Hub::start(&config).await.unwrap();
    let again = hub_server::restore_here(&config, place(&disk), key.expose()).await;
    assert!(again.unwrap_err().to_string().contains("is already set up"));
    assert_eq!(running.key, hub_key);
    let anna = Session::restore(saved).await.unwrap();
    assert!(emil.ai().settings().await.unwrap().providers[0].has_key);
    assert!(!safe.join("key.sealed").exists());
    let overview = finished(&emil).await;
    assert_eq!((overview.files, overview.lost), (3, 0));
    assert_eq!(overview.backups[0].id, backup.id);
    // Whoever restored it had the key.
    assert!(overview.key_copy.unwrap().is_complete());
    assert_eq!(overview.backups[0].state.problem, None);
    let content = anna.content(files[1].id, 0..u64::MAX).await.unwrap();
    assert_eq!(content, "content 1 ".repeat(50_000).as_bytes());
    assert_eq!(anna.chat_file(chat, &sent).await.unwrap(), b"a photo for you");
    let folder = NewFolder { space: Audience::Private, parent: None, name: "New".into(), keep_out_of_photos: false };
    anna.create_folder(&folder).await.unwrap();
    running.stop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn the_owner_hears_what_a_restore_would_fail_on() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let disk = tempfile::tempdir().unwrap();
    let key = back_up(&emil, disk.path()).await;
    let copy = async || emil.backups().await.unwrap().key_copy.unwrap();
    assert_eq!(copy().await, KeyCopy::default());
    assert_eq!(emil.recovery_key().await.unwrap().places.len(), 1);
    let ending = |typed: &str| Secret::new(typed);
    let last = key.rsplit('-').next().unwrap().to_lowercase();
    assert_eq!(refusal(anna.check_recovery_key(ending(&last)).await.unwrap_err()), ProblemCode::NotAllowed);
    assert!(emil.check_recovery_key(ending(&last[1..])).await.is_err());
    assert!(emil.check_recovery_key(ending(&key[..4])).await.is_err());
    assert!(!copy().await.is_complete());
    emil.check_recovery_key(ending(&last)).await.unwrap();
    assert!(copy().await.is_complete());

    // Something is wrong with the hub's own files, so it doesn't even get to the disk.
    let (files, away) = (hub.folder.path().join("files/blobs"), hub.folder.path().join("files/away"));
    let _ = std::fs::rename(&files, &away);
    std::fs::write(&files, "").unwrap();
    let after_a_run = async || {
        emil.run_backups().await.unwrap();
        finished(&emil).await.backups[0].state.clone()
    };
    let state = after_a_run().await;
    let problem = state.problem.unwrap();
    assert!(problem.starts_with("The hub can't read its own files. "), "{problem}");
    std::fs::remove_file(&files).unwrap();
    let _ = std::fs::rename(&away, &files);
    assert_eq!(after_a_run().await.problem, None);
}

#[tokio::test(flavor = "multi_thread")]
async fn every_backup_is_restored_in_a_test() {
    let hub = TestHub::start().await;
    let (emil, _) = family(&hub).await;
    let (device, disk) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let photo = device.path().join("photo.jpg");
    std::fs::write(&photo, "the only one").unwrap();
    emil.upload(&photo, Audience::Home, None, |_| ()).await.unwrap();
    back_up(&emil, disk.path()).await;
    let tested = async |is_well: bool| {
        for _ in 0..1200 {
            let state = emil.backups().await.unwrap().backups[0].state.clone();
            if let Some(test) = state.tested.filter(|test| test.problem.is_none() == is_well) {
                return test;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("nobody tests the backup")
    };
    let first = tested(true).await;
    assert!(first.tables > 20 && first.rows > 20, "{first:?}");
    assert_eq!(first.files, 1);
    let left = std::fs::read_dir(hub.folder.path().join("backup")).unwrap().flatten();
    assert!(!left.into_iter().any(|entry| entry.path().is_dir()), "all that is private is gone again");

    // A week later, the disk has forgotten a bit.
    let _hub = hub
        .restart_after(|data| {
            let file = data.join("secrets/backups.json");
            let mut settings: serde_json::Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
            settings["targets"][0]["state"]["tested"]["at"] = "2026-01-01T00:00:00Z".into();
            std::fs::write(&file, settings.to_string()).unwrap();
            for snapshot in blobs(&disk.path().join("catalogue")) {
                let mut content = std::fs::read(&snapshot).unwrap();
                let middle = content.len() / 2;
                content[middle] ^= 1;
                std::fs::write(&snapshot, content).unwrap();
            }
        })
        .await;
    assert_eq!(tested(false).await.problem.unwrap(), "The latest backup is damaged");
    // The next run makes a new one, although nothing else has changed.
    emil.run_backups().await.unwrap();
    assert!(tested(true).await.made > first.made);
}

async fn moved(owner: &Session) -> BackupOverview {
    for _ in 0..300 {
        let overview = owner.backups().await.unwrap();
        if overview.home.moving.is_none() {
            return overview;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the files do not arrive");
}

#[tokio::test(flavor = "multi_thread")]
async fn all_files_move_to_another_disk_and_back() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let device = tempfile::tempdir().unwrap();
    let mut files = Vec::new();
    for n in 0..5 {
        let path = device.path().join(format!("{n}.txt"));
        std::fs::write(&path, format!("content {n} ").repeat(20_000)).unwrap();
        files.push(anna.upload(&path, Audience::Private, None, |_| ()).await.unwrap().id);
    }
    let home = emil.backups().await.unwrap().home;
    assert!(home.own && home.on_a_disk && home.moving.is_none());

    let disk = tempfile::tempdir().unwrap();
    let place = |path: &Path| Some(PlaceConfig::Folder(Folder { path: path.into() }));
    let to = |path: &Path| MoveFiles { name: "Large disk".into(), place: place(path) };
    assert_eq!(refusal(anna.move_files(&to(disk.path())).await.unwrap_err()), ProblemCode::NotAllowed);
    assert!(emil.move_files(&to(&hub.folder.path().join("files"))).await.is_err());
    assert!(emil.move_files(&MoveFiles { name: "Here".into(), place: None }).await.is_err());
    emil.move_files(&to(disk.path())).await.unwrap();
    // Nobody has to wait for it.
    assert_eq!(anna.content(files[4], 0..9).await.unwrap(), "content 4");
    let overview = moved(&emil).await;
    assert_eq!((overview.home.name.as_str(), overview.home.own, overview.home.problem), ("Large disk", false, None));
    let there = disk.path().join("Private Home Hub files");
    assert_eq!(blobs(&there.join("blobs")).len(), 5);
    assert_eq!(blobs(&hub.folder.path().join("files/blobs")).len(), 0);
    assert!(emil.add_backup(&NewBackup { name: "Copy".into(), place: place(&there).unwrap() }).await.is_err());

    // After a restart it is still there, and a disk that is not connected is not an empty one.
    let address = hub.running.address;
    let TestHub { config, running, folder } = hub;
    running.stop().await.unwrap();
    let away = disk.path().join("away");
    std::fs::rename(&there, &away).unwrap();
    let config = Config { listen: address, ..config };
    let running = Hub::start(&config).await.unwrap();
    assert!(finished(&emil).await.home.problem.is_some());
    assert!(anna.content(files[0], 0..9).await.is_err());
    let path = device.path().join("0.txt");
    assert!(anna.upload(&path, Audience::Home, None, |_| ()).await.is_err());
    assert!(!there.exists());
    std::fs::rename(&away, &there).unwrap();
    emil.run_backups().await.unwrap();
    let overview = finished(&emil).await;
    assert_eq!((overview.home.problem, overview.lost), (None, 0));
    assert_eq!(anna.content(files[0], 0..9).await.unwrap(), "content 0");

    emil.move_files(&MoveFiles { name: String::new(), place: None }).await.unwrap();
    assert!(moved(&emil).await.home.own);
    // The empty folder goes a moment after the last file.
    tokio::time::sleep(Duration::from_millis(300)).await;
    let left: Vec<_> = std::fs::read_dir(&there).into_iter().flatten().flatten().map(|it| it.path()).collect();
    assert!(!there.exists(), "{left:?} {:?}", blobs(&there));
    assert_eq!(anna.content(files[3], 0..9).await.unwrap(), "content 3");
    running.stop().await.unwrap();
    drop(folder);
}
