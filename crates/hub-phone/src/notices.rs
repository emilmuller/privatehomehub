//! What is worth looking at the phone for.

use std::sync::{Arc, Mutex};

use uuid::Uuid;

use crate::{
    Home, Watch,
    chats::{Told, fresh},
    kept,
};

/// Something somebody said while this person was not looking.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Notice {
    pub chat: String,
    pub chat_title: String,
    pub is_group: bool,
    pub who: String,
    /// Whose [`Face`](crate::Face) it is.
    pub person: Option<String>,
    pub text: String,
    /// Milliseconds since 1970.
    pub at: i64,
}

#[uniffi::export(with_foreign)]
pub trait Noticer: Send + Sync {
    /// New since the last time, the oldest first. Nothing comes twice, also not after the phone was switched off.
    fn new_messages(&self, notices: Vec<Notice>);
    /// Everything in this chat has been read, maybe on another device, so its notification can go.
    fn has_been_read(&self, chat: String);
}

#[uniffi::export]
impl Home {
    /// Hold on to this for as long as the app may tell people something. Leave out what is on the screen already.
    pub fn watch_notices(&self, noticer: Arc<dyn Noticer>) -> Arc<Watch> {
        let (mut view, file) = (self.chats.view(), self.folder.join("told.json"));
        Watch::over(async move {
            let kept: Option<Told> = kept::read(&file);
            // Somebody who has just signed in does not need to hear what they read long ago somewhere else.
            let mut is_first = kept.is_none();
            let told = Mutex::new(kept.unwrap_or_default());
            let mut had_news: std::collections::HashSet<Uuid> = Default::default();
            loop {
                let now = view.borrow_and_update().clone();
                if now.online || !is_first {
                    let (news, seen) = fresh(&now, &told);
                    if !news.is_empty() || is_first {
                        kept::write(&file, &told);
                    }
                    for chat in seen.into_iter().filter(|chat| had_news.remove(chat)) {
                        noticer.has_been_read(chat.to_string());
                    }
                    had_news.extend(news.iter().map(|one| one.chat));
                    if !news.is_empty() && !is_first {
                        let notice = |one: crate::chats::Fresh| Notice {
                            chat: one.chat.to_string(),
                            chat_title: one.title,
                            is_group: one.is_group,
                            who: one.who,
                            person: one.person.map(|person| person.to_string()),
                            text: one.text,
                            at: one.at,
                        };
                        noticer.new_messages(news.into_iter().map(notice).collect());
                    }
                    is_first = false;
                }
                if view.changed().await.is_err() {
                    return;
                }
            }
        })
    }
}
