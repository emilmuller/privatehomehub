use std::{ops::Range, path::Path, time::Duration};

use bytes::Bytes;
use futures::{Stream, TryStreamExt};
use hub_protocol::{
    Album, Audience, ChangeFile, ContactInPhotos, Deed, Destination, Edit, Face, File, FileDetails, FolderPlace, Found,
    HomePhotos, InPhotos, KeepPhoto, KeepsOrder, Location, NewAlbum, NewFolder, NewTag, NewUpload, PhotoFacts,
    PhotoSort, Photos, PhotosApart, PreviewSize, Rename, Replaces, Seen, Tag, Tree, UploadState, WallPhoto,
    background::Background,
};
use jiff::{Timestamp, ZonedDateTime};
use reqwest::{Method, header::RANGE};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use uuid::Uuid;

use crate::{Error, Session, hub::read};

/// Large files travel in pieces, so that a lost connection costs little.
const PIECE: u64 = 8 << 20;
const RETRIES: u32 = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    pub sent: u64,
    pub total: u64,
}

impl Session {
    /// What is in a folder. At the top, photos and videos are left out, because [`wall`](Self::wall) has them. Ask again with `after` set to the number of files so far until nothing more comes.
    pub async fn files(&self, space: Audience, parent: Option<Uuid>, after: usize) -> Result<Vec<File>, Error> {
        let parent = parent.map(|id| format!("&parent={id}")).unwrap_or_default();
        self.get(&format!("/files?space={space}{parent}&after={after}")).await
    }

    pub async fn file(&self, id: Uuid) -> Result<File, Error> {
        self.get(&format!("/files/{id}")).await
    }

    /// Photos and videos of the household and this user, newest first. `before` is the last one of the previous page.
    pub async fn photos(&self, space: Option<Audience>, before: Option<&File>) -> Result<Vec<File>, Error> {
        let mut path = "/photos?".to_owned();
        if let Some(space) = space {
            path += &format!("space={space}&");
        }
        if let Some(file) = before {
            path += &format!("before={}&before_id={}", file.taken_at, file.id);
        }
        self.get(&path).await
    }

    /// All photos and videos at once, newest first, with just enough to lay them out.
    pub async fn wall(&self) -> Result<Vec<WallPhoto>, Error> {
        Ok(self.photos_since(None, None).await?.photos)
    }

    /// What has changed on the wall since the reply with the cursor `since`, or everything. `newest` asks for no more than
    /// that many of the newest ones, to have something to show at once.
    pub async fn photos_since(&self, since: Option<&str>, newest: Option<u32>) -> Result<Photos, Error> {
        let query = [("since", since.map(str::to_owned)), ("newest", newest.map(|count| count.to_string()))];
        read(self.send(Method::GET, "/photos/wall", |request| request.query(&query)).await?).await
    }

    /// What whoever is signed in sees behind Home, when they sign in, and on their desktop. Changes are heard as
    /// [`BACKGROUND`](hub_protocol::background::BACKGROUND).
    pub async fn background(&self) -> Result<Background, Error> {
        self.get("/background").await
    }

    pub async fn choose_background(&self, background: Background) -> Result<(), Error> {
        self.send(Method::PUT, "/background", |request| request.json(&background)).await.map(drop)
    }

    /// The photos for a place today, the best one first, or only the one that they keep there. Changes are heard as
    /// `home_photos`.
    pub async fn photos_of_the_day(&self, kept: Option<Uuid>) -> Result<HomePhotos, Error> {
        let kept = kept.map(|kept| format!("&kept={kept}")).unwrap_or_default();
        self.get(&format!("/photos/day?today={}{kept}", ZonedDateTime::now().date())).await
    }

    /// The same for the widget, where the hub knows which one they keep. Changes are heard as `home_photos`.
    pub async fn home_photos(&self) -> Result<HomePhotos, Error> {
        self.get(&format!("/photos/home?today={}", ZonedDateTime::now().date())).await
    }

