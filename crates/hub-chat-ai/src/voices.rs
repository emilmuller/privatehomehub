//! Writes down what people say in voice messages, for everybody in the chat to read and for the AIs to know.

use std::time::Duration;

use bytes::Bytes;
use futures::TryStreamExt;
use hub_messenger::{Address, Attachment, Body, ChatView, Content, Message, pieces};
use uuid::Uuid;

use crate::{ChatAi, Inner};

/// The answer waits this long for the words. The first time, there is a model to download.
const LONGEST: Duration = Duration::from_secs(60);

impl ChatAi {
    /// Writes down every voice message after this one, and waits for those that another AI writes down.
    pub(crate) async fn write_down(&self, chat: &ChatView, after: i64) {
        let me = self.0.messenger.me();
        let mut others = Vec::new();
        for (message, file) in unheard(chat, after) {
            if writer(chat, message) != Some(me) {
                others.push(file.id);
                continue;
            }
            let (this, chat, message, file) = (self.clone(), chat.id, message.id, file.clone());
            // It goes on when nobody waits any more.
            let listens = tokio::spawn(async move {
                if let Err(error) = this.listen_to(chat, message, &file).await {
                    tracing::warn!("A voice message could not be transcribed: {error:#}");
                }
            });
            _ = tokio::time::timeout(LONGEST, listens).await;
        }
        let mut view = self.0.messenger.view();
        let is_waiting = || {
            let chat = self.chat(chat.id);
            chat.is_some_and(|chat| unheard(&chat, after).any(|(_, file)| others.contains(&file.id)))
        };
        let all = async {
            while is_waiting() && view.changed().await.is_ok() {}
        };
        _ = tokio::time::timeout(LONGEST / 2, all).await;
    }

    async fn listen_to(&self, chat: Uuid, message: Uuid, file: &Attachment) -> anyhow::Result<()> {
        let content = self.0.content(chat, file.id, &file.key.0).await?;
        if let Some(text) = self.0.agents.words_in(&file.name, &file.media, content).await? {
            self.0.messenger.say(chat, Content::Heard { message, file: file.id, text })?;
        }
        Ok(())
    }
}

impl Inner {
    /// What is in a file of a chat. It has to fit into memory.
    pub(crate) async fn content(&self, chat: Uuid, file: Uuid, key: &[u8]) -> anyhow::Result<Bytes> {
        let (_, sealed) = self.messages.file(self.me, chat, file).await?;
        let content = pieces::opened(sealed.map_err(anyhow::Error::from), pieces::locker(key)?);
        Ok(content.try_concat().await?.into())
    }
}

/// Voice messages that nobody has written down yet.
fn unheard(chat: &ChatView, after: i64) -> impl Iterator<Item = (&Message, &Attachment)> {
    let new = chat.messages.iter().filter(move |message| message.number.is_some_and(|number| number > after));
    new.flat_map(|message| {
        let (files, heard) = match &message.body {
            Body::Text { files, heard, .. } => (files.as_slice(), heard.as_slice()),
            _ => (&[][..], &[][..]),
        };
        let voices = files.iter().filter(|file| file.is_voice() && heard.iter().all(|(known, _)| *known != file.id));
        voices.map(move |file| (message, file))
    })
}

/// The AI that writes it down: that of the home of whoever spoke, which knows best what they speak there. Without one,
/// that of the first home.
fn writer(chat: &ChatView, message: &Message) -> Option<Address> {
    let ais = || chat.ais().map(|ai| ai.address);
    ais().find(|ai| ai.home == message.from.home).or_else(|| ais().next())
}
