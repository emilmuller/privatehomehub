//! Files on the disk of this device, on their way to the hub and back.

use std::{path::Path, time::Duration};

use bytes::Bytes;
use futures::StreamExt;
use hub_messenger::pieces::sealed;
use hub_protocol::{Audience, Destination, File, NewUpload, SameName, UploadState};
use jiff::Timestamp;
use reqwest::{Method, RequestBuilder};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use uuid::Uuid;

use crate::{Error, Progress, SentFile, Session, Worker, chat_files::opened, files::PIECE, hub::read};

const RETRIES: u32 = 5;

impl Session {
    /// Uploads a file from this device. Survives lost connections of up to a minute.
    pub async fn upload(
        &self,
        path: &Path,
        space: Audience,
        parent: Option<Uuid>,
        progress: impl FnMut(Progress),
    ) -> Result<File, Error> {
        self.upload_new(path, (space, parent), false, SameName::Both, progress).await
    }

    /// The same where the folder may have a file of this name already.
    pub async fn upload_to(
        &self,
        path: &Path,
        to: Destination,
        same_name: SameName,
        progress: impl FnMut(Progress),
    ) -> Result<File, Error> {
        self.upload_new(path, (to.space, to.parent), false, same_name, progress).await
    }

    /// The same without saying where it belongs. It stays private until the assistant has found a place for it, see
    /// [`NewUpload::unsorted`].
    pub async fn upload_unsorted(&self, path: &Path, progress: impl FnMut(Progress)) -> Result<File, Error> {
        self.upload_new(path, (Audience::Private, None), true, SameName::Both, progress).await
    }

    async fn upload_new(
        &self,
        path: &Path,
        (space, parent): (Audience, Option<Uuid>),
        unsorted: bool,
        same_name: SameName,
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
            unsorted,
            same_name,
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
                    hub_tasks::sleep(Duration::from_secs(1 << failures)).await;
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

    /// Uploads a backup of Home Assistant and says which one it is on the hub, see
    /// [`look_into_backup`](Self::look_into_backup). `progress` learns that at once.
    pub async fn upload_backup(&self, path: &Path, mut progress: impl FnMut(Uuid, Progress)) -> Result<Uuid, Error> {
        let mut file = tokio::fs::File::open(path).await?;
        let mut sending = self.begin_backup(file.metadata().await?.len()).await?;
        while let Some((offset, length)) = sending.next() {
            progress(sending.id, sending.progress());
            file.seek(std::io::SeekFrom::Start(offset)).await?;
            let mut piece = Vec::with_capacity(length as usize);
            (&mut file).take(length).read_to_end(&mut piece).await?;
            self.send_piece(&mut sending, piece.into()).await?;
        }
        progress(sending.id, sending.progress());
        Ok(sending.id)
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

    /// Gives a file to the hub for the members of a chat. `sent` hears how many bytes are on their way.
    pub async fn send_chat_file(
        &self,
        chat: Uuid,
        path: &Path,
        sent: impl Fn(u64) + Clone + Send + Sync + 'static,
    ) -> Result<SentFile, Error> {
        // Better now than in the middle.
        tokio::fs::File::open(path).await?;
        let path = path.to_owned();
        self.send_sealed(chat, move |locker| {
            let (path, sent) = (path.clone(), sent.clone());
            let opened = futures::stream::once(async move {
                let file = tokio::fs::File::open(path).await;
                match file {
                    Ok(file) => sealed(locker, file, sent).left_stream(),
                    Err(error) => futures::stream::iter([Err(error)]).right_stream(),
                }
            });
            opened.flatten()
        })
        .await
    }

    /// Saves a file on this device. It gets its name when it is complete.
    pub async fn save_chat_file(&self, chat: Uuid, file: &SentFile, path: &Path) -> Result<(), Error> {
        let mut name = path.file_name().unwrap_or_default().to_owned();
        name.push(".part");
        let partial = path.with_file_name(name);
        let saved = async {
            let mut target = tokio::fs::File::create(&partial).await?;
            let response = self.ask_for(chat, file).await?;
            let mut pieces = std::pin::pin!(opened(response, file)?);
            while let Some(piece) = pieces.next().await {
                target.write_all(&piece?).await?;
            }
            target.sync_all().await?;
            drop(target);
            Ok::<_, Error>(tokio::fs::rename(&partial, path).await?)
        }
        .await;
        if saved.is_err() {
            let _ = tokio::fs::remove_file(&partial).await;
        }
        saved
    }
}

impl Worker {
    /// Sends the file that the hub has asked for.
    pub async fn send(&self, parcel: Uuid, file: &Path) -> Result<(), Error> {
        let path = self.path(&format!("/parcels/{parcel}"));
        // It may have to be sent a second time, from the beginning.
        let open = || std::fs::File::open(file).map(tokio::fs::File::from_std);
        open()?;
        let build = |request: RequestBuilder| match open() {
            Ok(file) => request.body(file),
            Err(_) => request,
        };
        self.line.send(true, Method::PUT, &path, build).await.map(drop)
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

pub(crate) async fn create_folder(path: &Path) -> Result<(), Error> {
    Ok(tokio::fs::create_dir(path).await?)
}