    /// Keeps one photo on the Home of whoever asks, or lets the hub choose again.
    pub async fn keep_on_home(&self, photo: Option<Uuid>) -> Result<(), Error> {
        self.send(Method::PUT, "/photos/home", |request| request.json(&KeepPhoto { photo })).await.map(drop)
    }

    /// Keeps a photo away from the Home of whoever asks, or lets it come back.
    pub async fn never_on_home(&self, photo: Uuid, never: bool) -> Result<(), Error> {
        self.simple(if never { Method::PUT } else { Method::DELETE }, format!("/photos/home/never/{photo}")).await
    }

    /// Photos and videos with somebody who lives here, or with a contact.
    pub async fn photos_of(&self, person: Uuid, after: usize) -> Result<Vec<File>, Error> {
        self.get(&format!("/people/{person}/photos?after={after}")).await
    }

    /// Finds files by name, folder, album, the people in them and what they show, in any language. Also what is in
    /// documents, such as pictures. `photos` leaves out everything that is not in Photos, or everything that is.
    pub async fn search(&self, space: Option<Audience>, text: &str, photos: Option<bool>) -> Result<Found, Error> {
        let (space, photos) = (space.map(|space| space.to_string()), photos.map(|only| only.to_string()));
        let query = [("text", Some(text)), ("space", space.as_deref()), ("photos", photos.as_deref())];
        read(self.send(Method::GET, "/search", |request| request.query(&query)).await?).await
    }

    pub async fn create_folder(&self, folder: &NewFolder) -> Result<File, Error> {
        self.post("/folders", folder).await
    }

    /// All folders there are, in no order.
    pub async fn folders(&self) -> Result<Vec<FolderPlace>, Error> {
        self.get("/folders").await
    }

    /// The files that came last, wherever they are.
    pub async fn recent(&self) -> Result<Vec<File>, Error> {
        self.get("/files/recent").await
    }

    /// Copies a file, or a folder with everything in it. The copy gets a number if there is something of its name.
    pub async fn copy_file(&self, id: Uuid, to: Destination) -> Result<File, Error> {
        self.post(&format!("/files/{id}/copy"), &to).await
    }

    /// Turns or crops a photo. An [`Edit`] that is nothing brings back the photo as it was taken.
    pub async fn edit_photo(&self, id: Uuid, edit: &Edit) -> Result<File, Error> {
        self.put(&format!("/files/{id}/edit"), edit).await
    }

    /// Says when and where photos were taken. Gives back what was there before, to undo it with.
    pub async fn set_facts(&self, facts: &[PhotoFacts]) -> Result<Vec<PhotoFacts>, Error> {
        let mut before = Vec::new();
        for some in facts.chunks(5000) {
            before.extend(self.put::<Vec<PhotoFacts>>("/photos/facts", &some).await?);
        }
        Ok(before)
    }

    /// Towns by the beginning of their name. Without words, where other photos of about that time were taken.
    pub async fn find_towns(&self, words: &str, near: Option<Timestamp>) -> Result<Vec<Location>, Error> {
        let near = near.map(|near| near.to_string());
        let query = [("q", Some(words)), ("near", near.as_deref())];
        read(self.send(Method::GET, "/photos/towns", |request| request.query(&query)).await?).await
    }

    /// Renames or moves a file or folder, also between the household and private files.
    pub async fn change_file(&self, id: Uuid, change: &ChangeFile) -> Result<File, Error> {
        read(self.send(Method::PATCH, &format!("/files/{id}"), |request| request.json(change)).await?).await
    }

    pub async fn move_to_trash(&self, id: Uuid) -> Result<(), Error> {
        self.simple(Method::DELETE, format!("/files/{id}")).await
    }

    /// The same for a photo as Photos shows it: one that moves takes its video along.
    pub async fn move_photo_to_trash(&self, id: Uuid) -> Result<(), Error> {
        self.simple(Method::DELETE, format!("/files/{id}?whole=true")).await
    }

    /// The same as [`move_to_trash`](Self::move_to_trash), but only if it still is what the person saw. Otherwise the hub refuses with a conflict.
    pub async fn move_to_trash_if(&self, id: Uuid, seen: Seen) -> Result<(), Error> {
        self.simple(Method::DELETE, format!("/files/{id}?things={}&latest={}", seen.things, seen.latest)).await
    }

