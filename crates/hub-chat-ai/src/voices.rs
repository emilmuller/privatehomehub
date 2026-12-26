//! Writes down what people say in voice messages, for everybody in the chat to read and for the AIs to know.

use std::{
    cmp::Reverse,
    collections::HashMap,
    ops::RangeInclusive,
    sync::PoisonError,
    time::{Duration, Instant},
};

use bytes::Bytes;
use futures::TryStreamExt;
use hub_messenger::{Address, Attachment, Body, ChatView, Content, Message, pieces};
use jiff::Timestamp;
use uuid::Uuid;

use crate::{ChatAi, Inner};

/// The answer waits this long for the words. The first time, there is a model to download.
const LONGEST: Duration = Duration::from_secs(60);

/// What could not be written down is tried again after this, and after twice the time whenever that fails too.
const AGAIN: Duration = Duration::from_secs(10 * 60);
/// Nobody needs the words of something older any more.
const OLDEST: Duration = Duration::from_secs(30 * 24 * 60 * 60);

impl ChatAi {
    /// Writes down every voice message after this one, and waits for those that another AI writes down.
    pub(crate) async fn write_down(&self, chat: &ChatView, after: i64) {
        let me = self.0.messenger.me();
        let mut others = Vec::new();
        let new = after + 1..=i64::MAX;
        for (message, file) in unheard(chat, new.clone()) {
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
            chat.is_some_and(|chat| unheard(&chat, new.clone()).any(|(_, file)| others.contains(&file.id)))
        };
        let all = async { while is_waiting() && view.changed().await.is_ok() {} };
        _ = tokio::time::timeout(LONGEST / 2, all).await;
    }

    /// Writes down what was left out earlier, for as long as the hub runs. The model may not have been there yet, or the
    /// hub was switched off in the middle.
    pub(crate) async fn catch_up(&self) {
        let mut later: HashMap<Uuid, (Instant, Duration)> = HashMap::new();
        loop {
            tokio::time::sleep(AGAIN / 10).await;
            for (chat, message, file) in self.left_out().await {
                if later.get(&file.id).is_some_and(|(when, _)| *when > Instant::now()) {
                    continue;
                }
                let result = self.listen_to(chat, message, &file).await;
                let wait = later.get(&file.id).map_or(AGAIN, |(_, wait)| *wait * 2);
                later.insert(file.id, (Instant::now() + wait, wait));
                if let Err(error) = result {
                    tracing::warn!("A voice message could still not be transcribed: {error:#}");
                    // It is probably the same with all others.
                    break;
                }
            }
        }
    }

    /// Voice messages that are still without words although their chats have gone on, the newest first.
    async fn left_out(&self) -> Vec<(Uuid, Uuid, Attachment)> {
        let me = self.0.messenger.me();
        let chats = self.0.messenger.view().borrow().chats.clone();
        let mut found = Vec::new();
        for chat in chats.iter().filter(|chat| !chat.gone) {
            let before = 0..=self.heard(chat.id).await;
            let mine = unheard(chat, before).filter(|(message, _)| writer(chat, message) == Some(me));
            found.extend(mine.map(|(message, file)| (message.at, (chat.id, message.id, file.clone()))));
        }
        found.retain(|(at, _)| at.duration_until(Timestamp::now()).unsigned_abs() < OLDEST);
        found.sort_by_key(|(at, _)| Reverse(*at));
        found.into_iter().map(|(_, voice)| voice).collect()
    }

    /// Does nothing if it is listening to this already.
    async fn listen_to(&self, chat: Uuid, message: Uuid, file: &Attachment) -> anyhow::Result<()> {
        let Some(_ear) = Ear::on(&self.0, file.id) else { return Ok(()) };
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

/// Marks a voice message as being listened to until dropped.
struct Ear<'a>(&'a Inner, Uuid);

impl<'a> Ear<'a> {
    fn on(inner: &'a Inner, file: Uuid) -> Option<Self> {
        let is_free = inner.ears.lock().unwrap_or_else(PoisonError::into_inner).insert(file);
        is_free.then_some(Self(inner, file))
    }
}

impl Drop for Ear<'_> {
    fn drop(&mut self) {
        self.0.ears.lock().unwrap_or_else(PoisonError::into_inner).remove(&self.1);
    }
}

/// Voice messages among these that nobody has written down yet.
fn unheard(chat: &ChatView, numbers: RangeInclusive<i64>) -> impl Iterator<Item = (&Message, &Attachment)> {
    let these = chat.messages.iter().filter(move |message| message.number.is_some_and(|it| numbers.contains(&it)));
    these.flat_map(|message| {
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
