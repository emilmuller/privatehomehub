use std::{
    io::{self, ErrorKind},
    path::Path,
    time::Duration,
};

use futures::StreamExt;
use hub_messenger::{Address, Messenger, Post, PostError};
use hub_protocol::{
    Bytes, Circle, ProblemCode,
    chats::*,
    meet::{Decision, Guest, GuestDoor, NewGuestLink},
};
use reqwest::Method;
use serde::Serialize;
use uuid::Uuid;

use crate::{Error, Session};

/// The chats of the person signed in, on this device.
pub type Chats = Messenger<HubPost>;

/// Sends and fetches letters over the network.
pub struct HubPost(Session);

impl HubPost {
    pub fn session(&self) -> &Session {
        &self.0
    }
}

const LETTERS: &str = "letters";

/// Whoever signs out and in again comes with a new device. Nobody can go on with the letters of the one before.
fn remove_others(file: &Path) {
    for other in file.parent().and_then(|folder| folder.read_dir().ok()).into_iter().flatten().flatten() {
        let path = other.path();
        if path != file && path.extension().is_some_and(|ending| ending == LETTERS) {
            let _ = std::fs::remove_file(path);
        }
    }
}

impl Session {
    /// Opens the chats this device remembers. `folder` is where it keeps those of this user, the same one every time.
    ///
    /// They only move while [`Session::keep_up`] runs.
    pub async fn chats(&self, folder: &Path) -> Result<Chats, Error> {
        // A page has no file for them, and a hub cannot read them, so there is nowhere to get them from.
        if cfg!(target_family = "wasm") {
            return Err(io::Error::from(ErrorKind::Unsupported).into());
        }
        let me = self.me().await?;
        let address = Address { home: self.hub().key(), account: me.user_id };
        let file = folder.join(format!("{}.{LETTERS}", me.device_id));
        let (session, key) = (self.clone(), self.account_key().clone());
        let opened = hub_tasks::spawn_blocking(move || {
            let chats = Messenger::open(HubPost(session), &file, address, me.device_id, &key)?;
            remove_others(&file);
            Ok::<_, hub_messenger::Error>(chats)
        });
        opened.await.map_err(|_| Error::Protocol)?.map_err(|error| {
            tracing::error!("The chats on this device cannot be opened: {error}");
            Error::Protocol
        })
    }

    /// The same for an app that has just started, which waits until the hub answers. Working without the hub needs to
    /// know who this is, so it has to answer once.
    pub async fn open_chats(&self, folder: &Path) -> Result<Chats, Error> {
        let mut tries = 0;
        loop {
            match self.chats(folder).await {
                // Whoever was signed in a moment ago may still be closing the file.
                Err(Error::Protocol) if tries < 5 => {
                    tries += 1;
                    hub_tasks::sleep(Duration::from_millis(300)).await;
                }
                Err(Error::Unreachable) => hub_tasks::sleep(Duration::from_secs(2)).await,
                other => return other,
            }
        }
    }

    /// Keeps chats up to date until this device is signed out.
    pub async fn keep_up(&self, chats: &Chats) {
        let mut changes = std::pin::pin!(self.changes());
        let listen = async {
            while let Some(changed) = changes.next().await {
                chats.hear(&changed);
            }
        };
        tokio::join!(chats.run(), listen);
    }

    /// Goes into the call of a group, or begins one.
    pub async fn join_call(&self, chat: Uuid, join: &JoinCall) -> Result<JoinedCall, Error> {
        self.post(&format!("/chats/{chat}/call"), join).await
    }

    pub async fn leave_call(&self, chat: Uuid) -> Result<LeftCall, Error> {
        crate::hub::read(self.send(Method::DELETE, &format!("/chats/{chat}/call"), |request| request).await?).await
    }

    /// The calls that go on in the groups of this person.
    pub async fn going_calls(&self) -> Result<Vec<GoingCall>, Error> {
        self.get("/chats/calls").await
    }

    /// Everybody who wants to join a chat of this person with a link, or did.
    pub async fn guests(&self) -> Result<Vec<Guest>, Error> {
        self.get("/chats/guests").await
    }

    /// What it takes to make a link for a chat.
    pub async fn guest_door(&self, chat: Uuid) -> Result<GuestDoor, Error> {
        self.get(&format!("/chats/{chat}/guests/door")).await
    }

    /// Lets people knock with a link.
    pub async fn keep_guest_link(&self, chat: Uuid, link: &NewGuestLink) -> Result<(), Error> {
        self.send(Method::POST, &format!("/chats/{chat}/guests/links"), |request| request.json(link)).await.map(drop)
    }

    pub async fn revoke_guest_link(&self, chat: Uuid, link: Uuid) -> Result<(), Error> {
        let path = format!("/chats/{chat}/guests/links/{link}");
        self.send(Method::DELETE, &path, |request| request).await.map(drop)
    }

    pub async fn decide_guest(&self, chat: Uuid, guest: Uuid, decision: Decision) -> Result<(), Error> {
        let path = format!("/chats/{chat}/guests/{guest}");
        self.send(Method::PUT, &path, |request| request.json(&decision)).await.map(drop)
    }