    /// Everything this person can see, or what has changed since the reply with this cursor.
    pub async fn tree(&self, since: Option<&str>) -> Result<Tree, Error> {
        let query = since.map(|cursor| [("since", cursor)]);
        read(self.send(Method::GET, "/files/tree", |request| request.query(&query)).await?).await
    }

    pub async fn trash(&self) -> Result<Vec<File>, Error> {
        self.get("/trash").await
    }

    pub async fn bring_back(&self, id: Uuid) -> Result<File, Error> {
        self.post(&format!("/trash/{id}/restore"), &()).await
    }

    /// Deletes something in the trash for good.
    pub async fn erase(&self, id: Uuid) -> Result<(), Error> {
        self.simple(Method::DELETE, format!("/trash/{id}")).await
    }

    /// Uploads a file from this device. Survives lost connections of up to a minute.
    pub async fn upload(
        &self,
        path: &Path,
        space: Audience,
        parent: Option<Uuid>,
        progress: impl FnMut(Progress),
    ) -> Result<File, Error> {
        let file_name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let mut file = tokio::fs::File::open(path).await?;
        let meta = file.metadata().await?;
        let new = NewUpload {
            space,
            parent,
            name: file_name,
            mime: String::new(), // The hub works it out.
            size: meta.len(),
            content: fingerprint(&mut file).await?.as_bytes().to_vec().into(),
            modified_at: meta.modified().ok().and_then(|time| Timestamp::try_from(time).ok()),
            replaces: None,
            history: None,
        };
        self.send_file(&mut file, &new, progress).await
    }

    /// Uploads an open file, about which the caller has worked out everything. Fails if it is not like that any more.
    pub async fn send_file(
        &self,
        file: &mut tokio::fs::File,
        new: &NewUpload,
        progress: impl FnMut(Progress),
    ) -> Result<File, Error> {
        match self.begin_upload(new).await? {
            UploadState::Done(file) => Ok(*file),
            UploadState::Send { upload, offset } => self.continue_upload(file, upload, offset, progress).await,
            UploadState::Deleted => Err(Error::Protocol),
        }
    }

    /// Adds a file that is not on this device, such as a note somebody begins to write.
    pub async fn add_content(
        &self,
        space: Audience,
        parent: Option<Uuid>,
        name: String,
        content: Vec<u8>,
    ) -> Result<File, Error> {
        self.send_content(space, parent, name, None, content).await
    }

    /// Gives a file new content. `before` is the BLAKE3 of what it held when the person began to change it. If it holds
    /// something else by now, the hub refuses, see [`Error::is_conflict`].
    pub async fn replace_content(
        &self,
        file: &File,
        before: hub_protocol::Bytes,
        content: Vec<u8>,
    ) -> Result<File, Error> {
        let replaces = Replaces { file: file.id, content: before };
        self.send_content(file.space, file.parent, file.name.clone(), Some(replaces), content).await
    }

    async fn send_content(
        &self,
        space: Audience,
        parent: Option<Uuid>,
        name: String,
        replaces: Option<Replaces>,
        content: Vec<u8>,
    ) -> Result<File, Error> {
        let new = NewUpload {
            space,
            parent,
            name,
            mime: String::new(), // The hub works it out.
            size: content.len() as u64,
            content: blake3::hash(&content).as_bytes().to_vec().into(),
            modified_at: None,
            replaces,
            history: None,
        };
        let content = Bytes::from(content);
        let mut state = self.begin_upload(&new).await?;
        loop {
            state = match state {
                UploadState::Done(file) => return Ok(*file),
                UploadState::Deleted => return Err(Error::Protocol),
                UploadState::Send { upload, offset } if offset >= new.size => {
                    return self.post(&format!("/uploads/{upload}/finish"), &()).await;
                }
                UploadState::Send { upload, offset } => {
                    let piece = content.slice(offset as usize..(offset + PIECE).min(new.size) as usize);
                    let path = format!("/uploads/{upload}?offset={offset}");
                    read(self.send_large(Method::PATCH, &path, |request| request.body(piece.clone())).await?).await?
                }
            }
        }
    }

