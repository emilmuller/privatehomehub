//! Chats, the way a phone shows them.

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex, PoisonError},
    time::Instant,
};

use hub_client::{
    Prepared, SentFile, Source,
    messenger::{
        Attachment, Body, ChatKind, ChatView, Content, Delivery, MemberRole, Message, Text, View, Wish,
        rows::{is_only_emoji, writers},
        words,
    },
    protocol::chats::Writing,
};
use tokio::sync::watch;
use uuid::Uuid;

use crate::{
    Home, Result, Trouble, Watch,
    home::id,
    running::{go_on, run},
};

/// Messages that are shown at first, and that come with every look further back.
const PAGE: u32 = 60;

/// A chat in the list of all chats.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct ChatLine {
    pub id: String,
    pub title: String,
    /// What stands for a group. Empty for a chat of two, and for a group without one.
    pub emoji: String,
    pub is_group: bool,
    pub has_ai: bool,
    /// Everybody else, without the AI.
    pub others: Vec<Member>,
    /// The newest message in one line, with who said it where that is not clear.
    pub last: String,
    /// Milliseconds since 1970.
    pub at: i64,
    pub unread: u32,
    /// This person is not in it any more and can only look back.
    pub gone: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Member {
    pub account: String,
    /// Whose [`Face`](crate::Face) it is. Nobody's for the AI and for people of other homes.
    pub person: Option<String>,
    pub name: String,
    pub is_ai: bool,
}

/// Somebody to start a chat with.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Contact {
    pub account: String,
    pub person: Option<String>,
    pub name: String,
    /// False for somebody who never opened an app of ours. There are no keys yet to write to them.
    pub is_reachable: bool,
}

/// An open chat.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Conversation {
    pub chat: ChatLine,
    /// The oldest first.
    pub messages: Vec<Said>,
    /// Whether there are older ones to look at.
    pub has_earlier: bool,
    /// The first names of those who are writing now.
    pub writing: Vec<String>,
}

/// One message.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Said {
    pub id: String,
    /// Milliseconds since 1970.
    pub at: i64,
    pub account: String,
    pub person: Option<String>,
    pub name: String,
    pub is_mine: bool,
    pub is_ai: bool,
    /// Whether this is the first and the last of several that belong together. Neither depends on the time zone.
    pub opens: bool,
    pub closes: bool,
    /// The first one that this person had not seen when they opened the chat.
    pub is_new: bool,
    pub what: What,
}

#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum What {
    Words {
        text: String,
        /// Shown large, without anything around them.
        only_emoji: bool,
        edited: bool,
        answers: Option<Quote>,
        files: Vec<ChatFile>,
        reactions: Vec<Reaction>,
        /// Only for one's own messages.
        way: Option<Way>,
    },
    TakenBack,
    /// Something that happened to the chat, in words.
    Happened {
        words: String,
    },
    /// Sealed with keys this phone never had.
    Unreadable,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Quote {
    pub message: String,
    pub name: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Reaction {
    pub emoji: String,
    pub count: u32,
    pub is_mine: bool,
}

/// How far a message has come.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum Way {
    OnItsWay,
    Failed,
    Sent,
    Read,
}

/// A file in a chat. The hub cannot open it.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct ChatFile {
    pub id: String,
    pub name: String,
    /// Such as `image/jpeg`.
    pub media: String,
    pub size: u64,
    /// Width divided by height, for pictures and videos.
    pub shape: Option<f32>,
    pub is_picture: bool,
    pub is_video: bool,
    pub seconds: Option<u32>,
    pub glimpse: Option<Vec<u8>>,
}

#[uniffi::export(with_foreign)]
pub trait ChatsWatcher: Send + Sync {
    /// The newest first.
    fn chats(&self, chats: Vec<ChatLine>);
}

#[uniffi::export(with_foreign)]
pub trait ConversationWatcher: Send + Sync {
    fn conversation(&self, now: Conversation);
}

