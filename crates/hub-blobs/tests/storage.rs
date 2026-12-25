use std::{collections::HashSet, path::Path};

use bytes::Bytes;
use futures::{StreamExt, TryStreamExt};
use hub_blobs::*;
use hub_pretend_storage::Storage;

const DAY: u64 = 86_400;

fn bytes(seed: u8, len: usize) -> Vec<u8> {
    let mut out = vec![0; len];
    blake3::Hasher::new().update(&[seed]).finalize_xof().fill(&mut out);
    out
}

fn stream(data: &[u8]) -> ByteStream {
    let pieces: Vec<_> = data.chunks(50_000).map(|c| Ok(Bytes::copy_from_slice(c))).collect();
    futures::stream::iter(pieces).boxed()
}

async fn collect(stream: ByteStream) -> Result<Vec<u8>> {
    stream.map_ok(|b| b.to_vec()).try_concat().await
}

fn folder(path: &Path) -> PlaceConfig {
    PlaceConfig::Folder(Folder { path: path.into() })
}

async fn store(dir: &Path, name: &str) -> Store {
    Store::open(&folder(&dir.join(name)), dir.join("scratch")).await.unwrap()
}

/// Overwrites a byte the way a failing disk would.
fn damage(dir: &Path, id: &BlobId) {
    let name = id.to_string();
    let path = dir.join("blobs").join(&name[..2]).join(&name);
    let mut content = std::fs::read(&path).unwrap();
    let middle = content.len() / 2;
    content[middle] ^= 1;
    std::fs::write(path, content).unwrap();
}

#[tokio::test]
async fn an_upload_survives_interruptions() {
    let dir = tempfile::tempdir().unwrap();
    let main = store(dir.path(), "main").await;
    let key = Key::generate().unwrap();
    let data = bytes(1, 900_000);

    let upload = main.begin_upload().await.unwrap();
    let broken = stream(&data[..300_000]).chain(futures::stream::iter([Err(Error::Unsealable)]));
    assert!(main.append(&upload, 0, broken).await.is_err());

    // A new process continues where the last one stopped.
    let main = store(dir.path(), "main").await;
    let have = main.upload_len(&upload).await.unwrap();
    assert_eq!(have, 300_000);
    let wrong = main.append(&upload, 0, stream(&data)).await;
    assert!(matches!(wrong, Err(Error::WrongOffset { have: 300_000, offset: 0 })));
    main.append(&upload, have, stream(&data[300_000..])).await.unwrap();

    let wrong = main.finish_upload(&upload, &key, Some(BlobId::of(b"something else"))).await;
    assert!(matches!(wrong, Err(Error::Mismatch { .. })));
    let stored = main.finish_upload(&upload, &key, Some(BlobId::of(&data))).await.unwrap();
    assert_eq!(stored.content, BlobId::of(&data));
    assert_eq!(stored.len, 900_000);
    assert_eq!(collect(main.read(&stored.id, &key, 0..u64::MAX).await.unwrap()).await.unwrap(), data);
    assert_eq!(
        collect(main.read(&stored.id, &key, 500_000..500_010).await.unwrap()).await.unwrap(),
        data[500_000..500_010]
    );

    assert!(matches!(main.upload_len(&upload).await, Err(Error::NoSuchUpload(_))));
    assert!(matches!(main.upload_len("../../etc/passwd").await, Err(Error::NoSuchUpload(_))));
    // Neither failed attempts nor finished uploads leave anything behind.
    assert_eq!(std::fs::read_dir(dir.path().join("scratch")).unwrap().count(), 0);
    assert_eq!(std::fs::read_dir(dir.path().join("main/.partial")).unwrap().count(), 0);
}

#[tokio::test]
async fn private_files_stay_private() {
    let dir = tempfile::tempdir().unwrap();
    let main = store(dir.path(), "main").await;
    let (hers, his) = (Key::generate().unwrap(), Key::generate().unwrap());
    let letter = b"Dear diary, nobody else may read this.".repeat(100);

    let a = main.put(&hers, stream(&letter)).await.unwrap();
    let b = main.put(&his, stream(&letter)).await.unwrap();
    // Nothing about the stored file shows that both have the same letter.
    assert_ne!(a.id, b.id);
    assert!(main.read(&a.id, &his, 0..u64::MAX).await.is_err());
    let name = a.id.to_string();
    let raw = std::fs::read(dir.path().join("main/blobs").join(&name[..2]).join(name)).unwrap();
    assert!(!raw.windows(10).any(|w| w == b"Dear diary"));
}