    /// Announces a file. The hub says what it still needs of it, which may be nothing.
    pub async fn begin_upload(&self, new: &NewUpload) -> Result<UploadState, Error> {
        self.post("/uploads", new).await
    }

    /// How much of a file has arrived.
    pub async fn upload_state(&self, upload: Uuid) -> Result<UploadState, Error> {
        self.get(&format!("/uploads/{upload}")).await
    }

    /// Sends the rest of a file that was announced with [`begin_upload`](Self::begin_upload).
    pub async fn continue_upload(
        &self,
        file: &mut tokio::fs::File,
        upload: Uuid,
        mut offset: u64,
        mut progress: impl FnMut(Progress),
    ) -> Result<File, Error> {
        let total = file.metadata().await?.len();
        let mut failures = 0;
        while offset < total {
            progress(Progress { sent: offset, total });
            file.seek(std::io::SeekFrom::Start(offset)).await?;
            let mut piece = Vec::with_capacity(PIECE.min(total - offset) as usize);
            (&mut *file).take(PIECE).read_to_end(&mut piece).await?;
            if piece.is_empty() {
                return Err(std::io::Error::other("the file became shorter during the upload").into());
            }
            let piece = Bytes::from(piece);
            let path = format!("/uploads/{upload}?offset={offset}");
            let sent = self.send_large(Method::PATCH, &path, |request| request.body(piece.clone())).await;
            let state = match sent {
                Ok(response) => read(response).await,
                Err(Error::Unreachable) if failures < RETRIES => {
                    failures += 1;
                    tokio::time::sleep(Duration::from_secs(1 << failures)).await;
                    // Part of the piece may have arrived.
                    match self.upload_state(upload).await {
                        Err(Error::Unreachable) => continue,
                        state => state,
                    }
                }
                Err(error) => Err(error),
            };
            match state? {
                UploadState::Send { offset: now, .. } => {
                    if now > offset {
                        failures = 0;
                    }
                    offset = now;
                }
                UploadState::Done(file) => return Ok(*file),
                UploadState::Deleted => return Err(Error::Protocol),
            }
        }
        progress(Progress { sent: total, total });
        self.post(&format!("/uploads/{upload}/finish"), &()).await
    }

    /// Saves a file on this device. It appears under its name only once it is complete.
    pub async fn download(&self, id: Uuid, to: &Path) -> Result<(), Error> {
        let mut response = self.send_large(Method::GET, &format!("/files/{id}/content"), |request| request).await?;
        let mut partial = to.as_os_str().to_owned();
        partial.push(".part");
        let result = async {
            let mut file = tokio::fs::File::create(&partial).await?;
            while let Some(bytes) = response.chunk().await? {
                file.write_all(&bytes).await?;
            }
            file.flush().await?;
            drop(file);
            Ok(tokio::fs::rename(&partial, to).await?)
        }
        .await;
        if result.is_err() {
            let _ = tokio::fs::remove_file(&partial).await;
        }
        result
    }

    /// Part of a file, for example to play a video from the middle.
    pub async fn content(&self, id: Uuid, range: Range<u64>) -> Result<Bytes, Error> {
        if range.is_empty() {
            return Ok(Bytes::new());
        }
        let range = format!("bytes={}-{}", range.start, range.end - 1);
        let path = format!("/files/{id}/content");
        Ok(self.send_large(Method::GET, &path, |request| request.header(RANGE, &range)).await?.bytes().await?)
    }

    /// The whole video of a photo that moves. It is only a few seconds long.
    pub async fn motion(&self, id: Uuid) -> Result<Bytes, Error> {
        Ok(self.send_large(Method::GET, &format!("/files/{id}/motion"), |request| request).await?.bytes().await?)
    }

