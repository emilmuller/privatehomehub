//! Albums that two homes share.

mod common;

use std::time::Duration;

use common::{TestHub, family, form, refusal};
use hub_client::{
    Hub as FoundHub, Session,
    protocol::{Album, Destination, File, FileKind, NewAlbum, PreviewSize, ProblemCode, Space, homes::HomeState},
};
use uuid::Uuid;

const PHOTO: &[u8] = include_bytes!("../../hub-media/tests/samples/placed.jpg");
const VIDEO: &[u8] = include_bytes!("../../hub-media/tests/samples/placed.mov");
const HEIC: &[u8] = include_bytes!("../../hub-media/tests/samples/phone.heic");

async fn until<T, F: Future<Output = Option<T>>>(what: &str, look: impl Fn() -> F) -> T {
    for _ in 0..400 {
        if let Some(found) = look().await {
            return found;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("never saw {what}")
}

/// Two families whose homes know each other, and the id that each has for the other.
struct Friends {
    hub: TestHub,
    other: TestHub,
    emil: Session,
    anna: Session,
    kari: Session,
    kari_home: Uuid,
    our_home: Uuid,
}

async fn is_here(session: &Session) -> Uuid {
    until("the other home", || async {
        let homes = session.homes().await.unwrap().homes;
        homes.into_iter().find(|home| home.state == HomeState::Here).map(|home| home.id)
    })
    .await
}

async fn friends() -> Friends {
    let (hub, other) = tokio::join!(TestHub::start(), TestHub::start());
    let (emil, anna) = family(&hub).await;
    let link = other.setup_link();
    let form = hub_client::SignUp { hub_name: Some("Kari's place".into()), ..form("kari", "Kari", "horse correct") };
    let kari = FoundHub::from_link(&link).await.unwrap().sign_up(&link, form).await.unwrap();
    let invitation = emil.invite_home(vec![]).await.unwrap();
    kari.connect_home(invitation.link, vec![]).await.unwrap();
    let (kari_home, our_home) = tokio::join!(is_here(&emil), is_here(&kari));
    Friends { hub, other, emil, anna, kari, kari_home, our_home }
}

async fn upload(session: &Session, space: Space, name: &str, content: &[u8]) -> File {
    let device = tempfile::tempdir().unwrap();
    let path = device.path().join(name);
    std::fs::write(&path, content).unwrap();
    session.upload(&path, space, None, |_| {}).await.unwrap()
}

/// The albums from elsewhere, once they are as they should be.
async fn sees(session: &Session, what: &str, right: impl Fn(&[Album]) -> bool) -> Vec<Album> {
    until(what, || async {
        let albums: Vec<Album> =
            session.albums().await.unwrap().into_iter().filter(|album| album.home.is_some()).collect();
        right(&albums).then_some(albums)
    })
    .await
}

#[tokio::test]
async fn an_album_for_friends() {
    let Friends { hub, other, emil, anna, kari, kari_home, our_home } = friends().await;
    let (photo, video, secret) = tokio::join!(
        upload(&emil, Space::Household, "beach.jpg", PHOTO),
        upload(&emil, Space::Household, "waves.mov", VIDEO),
        upload(&emil, Space::Household, "secret.heic", HEIC),
    );
    assert!(photo.place.is_some() && video.place.is_some() && photo.moves);
    let album = emil.create_album(&NewAlbum { space: Space::Household, name: "Summer".into() }).await.unwrap();
    for id in [photo.id, video.id] {
        emil.add_to_album(album.id, id).await.unwrap();
        until("a preview", || async { emil.file(id).await.unwrap().has_preview.then_some(()) }).await;
    }
    assert!(kari.albums().await.unwrap().is_empty());

    // Kari sees it as soon as Emil shares it, and what is in it.
    emil.share_album(album.id, kari_home, true).await.unwrap();
    let theirs = sees(&kari, "the album", |albums| albums.first().is_some_and(|album| album.count == 2)).await;
    let there = &theirs[0];
    assert_eq!((there.name.as_str(), there.home.as_ref().unwrap().id), ("Summer", our_home));
    assert_eq!(there.home.as_ref().unwrap().name, "The Müllers");
    assert_ne!(there.id, album.id);
    let files = until("previews", || async {
        let files = kari.album(there.id, 0).await.unwrap();
        files.iter().all(|file| file.has_preview).then_some(files)
    })
    .await;
    assert!(files.iter().any(|file| Some(file.id) == there.cover));
    let find = |kind| files.iter().find(|file| file.kind == kind).unwrap();
    let (beach, waves) = (find(FileKind::Photo), find(FileKind::Video));
    assert_eq!((beach.name.as_str(), beach.size, beach.moves), ("beach.jpg", PHOTO.len() as u64, true));
    assert_eq!((beach.place, beach.location.as_str(), waves.place), (None, "", None));
    assert_eq!(
        kari.preview(beach.id, PreviewSize::Small).await.unwrap(),
        emil.preview(photo.id, PreviewSize::Small).await.unwrap()
    );

    // But not where it was, and neither in any part of it.
    let whole = kari.content(waves.id, 0..waves.size).await.unwrap();
    assert_eq!(whole.len(), VIDEO.len());
    assert!(whole[..] != *VIDEO && !whole.windows(7).any(|bytes| bytes == b"59.9139"));
    assert_eq!(kari.content(waves.id, 1000..3000).await.unwrap(), whole.slice(1000..3000));
    let motion = kari.motion(beach.id).await.unwrap();
    assert_eq!(motion.len(), emil.motion(photo.id).await.unwrap().len());
    assert!(!motion.windows(7).any(|bytes| bytes == b"59.9139"));

    // She can look and nothing else.
    assert_eq!(refusal(kari.add_comment(beach.id, "Nice").await.unwrap_err()), ProblemCode::NotFound);
    assert_eq!(refusal(kari.move_to_trash(beach.id).await.unwrap_err()), ProblemCode::NotFound);
    assert_eq!(refusal(kari.rename_album(there.id, "Mine").await.unwrap_err()), ProblemCode::NotFound);
    assert_eq!(refusal(kari.file(photo.id).await.unwrap_err()), ProblemCode::NotFound);
    assert!(kari.details(beach.id).await.unwrap().comments.is_empty());
    // Or keep one for herself.
    let kept = kari.copy_file(beach.id, Destination { space: Space::Private, parent: None }).await.unwrap();
    assert_eq!((kept.home, kept.place, kept.size, kept.moves), (None, None, PHOTO.len() as u64, true));

    // It follows what happens to the album.
    emil.add_to_album(album.id, secret.id).await.unwrap();
    emil.rename_album(album.id, "Summer in Oslo").await.unwrap();
    let is_new = |albums: &[Album]| albums.first().is_some_and(|it| it.count == 3 && it.name == "Summer in Oslo");
    sees(&kari, "the third photo", is_new).await;
    let label = emil.homes().await.unwrap().homes[0].shares[0].label.clone();
    assert_eq!(label, "Summer in Oslo");
    emil.remove_from_album(album.id, secret.id).await.unwrap();
    emil.move_to_trash(video.id).await.unwrap();
    sees(&kari, "one photo", |albums| albums.first().is_some_and(|album| album.count == 1)).await;
    assert_eq!(refusal(kari.content(waves.id, 0..10).await.unwrap_err()), ProblemCode::NotFound);

    // What Anna shares alone, Emil does not hear of. Nobody shares what they do not see.
    let gifts = anna.create_album(&NewAlbum { space: Space::Private, name: "Gifts".into() }).await.unwrap();
    assert_eq!(refusal(emil.share_album(gifts.id, kari_home, true).await.unwrap_err()), ProblemCode::NotFound);
    anna.share_album(gifts.id, kari_home, true).await.unwrap();
    sees(&kari, "both", |albums| albums.len() == 2).await;
    assert_eq!(emil.homes().await.unwrap().homes[0].shares.len(), 1);
    assert_eq!(anna.homes().await.unwrap().homes[0].shares.len(), 2);

    // Deleted here, gone there.
    anna.delete_album(gifts.id).await.unwrap();
    sees(&kari, "one album", |albums| albums.len() == 1).await;
    // Anybody at home can take back what belongs to all.
    anna.share_album(album.id, kari_home, false).await.unwrap();
    sees(&kari, "nothing", <[Album]>::is_empty).await;
    assert_eq!(refusal(kari.preview(beach.id, PreviewSize::Small).await.unwrap_err()), ProblemCode::NotFound);
    assert!(kari.file(kept.id).await.is_ok());

    // And all of it when the homes part.
    emil.share_album(album.id, kari_home, true).await.unwrap();
    sees(&kari, "it again", |albums| albums.len() == 1).await;
    emil.end_home(kari_home).await.unwrap();
    sees(&kari, "nothing at all", <[Album]>::is_empty).await;
    tokio::join!(async { hub.running.stop().await.unwrap() }, async { other.running.stop().await.unwrap() });
}