#[tokio::test]
async fn a_second_disk_repairs_the_first() {
    let dir = tempfile::tempdir().unwrap();
    let (main, second) = (store(dir.path(), "main").await, store(dir.path(), "second").await);
    let key = Key::generate().unwrap();
    let data = bytes(2, 700_000);
    let id = main.put(&key, stream(&data)).await.unwrap().id;

    assert!(second.copy_from(&main, &id).await.unwrap());
    assert!(!second.copy_from(&main, &id).await.unwrap());
    assert_eq!(second.list().await.unwrap().len(), 1);

    damage(&dir.path().join("main"), &id);
    assert_eq!(main.check(&id).await.unwrap(), Health::Damaged);
    // Damage must not spread.
    let third = store(dir.path(), "third").await;
    assert!(third.copy_from(&main, &id).await.is_err());
    assert_eq!(third.check(&id).await.unwrap(), Health::Missing);

    main.repair_from(&second, &id).await.unwrap();
    assert_eq!(main.check(&id).await.unwrap(), Health::Good);
    assert_eq!(collect(main.read(&id, &key, 0..u64::MAX).await.unwrap()).await.unwrap(), data);
}

/// The whole life of an archive, on any kind of place.
async fn archive_story(place: &PlaceConfig, dir: &Path) {
    let main = store(dir, "main").await;
    let (household, private) = (Key::generate().unwrap(), Key::generate().unwrap());
    let options = Options { pack_size: 1_000_000, ..Default::default() };
    let mut archive = Archive::open(place, household.clone(), options.clone()).await.unwrap();

    // Ten photos on ten days, one of them private.
    let mut photos = Vec::new();
    for i in 0..10u8 {
        let data = bytes(i, 300_000 + i as usize);
        let key = if i == 4 { &private } else { &household };
        let id = main.put(key, stream(&data)).await.unwrap().id;
        photos.push((Candidate { id, added: u64::from(i) * DAY }, data));
    }
    let candidates: Vec<_> = photos.iter().map(|(c, _)| *c).collect();
    damage(&dir.join("main"), &candidates[1].id);

    let nothing = archive.run(&main, &candidates, 10 * DAY, || false).await.unwrap();
    assert_eq!((nothing.files, nothing.waiting, nothing.is_cut_short), (0, 10, true));
    // On day 10, the photos of days 9 and later still wait at home.
    let report = archive.run(&main, &candidates, 10 * DAY, || true).await.unwrap();
    assert_eq!(report.skipped, [candidates[1].id]);
    assert_eq!((report.files, report.packs, report.waiting), (7, 2, 2));
    let again = archive.run(&main, &candidates, 10 * DAY, || true).await.unwrap();
    assert_eq!(again.files, 0);

    let names = dir.join("names");
    std::fs::write(&names, b"names and albums").unwrap();
    Catalogue::open(place, household.clone()).await.unwrap().put("2027-01-01", &names).await.unwrap();

    // The house burns down. All that is left is the recovery sheet and the archive.
    let sheet = household.reveal().parse::<Key>().unwrap();
    assert!(matches!(Archive::open(place, private.clone(), options.clone()).await, Err(Error::WrongKey)));
    let mut archive = Archive::open(place, sheet.clone(), options).await.unwrap();
    let catalogue = Catalogue::open(place, sheet).await.unwrap();
    assert_eq!(catalogue.names().await.unwrap(), ["2027-01-01"]);
    catalogue.get("2027-01-01", &names).await.unwrap();
    assert_eq!(std::fs::read(&names).unwrap(), b"names and albums");
    let wrong = Catalogue::open(place, private.clone()).await.unwrap().get("2027-01-01", &names).await;
    assert!(matches!(wrong, Err(Error::WrongKey)));

    let new = store(dir, "new home").await;
    let one = archive.plan_restore([candidates[4].id, candidates[9].id]);
    assert_eq!((one.packs(), one.files(), one.missing.len()), (1, 1, 1));
    assert!(one.download_bytes < one.thaw_bytes);
    let all = archive.plan_restore(archive.everything().collect::<Vec<_>>());
    if all.frozen {
        assert!(matches!(archive.restore(&all, &new).await, Err(Error::Frozen(2))));
        archive.thaw(&all, 7, Speed::Cheap).await.unwrap();
        while archive.still_frozen(&all).await.unwrap() > 0 {
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        }
    }
    assert_eq!(archive.restore(&all, &new).await.unwrap(), 7);
    assert_eq!(archive.restore(&all, &new).await.unwrap(), 0);
    for (i, (c, data)) in photos.iter().enumerate().filter(|(i, _)| ![1, 8, 9].contains(i)) {
        let key = if i == 4 { &private } else { &household };
        assert_eq!(&collect(new.read(&c.id, key, 0..u64::MAX).await.unwrap()).await.unwrap(), data);
    }

    // Later, most photos are deleted. Nothing is removed while it is still charged for.
    let live = HashSet::from([candidates[0].id, candidates[5].id]);
    let soon = archive.tidy(&new, |id| live.contains(id), 100 * DAY).await.unwrap();
    assert_eq!(soon.packs, 0);
    let later = archive.tidy(&new, |id| live.contains(id), 300 * DAY).await.unwrap();
    assert_eq!(later.packs, 2);
    assert!(later.bytes_freed > 1_000_000);
    assert!(live.iter().all(|id| archive.contains(id)));
    assert!(!archive.contains(&candidates[2].id));
    let left = archive.plan_restore(live);
    assert_eq!((left.packs(), left.files()), (1, 2));
}

