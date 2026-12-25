//! Files that go with messages. The hub gets them sealed with a key that only travels inside the message.
//!
//! They are sealed in pieces, so that a long video never has to fit into memory. Each piece knows its number and
//! whether it is the last one, so none can be swapped, repeated or left out.

use std::{io, path::Path, time::Duration};

use bytes::Bytes;
use futures::{Stream, StreamExt, TryStreamExt};
use hub_crypto::{locker::Locker, secret::random_bytes};
use hub_messenger::{Attachment, Emblem, Photo, Wish};
use reqwest::{Body, Method, Response};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use uuid::Uuid;

use crate::{Chats, Error, Session};

const PIECE: usize = 1024 * 1024;
/// A nonce and a tag.
const SEAL: usize = 12 + 16;
/// The photo of a chat is much smaller. Every app in the chat fetches it at once, so nobody may put a film there.
const LARGEST_PHOTO: u64 = 4 << 20;
/// How long a chat takes to change at most when everybody is there.
const CHANGES_WITHIN: Duration = Duration::from_secs(10);

/// Where a file is on the hub, and what opens it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SentFile {
    pub id: Uuid,
    pub key: hub_protocol::Bytes,
}

impl From<&Attachment> for SentFile {
    fn from(file: &Attachment) -> Self {
        Self { id: file.id, key: file.key.clone() }
    }
}