#[uniffi::export]
impl Home {
    pub fn watch_chats(&self, watcher: Arc<dyn ChatsWatcher>) -> Arc<Watch> {
        let mut view = self.chats.view();
        Watch::over(async move {
            let mut last = None;
            loop {
                let chats: Vec<_> = view.borrow_and_update().chats.iter().map(|chat| line(chat)).collect();
                if last.as_ref() != Some(&chats) {
                    watcher.chats(chats.clone());
                    last = Some(chats);
                }
                if view.changed().await.is_err() {
                    return;
                }
            }
        })
    }

    /// Everybody on this hub except this person, by name. The AI can join any chat instead.
    pub fn contacts(&self) -> Vec<Contact> {
        let me = self.chats.me().account;
        let contacts = self.chats.view().borrow().contacts.clone();
        let others = contacts.iter().filter(|contact| contact.account != me && !contact.is_ai());
        let mut others: Vec<_> = others
            .map(|contact| Contact {
                account: contact.account.to_string(),
                person: contact.person.map(|person| person.to_string()),
                name: contact.name.clone(),
                is_reachable: contact.identity.is_some(),
            })
            .collect();
        others.sort_by_key(|contact| contact.name.to_lowercase());
        others
    }

    /// Starts a chat and returns its id. Two people only ever have one with each other. Works without the hub.
    pub fn start_chat(&self, others: Vec<String>, title: String, emoji: String, with_ai: bool) -> Result<String> {
        let others = others.iter().map(|account| id(account)).collect::<Result<Vec<_>>>()?;
        let is_direct = others.len() == 1 && title.is_empty();
        let kind = if is_direct { ChatKind::Direct } else { ChatKind::Group };
        Ok(self.chats.start(kind, &title, &emoji, &others, with_ai).map_err(broken)?.to_string())
    }

    pub fn open_chat(&self, chat: String) -> Result<Arc<OpenChat>> {
        let id = id(&chat)?;
        let read = self.chats.view().borrow().chat(id).filter(|chat| chat.unread > 0).map(|chat| chat.read);
        Ok(Arc::new(OpenChat {
            session: self.session.clone(),
            chats: self.chats.clone(),
            files: self.folder.join("files"),
            id,
            new_after: read,
            shown: watch::Sender::new(PAGE),
        }))
    }
}

/// A chat that is on the screen.
#[derive(uniffi::Object)]
pub struct OpenChat {
    session: hub_client::Session,
    chats: hub_client::Chats,
    files: PathBuf,
    id: Uuid,
    /// What this person had read when they opened it.
    new_after: Option<i64>,
    shown: watch::Sender<u32>,
}

#[uniffi::export]
impl OpenChat {
    pub fn watch(&self, watcher: Arc<dyn ConversationWatcher>) -> Arc<Watch> {
        let (mut view, mut writing) = (self.chats.view(), self.chats.writing());
        let mut shown = self.shown.subscribe();
        let (id, new_after) = (self.id, self.new_after);
        Watch::over(async move {
            let mut last = None;
            loop {
                let chat = view.borrow_and_update().chat(id).cloned();
                let all = writing.borrow_and_update().clone();
                let count = *shown.borrow_and_update() as usize;
                if let Some(chat) = chat {
                    let now = conversation(&chat, &all, count, new_after);
                    if last.as_ref() != Some(&now) {
                        watcher.conversation(now.clone());
                        last = Some(now);
                    }
                }
                // Nobody says that they have stopped writing.
                let quiet = all.values().filter(|until| **until > Instant::now()).min().copied();
                let quiet = async {
                    match quiet {
                        Some(until) => tokio::time::sleep_until(until.into()).await,
                        None => std::future::pending().await,
                    }
                };
                tokio::select! {
                    changed = view.changed() => if changed.is_err() { return },
                    changed = writing.changed() => if changed.is_err() { return },
                    changed = shown.changed() => if changed.is_err() { return },
                    () = quiet => {}
                }
            }
        })
    }