    /// Part of a file as it arrives, but only if the file still holds what the caller knows of. `of` is the BLAKE3 of that.
    /// Otherwise the hub refuses with a conflict.
    pub async fn content_of(
        &self,
        id: Uuid,
        of: &hub_protocol::Bytes,
        range: Range<u64>,
    ) -> Result<impl Stream<Item = Result<Bytes, Error>> + Send + use<>, Error> {
        let range = format!("bytes={}-{}", range.start, range.end.saturating_sub(1));
        let path = format!("/files/{id}/content");
        let response =
            self.send_large(Method::GET, &path, |request| request.query(&[("of", of)]).header(RANGE, &range)).await?;
        Ok(response.bytes_stream().map_err(Error::from))
    }

    /// A small JPEG of a photo.
    pub async fn preview(&self, id: Uuid, size: PreviewSize) -> Result<Bytes, Error> {
        let size = match size {
            PreviewSize::Small => "small",
            PreviewSize::Large => "large",
            PreviewSize::Screen => "screen",
        };
        Ok(self.get_picture(&format!("/files/{id}/preview/{size}")).await?.bytes().await?)
    }

    /// What a program of the AI on this device gets of it.
    pub async fn file_for_program(&self, id: Uuid) -> Result<Bytes, Error> {
        Ok(self.get_picture(&format!("/files/{id}/for-program")).await?.bytes().await?)
    }

    /// How large each page of a PDF is, for the pages that [`Self::file_page`] has.
    pub async fn file_pages(&self, id: Uuid) -> Result<Vec<(u32, u32)>, Error> {
        self.get(&format!("/files/{id}/pages")).await
    }

    /// One page as a JPEG, sharp enough for a whole window. The first one is 0.
    pub async fn file_page(&self, id: Uuid, page: usize) -> Result<Bytes, Error> {
        Ok(self.get_picture(&format!("/files/{id}/pages/{page}")).await?.bytes().await?)
    }

    pub async fn albums(&self) -> Result<Vec<Album>, Error> {
        self.get("/albums").await
    }

    pub async fn create_album(&self, album: &NewAlbum) -> Result<Album, Error> {
        self.post("/albums", album).await
    }

    pub async fn album(&self, id: Uuid, after: usize) -> Result<Vec<File>, Error> {
        self.get(&format!("/albums/{id}?after={after}")).await
    }

    pub async fn rename_album(&self, id: Uuid, name: &str) -> Result<(), Error> {
        let name = Rename { name: name.to_owned() };
        self.send(Method::PATCH, &format!("/albums/{id}"), |request| request.json(&name)).await.map(drop)
    }

    /// Screenshots or papers, which the wall leaves out.
    pub async fn photos_apart(&self, sort: PhotoSort) -> Result<Vec<WallPhoto>, Error> {
        let sort = match sort {
            PhotoSort::Screenshot => "screenshot",
            PhotoSort::Paper => "paper",
        };
        self.get(&format!("/photos/apart/{sort}")).await
    }

    pub async fn count_photos_apart(&self) -> Result<PhotosApart, Error> {
        self.get("/photos/apart").await
    }

    /// Says what a photo is. With `None` it is one among all others.
    pub async fn sort_photo(&self, id: Uuid, sort: Option<PhotoSort>) -> Result<(), Error> {
        self.send(Method::PUT, &format!("/files/{id}/sort"), |request| request.json(&sort)).await.map(drop)
    }

    /// All that show nearly the same as a photo, together with it and the best first.
    pub async fn photos_alike(&self, id: Uuid) -> Result<Vec<WallPhoto>, Error> {
        self.get(&format!("/files/{id}/alike")).await
    }

    pub async fn choose_best(&self, id: Uuid) -> Result<(), Error> {
        self.simple(Method::PUT, format!("/files/{id}/alike")).await
    }

    /// Takes a photo out of those that show nearly the same.
    pub async fn show_alone(&self, id: Uuid) -> Result<(), Error> {
        self.simple(Method::DELETE, format!("/files/{id}/alike")).await
    }

    /// What the hub did to keep photos in order, the last first.
    pub async fn deeds(&self) -> Result<Vec<Deed>, Error> {
        self.get("/photos/order").await
    }