impl Session {
    /// Gives a file to the hub for the members of a chat. `sent` hears how many bytes are on their way.
    pub async fn send_chat_file(
        &self,
        chat: Uuid,
        path: &Path,
        sent: impl Fn(u64) + Clone + Send + Sync + 'static,
    ) -> Result<SentFile, Error> {
        // Better now than in the middle.
        tokio::fs::File::open(path).await.map_err(disk)?;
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

    pub async fn send_chat_bytes(&self, chat: Uuid, content: Bytes) -> Result<SentFile, Error> {
        self.send_sealed(chat, move |locker| sealed(locker, io::Cursor::new(content.clone()), |_| ())).await
    }

    async fn send_sealed<S>(&self, chat: Uuid, seal: impl Fn(Locker) -> S) -> Result<SentFile, Error>
    where
        S: Stream<Item = io::Result<Vec<u8>>> + Send + 'static,
    {
        let (id, key): (_, [u8; 32]) = (Uuid::now_v7(), random_bytes());
        let path = format!("/chats/{chat}/files/{id}");
        self.send_large(Method::PUT, &path, |request| request.body(Body::wrap_stream(seal(Locker::new(&key))))).await?;
        Ok(SentFile { id, key: key.to_vec().into() })
    }

    /// A whole file in memory. Only for something small, such as a picture.
    pub async fn chat_file(&self, chat: Uuid, file: &SentFile) -> Result<Vec<u8>, Error> {
        let response = self.ask_for(chat, file).await?;
        opened(response, locker(file)?).try_concat().await
    }

    /// Saves a file on this device. It gets its name when it is complete.
    pub async fn save_chat_file(&self, chat: Uuid, file: &SentFile, path: &Path) -> Result<(), Error> {
        let mut name = path.file_name().unwrap_or_default().to_owned();
        name.push(".part");
        let partial = path.with_file_name(name);
        let saved = async {
            let mut target = tokio::fs::File::create(&partial).await.map_err(disk)?;
            let response = self.ask_for(chat, file).await?;
            let mut pieces = std::pin::pin!(opened(response, locker(file)?));
            while let Some(piece) = pieces.next().await {
                target.write_all(&piece?).await.map_err(disk)?;
            }
            target.sync_all().await.map_err(disk)?;
            drop(target);
            tokio::fs::rename(&partial, path).await.map_err(disk)
        }
        .await;
        if saved.is_err() {
            let _ = tokio::fs::remove_file(&partial).await;
        }
        saved
    }

    /// Deletes a file one has sent, for everybody.
    pub async fn take_back_chat_file(&self, chat: Uuid, id: Uuid) -> Result<(), Error> {
        self.send(Method::DELETE, &format!("/chats/{chat}/files/{id}"), |request| request).await.map(drop)
    }

    /// Has a photo stand for a chat, for everybody in it. It becomes square and as large as the picture of a person.
    /// Returns its id once the chat has it. That may be a chat that was started a moment ago.
    pub async fn show_photo(&self, chats: &Chats, chat: Uuid, photo: Bytes) -> Result<Uuid, Error> {
        let jpeg = as_face(photo.into()).await?;
        chats.is_there(chat).await;
        let SentFile { id, key } = self.send_chat_bytes(chat, jpeg.into()).await?;
        let emblem = Emblem::Photo(Photo { id, key, from: chats.me() });
        chats.change(chat, Wish::Show(emblem.clone())).map_err(|error| {
            tracing::warn!("A chat could not get its photo: {error}");
            Error::Protocol
        })?;
        // If the home that keeps the chat is away, the chat gets it whenever that is back.
        let mut view = chats.view();
        let has_it = view.wait_for(|view| view.chat(chat).is_none_or(|chat| chat.emblem == emblem));
        let _ = tokio::time::timeout(CHANGES_WITHIN, has_it).await;
        Ok(id)
    }

    /// The photo that stands for a chat, as a JPEG. This device keeps it, so it is there the next time without the hub.
    pub async fn photo_of_chat(&self, chat: Uuid, photo: &Photo) -> Result<Vec<u8>, Error> {
        let ask = async {
            let file = SentFile { id: photo.id, key: photo.key.clone() };
            let response = self.ask_for(chat, &file).await?;
            if response.content_length().is_none_or(|size| size > LARGEST_PHOTO) {
                return Err(Error::Protocol);
            }
            as_face(opened(response, locker(&file)?).try_concat().await?).await.map(hub_protocol::Bytes)
        };
        self.kept(format!("photo {} of chat {chat}", photo.id), ask).await.map(|jpeg| jpeg.0)
    }

    async fn ask_for(&self, chat: Uuid, file: &SentFile) -> Result<Response, Error> {
        self.send_large(Method::GET, &format!("/chats/{chat}/files/{}", file.id), |request| request).await
    }
}

fn disk(error: io::Error) -> Error {
    Error::Disk(error.into())
}

async fn as_face(photo: Vec<u8>) -> Result<Vec<u8>, Error> {
    let made = tokio::task::spawn_blocking(move || hub_media::face(&photo)).await;
    made.expect("making a picture smaller does not panic").map_err(|_| Error::Protocol)
}

fn locker(file: &SentFile) -> Result<Locker, Error> {
    file.key.0.as_slice().try_into().map(Locker::new).map_err(|_| Error::Protocol)
}

/// What a piece is sealed for: its number, and whether it is the last one.
fn place(number: u64, is_last: bool) -> [u8; 9] {
    let mut place = [0; 9];
    place[..8].copy_from_slice(&number.to_be_bytes());
    place[8] = is_last.into();
    place
}

struct Sealing<R, F> {
    from: R,
    locker: Locker,
    /// Read, but it is not known yet whether it is the last one.
    held: Vec<u8>,
    number: u64,
    is_done: bool,
    count: u64,
    sent: F,
}

fn sealed<R, F>(locker: Locker, from: R, sent: F) -> impl Stream<Item = io::Result<Vec<u8>>> + Send + 'static
where
    R: AsyncRead + Unpin + Send + 'static,
    F: Fn(u64) + Send + 'static,
{
    let start = Sealing { from, locker, held: Vec::new(), number: 0, is_done: false, count: 0, sent };
    futures::stream::try_unfold(start, |mut this| async move {
        if this.is_done {
            return Ok(None);
        }
        // One byte more than fits says that another piece follows.
        let missing = (PIECE + 1 - this.held.len()) as u64;
        (&mut this.from).take(missing).read_to_end(&mut this.held).await?;
        let rest = this.held.split_off(this.held.len().min(PIECE));
        let piece = std::mem::replace(&mut this.held, rest);
        this.is_done = this.held.is_empty();
        let sealed = this.locker.seal(&place(this.number, this.is_done), &piece);
        this.number += 1;
        this.count += piece.len() as u64;
        (this.sent)(this.count);
        Ok(Some((sealed, this)))
    })
}

fn opened(response: Response, locker: Locker) -> impl Stream<Item = Result<Vec<u8>, Error>> {
    let start = (response, locker, Vec::new(), 0, false);
    futures::stream::try_unfold(start, |(mut response, locker, mut held, number, is_done)| async move {
        if is_done {
            return Ok(None);
        }
        while held.len() <= PIECE + SEAL {
            let Some(bytes) = response.chunk().await? else { break };
            held.extend_from_slice(&bytes);
        }
        let rest = held.split_off(held.len().min(PIECE + SEAL));
        let is_done = rest.is_empty();
        let piece = locker.open(&place(number, is_done), &held).map_err(|_| Error::Protocol)?;
        Ok(Some((piece, (response, locker, rest, number + 1, is_done))))
    })
}