    pub fn look_further_back(&self) {
        self.shown.send_modify(|shown| *shown += PAGE);
    }

    /// `answers` is the message this one is about.
    pub fn say(&self, text: String, answers: Option<String>) -> Result<()> {
        let answers = answers.map(|message| id(&message)).transpose()?;
        self.send(Content::Text(Text { text, answers, files: vec![] }))
    }

    pub fn edit(&self, message: String, text: String) -> Result<()> {
        self.send(Content::Edit { message: id(&message)?, text })
    }

    pub fn take_back(&self, message: String) -> Result<()> {
        self.send(Content::TakeBack { message: id(&message)? })
    }

    /// One reaction per person. None takes it away.
    pub fn react(&self, message: String, emoji: Option<String>) -> Result<()> {
        self.send(Content::React { message: id(&message)?, emoji })
    }

    /// Sends a message again that failed, or gives it up.
    pub fn deal_with_failed(&self, message: String, again: bool) -> Result<()> {
        self.chats.deal_with_failed(id(&message)?, again).map_err(broken)
    }

    pub fn let_ai_in(&self, is_in: bool) -> Result<()> {
        self.chats.change(self.id, Wish::Ai(is_in)).map_err(broken)
    }

    /// Everything on the screen has been seen.
    pub fn read(&self) {
        let view = self.chats.view().borrow().chat(self.id).cloned();
        if let Some(last) = view.and_then(|chat| chat.messages.iter().filter_map(|message| message.number).max()) {
            let _ = self.chats.read(self.id, last);
        }
    }

    /// May be called with every key.
    pub fn is_writing(&self) {
        let (chats, id) = (self.chats.clone(), self.id);
        go_on(async move { chats.tell_writing(id).await }).detach();
    }

    /// Numbers to compare with the other person of a chat of two, to be sure that nobody sits in between.
    pub fn safety_number(&self) -> Option<String> {
        let chat = self.chats.view().borrow().chat(self.id).cloned()?;
        let mut others = chat.members.iter().filter(|member| !member.is_me && member.role != MemberRole::Ai);
        let (other, None) = (others.next()?, others.next()) else { return None };
        self.chats.safety_number(other.address.account)
    }

    /// Sends files that this app can read, such as photos it was given.
    pub async fn send_files(&self, paths: Vec<String>, text: String, answers: Option<String>) -> Result<()> {
        let answers = answers.map(|message| id(&message)).transpose()?;
        let (session, chat) = (self.session.clone(), self.id);
        let files = run(async move {
            let mut files = Vec::new();
            for path in paths {
                let source = Source::File(path.into());
                // Making a preview takes a moment, and nothing else should wait for it.
                let looked_at = tokio::task::spawn_blocking({
                    let source = source.clone();
                    move || Prepared::new(&source)
                });
                let prepared = looked_at.await.map_err(|_| Trouble::Broken)?;
                let prepared = prepared.map_err(|error| hub_client::Error::Disk(error.into()))?;
                files.push(session.attach(chat, source, prepared, |_| ()).await?);
            }
            Ok(files)
        })
        .await?;
        self.send(Content::Text(Text { text, answers, files }))
    }

    /// What a picture or video looks like. Large pictures come in a size that suits a screen.
    pub async fn picture(&self, file: String) -> Result<Vec<u8>> {
        let attachment = self.attachment(&file)?;
        let sent = match &attachment.preview {
            Some(preview) => SentFile { id: preview.id, key: preview.key.clone() },
            None => SentFile::from(&attachment),
        };
        let (session, chat) = (self.session.clone(), self.id);
        run(async move { Ok(session.chat_file(chat, &sent).await?) }).await
    }