    /// Takes back something the hub did, or has it done after all.
    pub async fn undo_deed(&self, id: Uuid, undone: bool) -> Result<(), Error> {
        self.simple(if undone { Method::DELETE } else { Method::PUT }, format!("/photos/order/{id}")).await
    }

    /// Moves the copies that the hub found into the trash. Returns which ones.
    pub async fn clear_copies(&self, deed: Uuid) -> Result<Vec<Uuid>, Error> {
        read(self.send(Method::DELETE, &format!("/photos/order/{deed}/copies"), |request| request).await?).await
    }

    pub async fn keeps_order(&self) -> Result<Vec<KeepsOrder>, Error> {
        self.get("/photos/order/spaces").await
    }

    pub async fn set_keeps_order(&self, keeps: KeepsOrder) -> Result<(), Error> {
        self.send(Method::PUT, "/photos/order/spaces", |request| request.json(&keeps)).await.map(drop)
    }

    /// Lets the AI see all photos that wait because of what that costs.
    pub async fn show_waiting_photos(&self, space: Audience) -> Result<(), Error> {
        self.simple(Method::POST, format!("/photos/order/waiting/{space}")).await
    }

    pub async fn choose_cover(&self, album: Uuid, file: Uuid) -> Result<(), Error> {
        self.simple(Method::PUT, format!("/albums/{album}/cover/{file}")).await
    }

    pub async fn delete_album(&self, id: Uuid) -> Result<(), Error> {
        self.simple(Method::DELETE, format!("/albums/{id}")).await
    }

    pub async fn add_to_album(&self, album: Uuid, file: Uuid) -> Result<(), Error> {
        self.simple(Method::PUT, format!("/albums/{album}/files/{file}")).await
    }

    pub async fn remove_from_album(&self, album: Uuid, file: Uuid) -> Result<(), Error> {
        self.simple(Method::DELETE, format!("/albums/{album}/files/{file}")).await
    }

    /// Who is in it, what albums it is in, and what people say about it.
    pub async fn details(&self, file: Uuid) -> Result<FileDetails, Error> {
        self.get(&format!("/files/{file}/details")).await
    }

    pub async fn tags(&self, file: Uuid) -> Result<Vec<Tag>, Error> {
        self.get(&format!("/files/{file}/tags")).await
    }

    pub async fn add_tag(&self, file: Uuid, tag: &NewTag) -> Result<Tag, Error> {
        self.post(&format!("/files/{file}/tags"), tag).await
    }

    pub async fn remove_tag(&self, file: Uuid, tag: Uuid) -> Result<(), Error> {
        self.simple(Method::DELETE, format!("/files/{file}/tags/{tag}")).await
    }

    /// Where faces are in a photo. Says nothing about whose they are.
    pub async fn faces(&self, file: Uuid) -> Result<Vec<Face>, Error> {
        self.get(&format!("/files/{file}/faces")).await
    }

    /// What photos know about everybody at home.
    pub async fn people_in_photos(&self) -> Result<Vec<InPhotos>, Error> {
        self.get("/photos/people").await
    }

    /// The contacts in photos, as far as whoever asks can see both.
    pub async fn contacts_in_photos(&self) -> Result<Vec<ContactInPhotos>, Error> {
        self.get("/photos/contacts").await
    }

    /// Says for somebody whether they want to be recognised in new photos.
    pub async fn recognise(&self, person: Uuid, yes: bool) -> Result<(), Error> {
        self.simple(if yes { Method::PUT } else { Method::DELETE }, format!("/people/{person}/face")).await
    }

    async fn simple(&self, method: Method, path: String) -> Result<(), Error> {
        self.send(method, &path, |request| request).await.map(drop)
    }
}

/// The BLAKE3 of everything in an open file.
pub async fn fingerprint(file: &mut tokio::fs::File) -> std::io::Result<blake3::Hash> {
    file.seek(std::io::SeekFrom::Start(0)).await?;
    let mut hasher = blake3::Hasher::new();
    let mut buffer = vec![0; 1 << 20];
    loop {
        match file.read(&mut buffer).await? {
            0 => return Ok(hasher.finalize()),
            n => _ = hasher.update(&buffer[..n]),
        }
    }
}
