use std::future::Future;

use hub_protocol::{Circle, chats::*};
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PostError {
    /// The chat has changed. Catch up and try again.
    #[error("the chat has changed")]
    Conflict,
    /// The chat is kept in another home, and nobody answers there. It works again once the hub says that chats changed.
    #[error("the other home is away")]
    Away,
    /// This person is a child, and has no permission to be in a chat with everybody in it. The same goes for when it works
    /// again.
    #[error("the chat needs permission")]
    Locked,
    #[error("the chat is gone")]
    NotFound,
    /// This device is not signed in any more.
    #[error("signed out")]
    SignedOut,
    /// Nobody knows whether it arrived.
    #[error("{0}")]
    Unreachable(String),
    /// The hub does not want it, and trying again would not help.
    #[error("the hub refused: {0}")]
    Refused(String),
}

type Result<T> = std::result::Result<T, PostError>;

/// The way to the hub's post office, for one signed-in device.
pub trait Post: Send + Sync + 'static {
    fn contacts(&self) -> impl Future<Output = Result<Vec<Contact>>> + Send;
    /// The groups at home that this person is in. Each has a chat, or gets one.
    fn groups(&self) -> impl Future<Output = Result<Vec<Circle>>> + Send;
    fn set_identity(&self, identity: &PublicIdentity) -> impl Future<Output = Result<()>> + Send;
    fn chats(&self) -> impl Future<Output = Result<Vec<Chat>>> + Send;
    fn start(&self, new: &NewChat) -> impl Future<Output = Result<()>> + Send;
    fn letters(&self, chat: Uuid, after: i64) -> impl Future<Output = Result<Vec<Letter>>> + Send;
    fn send(&self, chat: Uuid, letter: &NewLetter) -> impl Future<Output = Result<Posted>> + Send;
    fn door(&self, chat: Uuid) -> impl Future<Output = Result<ChatDoor>> + Send;
    /// The hub forgets a file that this person gave it for the members of a chat.
    fn delete_file(&self, chat: Uuid, file: Uuid) -> impl Future<Output = Result<()>> + Send;
    fn read(&self, chat: Uuid, number: i64) -> impl Future<Output = Result<()>> + Send;
    fn set_options(&self, chat: Uuid, options: ChatOptions) -> impl Future<Output = Result<()>> + Send;
    fn writing(&self, chat: Uuid) -> impl Future<Output = Result<()>> + Send;
    /// The newest position of everybody who shares theirs in one of this person's chats.
    fn positions(&self) -> impl Future<Output = Result<Vec<SealedPosition>>> + Send;
    fn put_position(&self, chat: Uuid, share: Uuid, position: &NewPosition) -> impl Future<Output = Result<()>> + Send;
    /// The hub forgets it and takes no other for this share.
    fn end_position(&self, chat: Uuid, share: Uuid) -> impl Future<Output = Result<()>> + Send;
    /// What other devices have said in the last minute, after this number.
    fn signals(&self, after: i64) -> impl Future<Output = Result<Vec<SealedSignal>>> + Send;
    fn signal(&self, chat: Uuid, signal: &NewSignal) -> impl Future<Output = Result<()>> + Send;
    fn archive(&self, after: i64) -> impl Future<Output = Result<ArchivePage>> + Send;
    fn put_away(&self, items: &[Archived]) -> impl Future<Output = Result<()>> + Send;
}
