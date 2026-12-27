//! Albums that two homes share.

mod common;

use common::{
    friends::{Friends, friends, until, upload},
    refusal,
};
use hub_client::{
    Session, Topic,
    protocol::{
        Album, Audience, Destination, FileKind, NewAlbum, PreviewSize, ProblemCode, Talk,
        homes::{ALBUMS, Access},
    },
};

const PHOTO: &[u8] = include_bytes!("../../hub-media/tests/samples/placed.jpg");
const VIDEO: &[u8] = include_bytes!("../../hub-media/tests/samples/placed.mov");
const HEIC: &[u8] = include_bytes!("../../hub-media/tests/samples/phone.heic");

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
        upload(&emil, Audience::Home, "beach.jpg", PHOTO),
        upload(&emil, Audience::Home, "waves.mov", VIDEO),
        upload(&emil, Audience::Home, "secret.heic", HEIC),
    );
    assert!(photo.place.is_some() && video.place.is_some() && photo.moves);
    let album = emil.create_album(&NewAlbum { space: Audience::Home, name: "Summer".into() }).await.unwrap();
    for id in [photo.id, video.id] {
        emil.add_to_album(album.id, id).await.unwrap();
        until("a preview", || async { emil.file(id).await.unwrap().has_preview.then_some(()) }).await;
    }
    assert!(kari.albums().await.unwrap().is_empty());
    emil.add_comment(Topic::File(photo.id), "Only for us").await.unwrap();

    // Kari sees it as soon as Emil shares it, and what is in it.
    emil.share_with_home(ALBUMS, &album.id.to_string(), kari_home, Access::Read).await.unwrap();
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
    // The cover is the same in both homes.
    for (ours, theirs) in [(photo.id, beach.id), (video.id, waves.id)] {
        emil.choose_cover(album.id, ours).await.unwrap();
        sees(&kari, "the cover", |albums| albums[0].cover == Some(theirs)).await;
    }

    // But not where it was, and neither in any part of it.
    let whole = kari.content(waves.id, 0..waves.size).await.unwrap();
    assert_eq!(whole.len(), VIDEO.len());
    assert!(whole[..] != *VIDEO && !whole.windows(7).any(|bytes| bytes == b"59.9139"));
    assert_eq!(kari.content(waves.id, 1000..3000).await.unwrap(), whole.slice(1000..3000));
    let motion = kari.motion(beach.id).await.unwrap();
    assert_eq!(motion.len(), emil.motion(photo.id).await.unwrap().len());
    assert!(!motion.windows(7).any(|bytes| bytes == b"59.9139"));

    // What the family said before stays among them. From now on Kari hears it, and has a say too.
    let (ours, theirs) = (Topic::File(photo.id), Topic::File(beach.id));
    let nothing = Talk { homes: vec!["The Müllers".into()], ..Talk::default() };
    assert_eq!(kari.details(beach.id).await.unwrap().talk, nothing);
    anna.add_comment(ours, "Look at those waves").await.unwrap();
    let nice = kari.add_comment(theirs, "Nice").await.unwrap();
    kari.set_heart(theirs, true).await.unwrap();
    // She sees her own at once, wherever it is by now.
    let texts = |talk: &Talk| talk.comments.iter().map(|comment| comment.text.clone()).collect::<Vec<_>>();
    assert!(texts(&kari.details(beach.id).await.unwrap().talk).contains(&"Nice".into()));
    let talk = until("the whole talk", || async {
        let talk = kari.details(beach.id).await.unwrap().talk;
        (talk.comments.len() == 2 && talk.comments.iter().all(|comment| !comment.waits)).then_some(talk)
    })
    .await;
    assert_eq!((texts(&talk), talk.hearts.len()), (vec!["Look at those waves".into(), "Nice".into()], 1));
    assert_eq!(
        (talk.comments[0].author.name.as_str(), talk.comments[0].author.home.as_deref()),
        ("Anna", Some("The Müllers"))
    );
    assert_eq!(talk.comments.iter().map(|comment| comment.removable).collect::<Vec<_>>(), [false, true]);
    let talk = until("Kari's heart", || async {
        let talk = anna.details(photo.id).await.unwrap().talk;
        (talk.hearts.len() == 1).then_some(talk)
    })
    .await;
    assert_eq!(texts(&talk), ["Only for us", "Look at those waves", "Nice"]);
    let who = &talk.comments[2].author;
    assert_eq!((who.name.as_str(), who.home.as_deref(), &talk.hearts[0]), ("Kari", Some("Kari's place"), who));
    assert_eq!(talk.homes, ["Kari's place"]);
    // It is Emil's photo.
    emil.remove_comment(ours, nice.id).await.unwrap();
    until("one less", || async {
        (texts(&kari.details(beach.id).await.unwrap().talk) == ["Look at those waves"]).then_some(())
    })
    .await;

    // But she changes nothing about the photo itself.
    assert_eq!(refusal(kari.move_to_trash(beach.id).await.unwrap_err()), ProblemCode::NotAllowed);
    assert_eq!(refusal(kari.rename_album(there.id, "Mine").await.unwrap_err()), ProblemCode::NotFound);
    assert_eq!(refusal(kari.file(photo.id).await.unwrap_err()), ProblemCode::NotFound);
    // Or keep one for herself.
    let kept = kari.copy_file(beach.id, Destination { space: Audience::Private, parent: None }).await.unwrap();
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
    let gifts = anna.create_album(&NewAlbum { space: Audience::Private, name: "Gifts".into() }).await.unwrap();
    assert_eq!(
        refusal(emil.share_with_home(ALBUMS, &gifts.id.to_string(), kari_home, Access::Read).await.unwrap_err()),
        ProblemCode::NotFound
    );
    anna.share_with_home(ALBUMS, &gifts.id.to_string(), kari_home, Access::Read).await.unwrap();
    sees(&kari, "both", |albums| albums.len() == 2).await;
    assert_eq!(emil.homes().await.unwrap().homes[0].shares.len(), 1);
    assert_eq!(anna.homes().await.unwrap().homes[0].shares.len(), 2);

    // Deleted here, gone there.
    let gone = anna.delete_album(gifts.id).await.unwrap().unwrap().change;
    sees(&kari, "one album", |albums| albums.len() == 1).await;
    anna.undo_change(gone).await.unwrap();
    sees(&kari, "both again", |albums| albums.len() == 2).await;
    anna.redo_change(gone).await.unwrap();
    sees(&kari, "one album again", |albums| albums.len() == 1).await;
    // Anybody at home can take back what belongs to all.
    anna.unshare_with_home(ALBUMS, &album.id.to_string(), kari_home).await.unwrap();
    sees(&kari, "nothing", <[Album]>::is_empty).await;
    assert_eq!(refusal(kari.preview(beach.id, PreviewSize::Small).await.unwrap_err()), ProblemCode::NotFound);
    assert!(kari.file(kept.id).await.is_ok());

    // And all of it when the homes part.
    emil.share_with_home(ALBUMS, &album.id.to_string(), kari_home, Access::Read).await.unwrap();
    sees(&kari, "it again", |albums| albums.len() == 1).await;
    emil.end_home(kari_home).await.unwrap();
    sees(&kari, "nothing at all", <[Album]>::is_empty).await;
    tokio::join!(async { hub.running.stop().await.unwrap() }, other.stop());
}

