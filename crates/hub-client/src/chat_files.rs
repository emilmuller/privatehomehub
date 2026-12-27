//! Files that go with messages. The hub gets them sealed, see [`hub_messenger::pieces`].

use std::{io, time::Duration};

use bytes::Bytes;
use futures::{Stream, TryStreamExt};
use hub_crypto::{locker::Locker, secret::random_bytes};
use hub_messenger::{
    Attachment, Emblem, Photo, Wish,
    pieces::{self, sealed},
};
use reqwest::{Body, Method, Response};
use uuid::Uuid;

use crate::{Chats, Error, Session};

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
    pub async fn send_chat_bytes(&self, chat: Uuid, content: Bytes) -> Result<SentFile, Error> {
        self.send_sealed(chat, move |locker| sealed(locker, io::Cursor::new(content.clone()), |_| ())).await
    }

    pub(crate) async fn send_sealed<S>(&self, chat: Uuid, seal: impl Fn(Locker) -> S) -> Result<SentFile, Error>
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
        opened(response, file)?.try_concat().await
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
        let emblem = Emblem::Photo(Photo { id, key, from: chats.me(), newer: Default::default() });
        chats.change(chat, Wish::Show(emblem.clone())).map_err(|error| {
            tracing::warn!("A chat could not get its photo: {error}");
            Error::Protocol
        })?;
        // If the home that keeps the chat is away, the chat gets it whenever that is back.
        let mut view = chats.view();
        let has_it = view.wait_for(|view| view.chat(chat).is_none_or(|chat| chat.emblem == emblem));
        let _ = hub_tasks::timeout(CHANGES_WITHIN, has_it).await;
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
            as_face(opened(response, &file)?.try_concat().await?).await.map(hub_protocol::Bytes)
        };
        self.kept(format!("photo {} of chat {chat}", photo.id), ask).await.map(|jpeg| jpeg.0)
    }

    pub(crate) async fn ask_for(&self, chat: Uuid, file: &SentFile) -> Result<Response, Error> {
        self.send_large(Method::GET, &format!("/chats/{chat}/files/{}", file.id), |request| request).await
    }
}

async fn as_face(photo: Vec<u8>) -> Result<Vec<u8>, Error> {
    let made = hub_tasks::spawn_blocking(move || hub_media::face(&photo)).await;
    made.expect("making a picture smaller does not panic").map_err(|_| Error::Protocol)
}

pub(crate) fn opened(
    response: Response,
    file: &SentFile,
) -> Result<impl Stream<Item = Result<Vec<u8>, Error>> + use<>, Error> {
    let locker = pieces::locker(&file.key.0)?;
    Ok(pieces::opened(response.bytes_stream().map_err(Error::from), locker))
}
