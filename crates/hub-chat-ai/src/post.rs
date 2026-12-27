use hub_messages::{Messages, MessagesError, Sender};
use hub_messenger::{Post, PostError};
use hub_protocol::{Circle, chats::*};
use hub_vault::VaultError;
use uuid::Uuid;

/// The way to the post office for somebody who lives in the same house.
pub struct InHouse {
    pub messages: Messages,
    pub me: Sender,
}

fn problem(error: MessagesError) -> PostError {
    match error {
        MessagesError::NotFound => PostError::NotFound,
        MessagesError::Conflict => PostError::Conflict,
        MessagesError::Away => PostError::Away,
        MessagesError::Vault(VaultError::NeedsPermission | VaultError::NoPermission) => PostError::Locked,
        MessagesError::BadRequest(why) => PostError::Refused(why.into()),
        other => PostError::Unreachable(other.to_string()),
    }
}

impl Post for InHouse {
    async fn contacts(&self) -> Result<Vec<Contact>, PostError> {
        self.messages.contacts().await.map_err(problem)
    }

    /// It is in none itself. What a group shares is looked up when somebody in its chat asks for it.
    async fn groups(&self) -> Result<Vec<Circle>, PostError> {
        Ok(Vec::new())
    }

    async fn set_identity(&self, identity: &PublicIdentity) -> Result<(), PostError> {
        self.messages.set_identity(self.me.address.account, identity, true).await.map_err(problem)
    }

    async fn chats(&self) -> Result<Vec<Chat>, PostError> {
        self.messages.chats(self.me).await.map_err(problem)
    }

    async fn start(&self, new: &NewChat) -> Result<(), PostError> {
        self.messages.start(self.me, new).await.map_err(problem)
    }

    async fn letters(&self, chat: Uuid, after: i64) -> Result<Vec<Letter>, PostError> {
        self.messages.letters(self.me, chat, after).await.map_err(problem)
    }

    async fn send(&self, chat: Uuid, letter: &NewLetter) -> Result<Posted, PostError> {
        self.messages.post(self.me, chat, letter).await.map_err(problem)
    }

    async fn door(&self, chat: Uuid) -> Result<ChatDoor, PostError> {
        self.messages.door(self.me, chat).await.map_err(problem)
    }

    async fn delete_file(&self, chat: Uuid, file: Uuid) -> Result<(), PostError> {
        self.messages.take_back_file(self.me, chat, file).await.map_err(problem)
    }

    async fn read(&self, chat: Uuid, number: i64) -> Result<(), PostError> {
        self.messages.read(self.me, chat, number).await.map_err(problem)
    }

    async fn set_options(&self, chat: Uuid, options: ChatOptions) -> Result<(), PostError> {
        self.messages.set_options(self.me, chat, options).await.map_err(problem)
    }

    async fn writing(&self, chat: Uuid) -> Result<(), PostError> {
        self.messages.writing(self.me, chat).await.map_err(problem)
    }

    async fn positions(&self) -> Result<Vec<SealedPosition>, PostError> {
        self.messages.positions(self.me).await.map_err(problem)
    }

    async fn put_position(&self, chat: Uuid, share: Uuid, position: &NewPosition) -> Result<(), PostError> {
        self.messages.put_position(self.me, chat, share, position).await.map_err(problem)
    }

    async fn end_position(&self, chat: Uuid, share: Uuid) -> Result<(), PostError> {
        self.messages.end_position(self.me, chat, share).await.map_err(problem)
    }

    async fn signals(&self, after: i64) -> Result<Vec<SealedSignal>, PostError> {
        self.messages.signals(self.me, after).await.map_err(problem)
    }

    async fn signal(&self, chat: Uuid, signal: &NewSignal) -> Result<(), PostError> {
        self.messages.signal(self.me, chat, signal).await.map_err(problem)
    }

    async fn archive(&self, after: i64) -> Result<ArchivePage, PostError> {
        self.messages.archive(self.me, after).await.map_err(problem)
    }

    async fn put_away(&self, items: &[Archived]) -> Result<(), PostError> {
        self.messages.put_away(self.me, items).await.map_err(problem)
    }
}