    /// Gets a file and returns where it is on this phone.
    pub async fn fetch(&self, file: String) -> Result<String> {
        let attachment = self.attachment(&file)?;
        // Whoever sent it chose the name, so it must not lead anywhere else.
        let name: String =
            attachment.name.chars().filter(|c| !matches!(c, '/' | '\\' | '\0') && !c.is_control()).collect();
        let name = match name.trim_matches(['.', ' ']) {
            "" => "file".to_owned(),
            name => name.chars().rev().take(80).collect::<Vec<_>>().into_iter().rev().collect(),
        };
        let folder = self.files.join(attachment.id.to_string());
        let (session, chat, path) = (self.session.clone(), self.id, folder.join(name));
        run(async move {
            if !path.exists() {
                std::fs::create_dir_all(&folder).map_err(|error| hub_client::Error::Disk(error.into()))?;
                session.save_chat_file(chat, &SentFile::from(&attachment), &path).await?;
            }
            Ok(path.to_string_lossy().into_owned())
        })
        .await
    }
}

impl OpenChat {
    fn send(&self, content: Content) -> Result<()> {
        self.chats.say(self.id, content).map(drop).map_err(broken)
    }

    fn attachment(&self, file: &str) -> Result<Attachment> {
        let file = id(file)?;
        let chat = self.chats.view().borrow().chat(self.id).cloned().ok_or(Trouble::Broken)?;
        let found = chat.messages.iter().rev().find_map(|message| match &message.body {
            Body::Text { files, .. } => files.iter().find(|one| one.id == file).cloned(),
            _ => None,
        });
        found.ok_or(Trouble::Broken)
    }
}

fn broken(error: hub_client::messenger::Error) -> Trouble {
    tracing::warn!("The chats did not do that: {error}");
    Trouble::Broken
}

pub(crate) fn line(chat: &ChatView) -> ChatLine {
    let last = chat.messages.iter().rev().find_map(|message| {
        let words = match &message.body {
            Body::Event(event) => return words::what_happened(event, message, chat),
            _ => words::in_short(message),
        };
        Some(match message {
            message if message.is_mine => format!("You: {words}"),
            message if chat.kind == ChatKind::Group || message.is_ai => {
                format!("{}: {words}", words::first_name(&message.name))
            }
            _ => words,
        })
    });
    let others = chat.members.iter().filter(|member| !member.is_me && member.role != MemberRole::Ai);
    ChatLine {
        id: chat.id.to_string(),
        title: chat.title.clone(),
        emoji: chat.emoji.clone(),
        is_group: chat.kind == ChatKind::Group,
        has_ai: chat.has_ai(),
        others: others
            .map(|member| Member {
                account: member.address.account.to_string(),
                person: member.person.map(|person| person.to_string()),
                name: member.name.clone(),
                is_ai: false,
            })
            .collect(),
        last: last.unwrap_or_default(),
        at: chat.at.as_millisecond(),
        unread: chat.unread as u32,
        gone: chat.gone,
    }
}

fn conversation(
    chat: &ChatView,
    writing: &HashMap<Writing, Instant>,
    count: usize,
    new_after: Option<i64>,
) -> Conversation {
    let messages = &chat.messages;
    let start = messages.len().saturating_sub(count);
    let is_new = |message: &Message| {
        !message.is_mine
            && message.is_said()
            && message.number.zip(new_after).is_some_and(|(number, seen)| number > seen)
    };
    let first_new = messages.iter().position(is_new);
    let said = messages.iter().enumerate().skip(start).filter_map(|(index, message)| {
        let what = what(message, chat)?;
        let before = index.checked_sub(1).and_then(|before| messages.get(before));
        Some(Said {
            id: message.id.to_string(),
            at: message.at.as_millisecond(),
            account: message.from.account.to_string(),
            person: chat.member(message.from).and_then(|member| member.person).map(|person| person.to_string()),
            name: message.name.clone(),
            is_mine: message.is_mine,
            is_ai: message.is_ai,
            opens: first_new == Some(index) || !before.is_some_and(|before| before.goes_on_with(message)),
            closes: !messages.get(index + 1).is_some_and(|after| message.goes_on_with(after)),
            is_new: first_new == Some(index),
            what,
        })
    });
    Conversation {
        chat: line(chat),
        messages: said.collect(),
        has_earlier: start > 0,
        writing: writers(chat, writing).into_iter().map(|writer| words::first_name(&writer.name).into()).collect(),
    }
}

