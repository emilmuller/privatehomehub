use std::{fmt::Write, path::Path, sync::Arc};

use hub_client::{
    Error, SentFile,
    messenger::{Attachment, Body, ChatKind, ChatView},
    protocol::data::{MESSAGES, MessagesCopy},
};
use jiff::{Timestamp, tz::TimeZone};
use uuid::Uuid;

use crate::{Export, Part, names::Names};

/// How WhatsApp calls the file with the messages. The files that were sent lie next to it. Many programs know that, our
/// own import among them.
const CHAT: &str = "_chat.txt";

/// Where the messages are from that people wrote in this system.
const HUB: &str = "Private Home Hub";

/// A chat while it is written down.
struct Chat {
    id: Uuid,
    folder: std::path::PathBuf,
    /// Of the folder.
    name: String,
    names: Names,
    text: String,
}

impl Export<'_> {
    /// `folder` is the name of the folder for them.
    pub async fn messages(&mut self, chats: &[Arc<ChatView>], folder: &str, exact: &Path) -> Result<(), Error> {
        let to = &self.wanted.folder.join(folder);
        // Those that somebody brought along from another service.
        let old = self.session.old_chats().await?;
        let all = chats.len() + old.len();
        let mut names = Names::default();
        let mut known = Vec::new();
        for (done, view) in chats.iter().filter(|chat| !chat.messages.is_empty()).enumerate() {
            self.tell(Part::Messages, done, all);
            let mut chat = Chat::new(view.id, to, &view.title, &mut names);
            known.push(chat.about(folder, &view.title, view.kind == ChatKind::Group, HUB));
            for message in view.messages.iter() {
                let words = match &message.body {
                    Body::Text { text, files, poll, unknown, .. } => {
                        for file in files {
                            self.attach(&mut chat, message.at, &message.name, file).await?;
                        }
                        let poll = poll.as_ref().map(|poll| poll.in_words(view));
                        let words = std::iter::once(text).chain(&poll).chain(unknown).filter(|words| !words.is_empty());
                        words.cloned().collect::<Vec<_>>().join("\n")
                    }
                    Body::Location { .. } => "Shared location".into(),
                    Body::Call { video: true, .. } => "Video call".into(),
                    Body::Call { video: false, .. } => "Voice call".into(),
                    Body::TakenBack => "This message was deleted".into(),
                    Body::Unreadable => "This message can't be read on this device".into(),
                    Body::Unknown => "This message isn't supported by this version of the app".into(),
                    Body::Event(_) | Body::AiModels { .. } => continue,
                };
                chat.say(message.at, &message.name, &words);
            }
            self.write(chat.folder.join(CHAT), chat.text).await?;
        }
        for (done, old) in old.iter().enumerate() {
            self.tell(Part::Messages, chats.len() + done, all);
            let mut chat = Chat::new(old.id, to, &old.title, &mut names);
            known.push(chat.about(folder, &old.title, old.is_group, &old.service));
            for page in &old.pages {
                for message in self.session.old_page(old.id, page.id).await? {
                    let who = message.from.and_then(|index| old.people.get(index));
                    let who = who.map(|who| who.name.as_str()).unwrap_or_default();
                    for file in &message.files {
                        self.attach(&mut chat, message.at, who, file).await?;
                    }
                    let words =
                        if message.is_left_out && message.text.is_empty() { "<Media omitted>" } else { &message.text };
                    chat.say(message.at, who, words);
                }
            }
            self.write(chat.folder.join(CHAT), chat.text).await?;
        }
        match known.is_empty() {
            true => Ok(()),
            false => self.write(exact.join(MESSAGES), crate::json(&known)?).await,
        }
    }

    async fn attach(&mut self, chat: &mut Chat, at: Timestamp, who: &str, file: &Attachment) -> Result<(), Error> {
        let name = chat.names.file(&file.name);
        let to = chat.folder.join(&name);
        let is_there = tokio::fs::metadata(&to).await.is_ok_and(|there| there.len() == file.size);
        if !is_there {
            tokio::fs::create_dir_all(&chat.folder).await.map_err(crate::disk)?;
            if let Err(error) = self.session.save_chat_file(chat.id, &SentFile::from(file), &to).await {
                self.leave_out(name, error)?;
                chat.say(at, who, "<Media omitted>");
                return Ok(());
            }
        }
        self.outcome.files += 1;
        chat.say(at, who, &format!("<attached: {name}>"));
        Ok(())
    }
}

impl Chat {
    fn new(id: Uuid, to: &Path, title: &str, names: &mut Names) -> Self {
        let mut own = Names::default();
        own.file(CHAT);
        let name = names.folder(title);
        Self { id, folder: to.join(&name), name, names: own, text: String::new() }
    }

    fn about(&self, folder: &str, title: &str, is_group: bool, service: &str) -> MessagesCopy {
        let path = format!("{folder}/{}/{CHAT}", self.name);
        MessagesCopy { path, title: title.into(), is_group, service: service.into() }
    }

    fn say(&mut self, at: Timestamp, who: &str, words: &str) {
        if words.is_empty() {
            return;
        }
        let at = at.to_zoned_datetime(TimeZone::system()).strftime("%Y-%m-%d, %H:%M:%S").to_string();
        // A colon ends the name.
        let who = who.replace(':', "");
        let who = if who.is_empty() { who } else { format!("{who}: ") };
        let _ = writeln!(self.text, "[{at}] {who}{}", words.trim_end());
    }
}