#[tokio::test]
async fn archive_in_a_folder() {
    let dir = tempfile::tempdir().unwrap();
    archive_story(&folder(&dir.path().join("archive")), dir.path()).await;
}

#[tokio::test]
async fn archive_in_deep_archive() {
    let dir = tempfile::tempdir().unwrap();
    let service = Storage::start().await.unwrap();
    archive_story(&service.s3("deep archive", Some("DEEP_ARCHIVE")), dir.path()).await;
    assert_eq!(service.readable(&["names and albums", "password"]), [""; 0]);
}

#[tokio::test]
async fn main_storage_on_s3() {
    let service = Storage::start().await.unwrap();
    let frozen = service.s3("main", Some("DEEP_ARCHIVE"));
    assert!(matches!(Store::open(&frozen, "scratch").await, Err(Error::TooSlow)));
    main_storage_story(&service.s3("main", None)).await;
    assert_eq!(service.readable(&["password"]), [""; 0]);
}

#[tokio::test]
async fn main_storage_on_web_dav() {
    let service = Storage::start().await.unwrap();
    main_storage_story(&service.web_dav("main folder")).await;
    let dir = tempfile::tempdir().unwrap();
    moving_story(&service.web_dav("moving"), dir.path()).await;
    let dir = tempfile::tempdir().unwrap();
    archive_story(&service.web_dav("archive"), dir.path()).await;
    assert!(!service.files().keys().any(|name| name.contains(".partial")));
    assert_eq!(service.readable(&["password"]), [""; 0]);
}

async fn main_storage_story(place: &PlaceConfig) {
    let dir = tempfile::tempdir().unwrap();
    let cloud = Store::open(place, dir.path().join("scratch")).await.unwrap();
    let home = store(dir.path(), "home").await;
    let key = Key::generate().unwrap();
    // Large enough to be sent in several pieces.
    let data = bytes(3, 40_000_000);

    let id = home.put(&key, stream(&data)).await.unwrap().id;
    assert!(cloud.copy_from(&home, &id).await.unwrap());
    assert_eq!(cloud.check(&id).await.unwrap(), Health::Good);
    let middle = cloud.read(&id, &key, 30_000_000..30_100_000).await.unwrap();
    assert_eq!(collect(middle).await.unwrap(), data[30_000_000..30_100_000]);

    // What is damaged at home does not get there, however large it is.
    for len in [200_000, 40_000_000] {
        let id = home.put(&key, stream(&bytes(4, len))).await.unwrap().id;
        damage(&dir.path().join("home"), &id);
        assert!(matches!(cloud.copy_from(&home, &id).await, Err(Error::Mismatch { .. })));
        assert!(!cloud.contains(&id).await.unwrap());
    }

    let direct = cloud.put(&key, stream(&data[..1000])).await.unwrap();
    assert_eq!(collect(cloud.read(&direct.id, &key, 0..u64::MAX).await.unwrap()).await.unwrap(), data[..1000]);
    assert_eq!(cloud.list().await.unwrap().len(), 2);
    cloud.delete(&direct.id).await.unwrap();
    assert!(!cloud.contains(&direct.id).await.unwrap());
    assert_eq!(std::fs::read_dir(dir.path().join("scratch")).unwrap().count(), 0);
}