fn what(message: &Message, chat: &ChatView) -> Option<What> {
    Some(match &message.body {
        Body::TakenBack => What::TakenBack,
        Body::Unreadable => What::Unreadable,
        Body::Event(event) => What::Happened { words: words::what_happened(event, message, chat)? },
        Body::Text { text, edited, answers, files, reactions, delivery } => {
            let me = chat.me().map(|me| me.address);
            What::Words {
                only_emoji: files.is_empty() && is_only_emoji(text),
                text: text.clone(),
                edited: *edited,
                answers: answers.as_ref().map(|quote| Quote {
                    message: quote.message.to_string(),
                    name: quote.name.clone(),
                    text: quote.text.clone(),
                }),
                files: files.iter().map(file).collect(),
                reactions: reactions
                    .iter()
                    .map(|(emoji, who)| Reaction {
                        emoji: emoji.clone(),
                        count: who.len() as u32,
                        is_mine: me.is_some_and(|me| who.contains(&me)),
                    })
                    .collect(),
                way: message.is_mine.then_some(match delivery {
                    Delivery::OnItsWay => Way::OnItsWay,
                    Delivery::Failed => Way::Failed,
                    Delivery::Sent => Way::Sent,
                    Delivery::Read => Way::Read,
                }),
            }
        }
    })
}

fn file(file: &Attachment) -> ChatFile {
    ChatFile {
        id: file.id.to_string(),
        name: file.name.clone(),
        media: file.media.clone(),
        size: file.size,
        shape: file.shape.filter(|(_, height)| *height > 0).map(|(width, height)| width as f32 / height as f32),
        is_picture: file.is_picture(),
        is_video: file.is_video(),
        seconds: file.seconds,
        glimpse: file.glimpse.clone().map(|glimpse| glimpse.0),
    }
}

/// What a person was told about already, by chat, so that nothing is said twice.
pub(crate) type Told = HashMap<Uuid, i64>;

/// Something somebody said that this person has not seen and was not told about.
pub(crate) struct Fresh {
    pub chat: Uuid,
    pub title: String,
    pub who: String,
    pub person: Option<Uuid>,
    pub text: String,
    pub is_group: bool,
    pub at: i64,
}

/// What is fresh now, and which chats have nothing unread any more. Everything returned counts as told.
pub(crate) fn fresh(view: &View, told: &Mutex<Told>) -> (Vec<Fresh>, Vec<Uuid>) {
    let mut told = told.lock().unwrap_or_else(PoisonError::into_inner);
    let (mut fresh, mut seen) = (Vec::new(), Vec::new());
    for chat in &view.chats {
        if chat.unread == 0 {
            seen.push(chat.id);
            continue;
        }
        let before = told.get(&chat.id).copied().unwrap_or(0).max(chat.read);
        for message in chat.messages.iter() {
            let Some(number) = message.number.filter(|number| *number > before) else { continue };
            if message.is_mine || !message.is_said() || message.body == Body::TakenBack {
                continue;
            }
            told.insert(chat.id, number);
            fresh.push(Fresh {
                chat: chat.id,
                title: chat.title.clone(),
                who: message.name.clone(),
                person: chat.member(message.from).and_then(|member| member.person),
                text: words::in_short(message),
                is_group: chat.kind == ChatKind::Group,
                at: message.at.as_millisecond(),
            });
        }
    }
    (fresh, seen)
}
