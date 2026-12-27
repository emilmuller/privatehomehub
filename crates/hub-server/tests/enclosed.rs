//! What is in documents: found and looked at on its own, but never without its document.

mod common;

use std::{io::Cursor, path::Path, time::Duration};

use common::{TestHub, family, refusal};
use data_encoding::BASE64;
use hub_client::{
    Session,
    protocol::{
        Audience, Bytes, ChangeFile, Destination, File, FileKind, NewAlbum, NewUpload, PreviewSize, ProblemCode,
        Replaces, SameName, UploadState,
    },
};
use uuid::Uuid;

fn picture(seed: u8) -> Vec<u8> {
    let picture = image::RgbImage::from_fn(160, 120, |x, y| {
        image::Rgb([(x * u32::from(seed)) as u8, (y * 7 % 256) as u8, (x * y / 50) as u8])
    });
    let mut jpeg = Cursor::new(Vec::new());
    picture.write_to(&mut jpeg, image::ImageFormat::Jpeg).unwrap();
    jpeg.into_inner()
}

/// A web page somebody saved, with pictures and what is below each.
fn page(pictures: &[(u8, &str)]) -> Vec<u8> {
    let mut page = "<h1>Heating</h1><p>How to look after it.</p>".to_owned();
    for (seed, caption) in pictures {
        let content = BASE64.encode(&picture(*seed));
        page += &format!("<img src='data:image/jpeg;base64,{content}'><p>{caption}</p><p>And so on.</p>");
    }
    page.into_bytes()
}

async fn upload(session: &Session, folder: &Path, name: &str, content: &[u8]) -> File {
    let path = folder.join(name);
    std::fs::write(&path, content).unwrap();
    session.upload(&path, Audience::Private, None, |_| ()).await.unwrap()
}