/// Moves a store with everything in it while others go on using it.
async fn moving_story(new: &PlaceConfig, dir: &Path) {
    let old = folder(&dir.join("old"));
    std::fs::create_dir(dir.join("old")).unwrap();
    let open = async |config: &PlaceConfig, leaving: Option<&PlaceConfig>| {
        Store::open_main(config, leaving, dir.join("scratch"), dir.join("cache")).await.unwrap()
    };
    let main = open(&old, None).await;
    let key = Key::generate().unwrap();
    let photos: Vec<_> = (0..12).map(|n| bytes(n, 200_000 + usize::from(n) * 1000)).collect();
    let mut ids = Vec::new();
    for photo in &photos {
        ids.push(main.put(&key, stream(photo)).await.unwrap().id);
    }
    damage(&dir.join("old"), &ids[3]);

    // An upload that is slow enough to begin before the move and to end during it.
    let late = bytes(50, 300_000);
    let (sender, receiver) = tokio::sync::oneshot::channel();
    let slow = {
        let (main, key, late) = (main.clone(), key.clone(), late.clone());
        tokio::spawn(async move {
            let rest = futures::stream::once(async move {
                receiver.await.unwrap();
                Ok(Bytes::copy_from_slice(&late[100_000..]))
            });
            let first = Bytes::copy_from_slice(&bytes(50, 300_000)[..100_000]);
            main.put(&key, futures::stream::iter([Ok(first)]).chain(rest).boxed()).await.unwrap().id
        })
    };
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;

    main.move_to(new).await.unwrap();
    assert_eq!(collect(main.read(&ids[0], &key, 0..u64::MAX).await.unwrap()).await.unwrap(), photos[0]);
    let early = main.put(&key, stream(&bytes(60, 5000))).await.unwrap().id;
    main.delete(&ids[1]).await.unwrap();
    assert_eq!(main.list().await.unwrap().len(), 12);

    let carrying = {
        let main = main.clone();
        tokio::spawn(async move { main.carry_over(|_| ()).await })
    };
    sender.send(()).unwrap();
    let late_id = slow.await.unwrap();
    assert_eq!(carrying.await.unwrap().unwrap(), 1);

    // Only the damaged one is left behind.
    assert_eq!(open(&old, None).await.list().await.unwrap().iter().map(|it| it.0).collect::<Vec<_>>(), [ids[3]]);
    let main = open(new, None).await;
    assert_eq!(main.list().await.unwrap().len(), 12);
    assert!(!main.contains(&ids[1]).await.unwrap() && !main.contains(&ids[3]).await.unwrap());
    for (id, content) in [(ids[0], &photos[0]), (ids[11], &photos[11]), (early, &bytes(60, 5000)), (late_id, &late)] {
        assert_eq!(&collect(main.read(&id, &key, 0..u64::MAX).await.unwrap()).await.unwrap(), content);
        assert_eq!(main.check(&id).await.unwrap(), Health::Good);
    }

    // It can turn around before everything has arrived, also after a restart.
    main.move_to(&old).await.unwrap();
    let main = open(new, Some(&old)).await;
    assert_eq!(main.carry_over(|_| ()).await.unwrap(), 1);
    assert_eq!(main.list().await.unwrap().len(), 12);

    main.tidy_cache(400_000).await.unwrap();
    assert!(collect(main.read(&ids[0], &key, 0..u64::MAX).await.unwrap()).await.is_ok());
}

#[tokio::test]
async fn moving_to_another_disk() {
    let dir = tempfile::tempdir().unwrap();
    moving_story(&folder(&dir.path().join("new")), dir.path()).await;
}

#[tokio::test]
async fn moving_to_s3() {
    let dir = tempfile::tempdir().unwrap();
    let service = Storage::start().await.unwrap();
    moving_story(&service.s3("moving", None), dir.path()).await;
}
