//! What the AI wants somebody to know: a message in the chat with it, and a card for whoever is somewhere else.

use std::rc::Rc;

use gpui_kit::{App, Context, SharedString, Window};
use hub_app::{About, Account, HomeAssistant, Nudge, Says, failure, go_to_and, line, nudge, online, take_back};
use hub_client::protocol::ai::Notification;
use uuid::Uuid;

use crate::{ASSISTANT, page::Assistant};

/// The beginning of a text without its formatting, for three lines.
///
/// It ends with a whole word. `text_ellipsis` counts letters as if every line was full to the end, so with long words
/// its dots can end up outside the card.
pub fn beginning(text: &str) -> SharedString {
    const SHOWN: usize = 88;
    let words =
        text.split_whitespace().map(|word| word.trim_matches(['*', '_', '`', '#'])).filter(|word| !word.is_empty());
    let plain = words.collect::<Vec<_>>().join(" ").replace("**", "");
    let Some((end, _)) = plain.char_indices().nth(SHOWN) else { return plain.into() };
    let end = plain[..end].rfind(' ').unwrap_or(end);
    format!("{}…", plain[..end].trim_end_matches([',', ';', ':', '.'])).into()
}

fn card(id: Uuid) -> SharedString {
    format!("news-{id}").into()
}

impl Assistant {
    pub(crate) fn load_news(&mut self, cx: &mut Context<Self>) {
        let ai = Account::session(cx).ai();
        let answer = online(cx, async move { ai.notifications().await });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| match answer {
                Ok(all) => this.set_news(all, cx),
                Err(error) => drop(failure(&error, cx)),
            })
        })
        .detach();
    }

    fn set_news(&mut self, news: Vec<Notification>, cx: &mut Context<Self>) {
        if self.listens {
            let is_new = |id: Uuid| news.iter().any(|news| news.id == id && !news.read);
            for seen in self.news.iter().filter(|old| !old.read && !is_new(old.id)) {
                let id = card(seen.id);
                cx.defer(move |cx| take_back(&id, cx));
            }
        }
        self.news = news;
        self.fill(cx);
        cx.notify();
    }

    pub(crate) fn hear(&mut self, news: Notification, cx: &mut Context<Self>) {
        let id = news.id;
        if self.listens && !self.is_seen(cx) {
            self.nudge_about(&news, cx);
        }
        let mut all = std::mem::take(&mut self.news);
        all.retain(|other| other.id != id);
        all.insert(0, news);
        self.set_news(all, cx);
    }

    fn nudge_about(&self, news: &Notification, cx: &mut Context<Self>) {
        let id = news.id;
        let shown = Nudge {
            id: card(id),
            about: About::Assistant,
            // Its title says what it is about, so that is not only a name.
            says: Says {
                everything: line(news.title.clone(), beginning(&news.text)),
                ..Says::from(HomeAssistant::name(cx), "", "New message")
            },
            open: Rc::new(move |cx| {
                let open = move |window: &mut Window, cx: &mut App| {
                    Self::of(window, cx).update(cx, Self::show_all);
                };
                go_to_and(ASSISTANT.id, open, cx);
            }),
            or: None,
        };
        cx.defer(move |cx| nudge(shown, cx));
    }

    pub(crate) fn news_read(&mut self, ids: &[Uuid], cx: &mut Context<Self>) {
        let mut news = self.news.clone();
        news.iter_mut().filter(|news| ids.contains(&news.id)).for_each(|news| news.read = true);
        if news != self.news {
            self.set_news(news, cx);
        }
    }

    /// Says on all devices of the person that they have seen it.
    fn read(&mut self, ids: Vec<Uuid>, cx: &mut Context<Self>) {
        if ids.is_empty() {
            return;
        }
        self.news_read(&ids, cx);
        let ai = Account::session(cx).ai();
        let answer = online(cx, async move { ai.read_notifications(&ids).await });
        cx.spawn(async move |_, cx| {
            if let Err(error) = answer.await {
                cx.update(|cx| failure(&error, cx));
            }
        })
        .detach();
    }

    /// Whoever sees the conversation has seen what was said about it.
    pub(crate) fn read_about(&mut self, conversation: Uuid, cx: &mut Context<Self>) {
        let about = self.news.iter().filter(|news| !news.read && news.conversation == Some(conversation));
        self.read(about.map(|news| news.id).collect(), cx);
    }

    /// How much somebody has not seen yet.
    pub fn unread(&self) -> usize {
        self.news.iter().filter(|news| !news.read).count()
    }

    /// Whoever looks at the end of the chat sees all of it.
    pub(crate) fn read_all(&mut self, cx: &mut Context<Self>) {
        self.read(self.news.iter().filter(|news| !news.read).map(|news| news.id).collect(), cx);
    }
}