/// What is in a document, once there are so many things and all can be shown.
async fn inside(session: &Session, document: Uuid, names: &[&str]) -> Vec<File> {
    let mut found = Vec::new();
    for _ in 0..200 {
        found = session.details(document).await.unwrap().inside;
        let is_ready = |file: &File| file.has_preview || !file.is_picture();
        if found.iter().map(File::title).eq(names.iter().copied()) && found.iter().all(is_ready) {
            return found;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("there is {found:?}");
}

async fn ids(session: &Session, text: &str) -> Vec<Uuid> {
    let mut ids: Vec<Uuid> =
        session.search(None, text, None).await.unwrap().files.into_iter().map(|file| file.id).collect();
    ids.sort();
    ids
}

fn to(space: Audience) -> Destination {
    Destination { space, parent: None }
}

#[tokio::test]
async fn pictures_go_where_their_document_goes() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let device = tempfile::tempdir().unwrap();
    let pipes = "Figure 1: The pipes of the boiler";
    let content = page(&[(3, pipes), (5, "")]);
    let manual = upload(&anna, device.path(), "Manual.html", &content).await;
    let [first, second] = &inside(&anna, manual.id, &[pipes, "Picture 2.jpg"]).await[..] else { unreachable!() };
    let within = first.within.clone().unwrap();
    assert_eq!((first.kind, first.parent, first.space), (FileKind::Enclosed, Some(manual.id), Audience::Private));
    assert_eq!((within.document, within.file, within.folder), (manual.id, manual.id, None));
    assert_eq!(within.written(), "Manual.html · Heating");
    assert_eq!((first.width, first.height), (Some(160), Some(120)));
    assert_eq!(anna.content(first.id, 0..u64::MAX).await.unwrap(), picture(3)[..]);
    assert!(!anna.preview(first.id, PreviewSize::Large).await.unwrap().is_empty());

    // It is found by its caption, and the document is too, but only by whoever may see it.
    let mut both = vec![manual.id, first.id];
    both.sort();
    assert_eq!(ids(&anna, "boiler pipes").await, both);
    assert_eq!(ids(&anna, "manual pipes").await, both);
    assert_eq!(ids(&anna, "manual").await, [manual.id]);
    assert!(ids(&anna, "picture").await.is_empty());
    assert!(ids(&emil, "boiler pipes").await.is_empty());
    assert_eq!(refusal(emil.file(first.id).await.unwrap_err()), ProblemCode::NotFound);
    // It is no photo and no file of its own.
    assert!(anna.search(None, "boiler pipes", Some(true)).await.unwrap().files.is_empty());
    assert!(anna.wall().await.unwrap().is_empty());
    assert_eq!(anna.recent().await.unwrap().len(), 1);
    assert_eq!(anna.files(Audience::Private, None, 0).await.unwrap().len(), 1);
    assert_eq!(anna.tree(None).await.unwrap().items.len(), 1);

    // Nothing happens to it alone.
    let rename = ChangeFile { name: Some("Pipes.jpg".into()), ..Default::default() };
    assert_eq!(refusal(anna.change_file(first.id, &rename).await.unwrap_err()), ProblemCode::BadRequest);
    assert_eq!(refusal(anna.move_to_trash(first.id).await.unwrap_err()), ProblemCode::BadRequest);
    let album = NewAlbum { name: "House".into(), space: Audience::Private };
    let album = anna.create_album(&album).await.unwrap();
    assert_eq!(refusal(anna.add_to_album(album.id, first.id).await.unwrap_err()), ProblemCode::BadRequest);

    let share = ChangeFile { move_to: Some(to(Audience::Home)), ..Default::default() };
    anna.change_file(manual.id, &share).await.unwrap();
    assert_eq!(ids(&emil, "boiler pipes").await, both);
    assert_eq!(emil.content(first.id, 0..u64::MAX).await.unwrap(), picture(3)[..]);
    // Their previews are made once more, for everyone who can see them now.
    inside(&emil, manual.id, &[pipes, "Picture 2.jpg"]).await;

    // A copy of the document has pictures of its own, and a copy of a picture is a photo.
    let copy = emil.copy_file(manual.id, to(Audience::Private)).await.unwrap();
    let theirs = inside(&emil, copy.id, &[pipes, "Picture 2.jpg"]).await;
    assert!(theirs[0].id != first.id && theirs[0].within.as_ref().unwrap().document == copy.id);
    let photo = emil.copy_file(second.id, to(Audience::Home)).await.unwrap();
    assert_eq!((photo.kind, photo.name.as_str()), (FileKind::Photo, "Manual, picture 2.jpg"));
    assert_eq!((photo.within, photo.has_preview), (None, true));
    assert_eq!(anna.wall().await.unwrap().len(), 1);

    // What is still in the document stays the same thing.
    let changed = page(&[(7, "A new one"), (3, "Figure 2: The same pipes")]);
    let new = NewUpload {
        space: Audience::Home,
        parent: None,
        name: manual.name.clone(),
        mime: manual.mime.clone(),
        size: changed.len() as u64,
        content: Bytes(blake3::hash(&changed).as_bytes().to_vec()),
        modified_at: None,
        replaces: Some(Replaces { file: manual.id, content: Bytes(blake3::hash(&content).as_bytes().to_vec()) }),
        history: None,
        unsorted: false,
        same_name: SameName::Both,
    };
    let UploadState::Send { upload, .. } = anna.begin_upload(&new).await.unwrap() else { panic!("it is new") };
    let path = device.path().join("changed.html");
    std::fs::write(&path, &changed).unwrap();
    let mut file = tokio::fs::File::open(&path).await.unwrap();
    anna.continue_upload(&mut file, upload, 0, |_| ()).await.unwrap();
    let now = inside(&emil, manual.id, &["Picture 1.jpg", "Figure 2: The same pipes"]).await;
    assert_eq!(now[1].id, first.id);
    assert_eq!(refusal(anna.file(second.id).await.unwrap_err()), ProblemCode::NotFound);

    // The version before is in the trash, without anything.
    anna.move_to_trash(manual.id).await.unwrap();
    assert!(ids(&anna, "pipes").await.is_empty());
    assert!(anna.trash().await.unwrap().iter().all(|file| file.kind == FileKind::File));
    anna.bring_back(manual.id).await.unwrap();
    assert_eq!(ids(&anna, "same pipes").await, both);
    anna.move_to_trash(manual.id).await.unwrap();
    anna.erase(manual.id).await.unwrap();
    assert_eq!(refusal(anna.file(first.id).await.unwrap_err()), ProblemCode::NotFound);
    assert_eq!(theirs[0].id, emil.file(theirs[0].id).await.unwrap().id);
    hub.running.stop().await.unwrap();
}

#[tokio::test]
async fn documents_in_documents() {
    let hub = TestHub::start().await;
    let (_, anna) = family(&hub).await;
    let device = tempfile::tempdir().unwrap();
    let attached = BASE64.encode(&page(&[(3, "Figure 1: The roof")]));
    let mail = format!(
        "From: Post <post@builder.example>\r\nSubject: The roof\r\nContent-Type: multipart/mixed; boundary=b\r\n\r\n\
         --b\r\nContent-Type: text/plain\r\n\r\nSee what is attached.\r\n--b\r\nContent-Type: text/html\r\n\
         Content-Disposition: attachment; filename=\"Offer.html\"\r\nContent-Transfer-Encoding: base64\r\n\r\n\
         {attached}\r\n--b--\r\n"
    );
    let mail = upload(&anna, device.path(), "The roof.eml", mail.as_bytes()).await;
    let offer = &inside(&anna, mail.id, &["Offer.html"]).await[0];
    let roof = &inside(&anna, offer.id, &["Figure 1: The roof"]).await[0];
    let within = roof.within.as_ref().unwrap();
    assert_eq!((within.document, within.file, within.name.as_str()), (offer.id, mail.id, "Offer.html"));

    // The words of the attachment are its own.
    for _ in 0..100 {
        if ids(&anna, "look after").await == [offer.id] {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(ids(&anna, "look after").await, [offer.id]);
    assert_eq!(ids(&anna, "attached").await, [mail.id]);
    // Outside of the mail it is a file like any other, with what is in it.
    let kept = anna.copy_file(offer.id, to(Audience::Home)).await.unwrap();
    assert_eq!((kept.kind, kept.name.as_str(), &kept.within), (FileKind::File, "Offer.html", &None));
    inside(&anna, kept.id, &["Figure 1: The roof"]).await;
    hub.running.stop().await.unwrap();
}