    /// Gives a guest something that only they can open.
    pub async fn tell_guest(&self, chat: Uuid, guest: Uuid, sealed: &Bytes) -> Result<(), Error> {
        let path = format!("/chats/{chat}/guests/{guest}/room");
        self.send(Method::PUT, &path, |request| request.json(sealed)).await.map(drop)
    }

    async fn tell(&self, method: Method, path: &str, body: &(impl Serialize + Sync)) -> Result<(), PostError> {
        self.send(method, path, |request| request.json(body)).await.map(drop).map_err(problem)
    }
}

fn problem(error: Error) -> PostError {
    if error.is_signed_out() {
        return PostError::SignedOut;
    }
    match error {
        Error::Refused(problem) => match problem.code {
            ProblemCode::Conflict => PostError::Conflict,
            ProblemCode::NotFound => PostError::NotFound,
            ProblemCode::Away => PostError::Away,
            ProblemCode::NeedsPermission => PostError::Locked,
            ProblemCode::BadRequest | ProblemCode::NotAllowed | ProblemCode::Refused => {
                PostError::Refused(problem.title)
            }
            _ => PostError::Unreachable(problem.title),
        },
        other => PostError::Unreachable(other.to_string()),
    }
}

impl Post for HubPost {
    async fn contacts(&self) -> Result<Vec<Contact>, PostError> {
        self.0.get("/chats/contacts").await.map_err(problem)
    }

    async fn groups(&self) -> Result<Vec<Circle>, PostError> {
        self.0.circles().await.map_err(problem)
    }

    async fn set_identity(&self, identity: &PublicIdentity) -> Result<(), PostError> {
        self.0.tell(Method::PUT, "/chats/identity", identity).await
    }

    async fn chats(&self) -> Result<Vec<Chat>, PostError> {
        self.0.get("/chats").await.map_err(problem)
    }

    async fn start(&self, new: &NewChat) -> Result<(), PostError> {
        self.0.tell(Method::POST, "/chats", new).await
    }

    async fn letters(&self, chat: Uuid, after: i64) -> Result<Vec<Letter>, PostError> {
        let path = format!("/chats/{chat}/letters");
        let response = self.0.send(Method::GET, &path, |request| request.query(&[("after", after)])).await;
        crate::hub::read(response.map_err(problem)?).await.map_err(problem)
    }

    async fn send(&self, chat: Uuid, letter: &NewLetter) -> Result<Posted, PostError> {
        self.0.post(&format!("/chats/{chat}/letters"), letter).await.map_err(problem)
    }

    async fn door(&self, chat: Uuid) -> Result<ChatDoor, PostError> {
        self.0.get(&format!("/chats/{chat}/door")).await.map_err(problem)
    }

    async fn delete_file(&self, chat: Uuid, file: Uuid) -> Result<(), PostError> {
        self.0.take_back_chat_file(chat, file).await.map_err(problem)
    }

    async fn read(&self, chat: Uuid, number: i64) -> Result<(), PostError> {
        self.0.tell(Method::POST, &format!("/chats/{chat}/read"), &ReadUpTo { number }).await
    }

    async fn set_options(&self, chat: Uuid, options: ChatOptions) -> Result<(), PostError> {
        self.0.tell(Method::PUT, &format!("/chats/{chat}/options"), &options).await
    }

    async fn writing(&self, chat: Uuid) -> Result<(), PostError> {
        self.0.tell(Method::POST, &format!("/chats/{chat}/writing"), &()).await
    }

    async fn positions(&self) -> Result<Vec<SealedPosition>, PostError> {
        self.0.get("/chats/positions").await.map_err(problem)
    }

    async fn put_position(&self, chat: Uuid, share: Uuid, position: &NewPosition) -> Result<(), PostError> {
        self.0.tell(Method::PUT, &format!("/chats/{chat}/positions/{share}"), position).await
    }

    async fn end_position(&self, chat: Uuid, share: Uuid) -> Result<(), PostError> {
        self.0.tell(Method::DELETE, &format!("/chats/{chat}/positions/{share}"), &()).await
    }

    async fn signals(&self, after: i64) -> Result<Vec<SealedSignal>, PostError> {
        let response = self.0.send(Method::GET, "/chats/signals", |request| request.query(&[("after", after)])).await;
        crate::hub::read(response.map_err(problem)?).await.map_err(problem)
    }

    async fn signal(&self, chat: Uuid, signal: &NewSignal) -> Result<(), PostError> {
        self.0.tell(Method::POST, &format!("/chats/{chat}/signals"), signal).await
    }

    async fn archive(&self, after: i64) -> Result<ArchivePage, PostError> {
        let response = self.0.send(Method::GET, "/chats/archive", |request| request.query(&[("after", after)])).await;
        crate::hub::read(response.map_err(problem)?).await.map_err(problem)
    }

    async fn put_away(&self, items: &[Archived]) -> Result<(), PostError> {
        self.0.tell(Method::POST, "/chats/archive", &items).await
    }
}