/// Small copies of what somebody has looked at stay for a while, and go with the sharing.
#[tokio::test]
async fn photos_of_a_home_that_is_offline() {
    let Friends { hub, other, emil, kari, kari_home, .. } = friends().await;
    let photo = upload(&emil, Audience::Home, "beach.jpg", PHOTO).await;
    let album = emil.create_album(&NewAlbum { space: Audience::Home, name: "Summer".into() }).await.unwrap();
    emil.add_to_album(album.id, photo.id).await.unwrap();
    until("a preview", || async { emil.file(photo.id).await.unwrap().has_preview.then_some(()) }).await;
    emil.share_with_home(ALBUMS, &album.id.to_string(), kari_home, Access::Read).await.unwrap();
    let there = sees(&kari, "the album", |albums| albums.first().is_some_and(|album| album.count == 1)).await[0].id;
    let beach = until("the photo", || async {
        let files = kari.album(there, 0).await.unwrap();
        files.into_iter().find(|file| file.has_preview)
    })
    .await;
    let kept = || {
        let folder = other.folder().join("cache/from-other-homes/blobs");
        let folders = std::fs::read_dir(folder).into_iter().flatten().flatten();
        folders.flat_map(|folder| std::fs::read_dir(folder.path()).into_iter().flatten()).count()
    };
    let small = kari.preview(beach.id, PreviewSize::Small).await.unwrap();
    assert_eq!(kept(), 1);

    hub.running.stop().await.unwrap();
    assert_eq!(kari.preview(beach.id, PreviewSize::Small).await.unwrap(), small);
    // Nobody has looked at the others.
    assert!(kari.preview(beach.id, PreviewSize::Large).await.is_err());
    assert!(kari.content(beach.id, 0..10).await.is_err());

    kari.end_home(kari.homes().await.unwrap().homes[0].id).await.unwrap();
    sees(&kari, "nothing at all", <[Album]>::is_empty).await;
    assert_eq!(refusal(kari.preview(beach.id, PreviewSize::Small).await.unwrap_err()), ProblemCode::NotFound);
    until("no copies", || async { (kept() == 0).then_some(()) }).await;
    other.stop().await;
}
