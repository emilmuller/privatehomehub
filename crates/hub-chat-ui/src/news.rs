//! What the AI wants somebody to know: a message in the chat that it is about, a card on the page where people begin
//! something new, and one for whoever is somewhere else.

use std::{fs, io, path::PathBuf, rc::Rc, time::Duration};

use gpui_kit::{App, Context, SharedString};
use hub_app::{
    About, Account, HomeAssistant, Line, Nudge, Says, failure, line, nudge, nudge_all, online, open_thing_from_afar,
    own_folder, shown_in, take_back,
};
use hub_client::protocol::{
    ai::{ConversationState, Notification, handling::CameFrom},
    mail::MAIL,
    notices::{Thing, ThingKind},
};
use jiff::{SignedDuration, Timestamp};
use uuid::Uuid;

use crate::{
    assistant::{Assistant, InView},
    page,
};

/// Somebody who has read something may want to see it once more for so long.
const LATELY: SignedDuration = SignedDuration::from_hours(12);
/// Whoever opens the app to look at something has it in front of them by then, and needs no notification about it.
const CATCH_UP: Duration = Duration::from_secs(3);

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

/// The same for one that the hub knows nothing of.
fn chat_card(chat: Uuid) -> SharedString {
    format!("chat-{chat}").into()
}

fn card(id: Uuid) -> SharedString {
    format!("news-{id}").into()
}

/// What people can turn off when they do not want to hear about such things, and what one of them is called.
fn kind_of(thing: &Thing) -> (About, &'static str) {
    match thing.kind {
        ThingKind::Mail => (About::Mail, "New email"),
        _ => (About::Assistant, "New message"),
    }
}

/// Whether somebody looks at the place where it comes in.
fn is_in_view(thing: &Thing, cx: &App) -> bool {
    let section = match thing.kind {
        ThingKind::Mail => MAIL,
        _ => return false,
    };
    cx.active_window().and_then(|window| shown_in(window.window_id(), cx)).is_some_and(|shown| shown == section)
}

/// What came while nothing on this computer listened. `known` is what it has heard of since the app started, and
/// everything until `old` was there before.
fn missed(known: &[Notification], all: &[Notification], old: Timestamp) -> Vec<Uuid> {
    let is_known = |id: Uuid| known.iter().any(|known| known.id == id);
    let missed = all.iter().filter(|news| !news.read && news.created_at > old && !is_known(news.id));
    missed.map(|news| news.id).collect()
}

fn newest(all: &[Notification]) -> Timestamp {
    all.iter().map(|news| news.created_at).max().unwrap_or(Timestamp::UNIX_EPOCH)
}

/// When the newest came that this computer knew of the last time. `None` if somebody has just signed in on it, and then
/// all of it is old.
pub(crate) fn old_news(cx: &App) -> Option<Timestamp> {
    fs::read_to_string(file(cx)?).ok()?.trim().parse().ok()
}

fn keep(newest: Timestamp, cx: &App) -> io::Result<()> {
    let file = file(cx).ok_or_else(|| io::Error::other("this user has no folder for app data"))?;
    fs::write(file, newest.to_string())
}

fn file(cx: &App) -> Option<PathBuf> {
    Some(own_folder(cx)?.join("assistant-news"))
}

impl Assistant {
    pub(crate) fn load_news(&mut self, cx: &mut Context<Self>) {
        let ai = Account::session(cx).ai();
        let answer = online(cx, async move { ai.notifications().await });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| match answer {
                Ok(all) => {
                    let old = *this.old_news.get_or_insert_with(|| newest(&all));
                    let missed = missed(&this.news, &all, old);
                    this.set_news(all, cx);
                    this.tell_missed(missed, cx);
                }
                Err(error) => drop(failure(&error, cx)),
            })
        })
        .detach();
    }

    /// This computer was off, asleep or without the hub when these came. Whoever waits for an answer from somebody would
    /// otherwise wait until that person happens to look.
    fn tell_missed(&self, missed: Vec<Uuid>, cx: &mut Context<Self>) {
        if missed.is_empty() {
            return;
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(CATCH_UP).await;
            this.update(cx, |this, cx| {
                let unseen = this.news.iter().filter(|news| missed.contains(&news.id) && !news.read);
                let unseen = unseen.filter(|news| !this.is_news_seen(news, cx));
                let all: Vec<_> = unseen.map(|news| this.nudge_about(news, cx)).collect();
                cx.defer(move |cx| nudge_all(all, cx));
            })
        })
        .detach();
    }

    fn set_news(&mut self, news: Vec<Notification>, cx: &mut Context<Self>) {
        let is_new = |id: Uuid| news.iter().any(|news| news.id == id && !news.read);
        for seen in self.news.iter().filter(|old| !old.read && !is_new(old.id)) {
            let id = card(seen.id);
            cx.defer(move |cx| take_back(&id, cx));
        }
        if self.news.is_empty() || newest(&news) > newest(&self.news) {
            keep(newest(&news), cx).unwrap_or_else(|error| {
                tracing::warn!(%error, "what the AI said may come up again when the app starts the next time");
            });
        }
        self.news = news;
        self.count(cx);
        cx.notify();
    }

    pub(crate) fn hear(&mut self, news: Notification, cx: &mut Context<Self>) {
        let (id, chat) = (news.id, news.conversation);
        let is_seen = self.is_news_seen(&news, cx);
        if !is_seen {
            let shown = self.nudge_about(&news, cx);
            cx.defer(move |cx| nudge(shown, cx));
        }
        let mut all = std::mem::take(&mut self.news);
        all.retain(|other| other.id != id);
        all.insert(0, news);
        self.set_news(all, cx);
        if let Some(chat) = chat.filter(|_| is_seen) {
            self.read_about(chat, cx);
        }
    }

    fn nudge_about(&self, news: &Notification, cx: &App) -> Nudge {
        // Its title says what it is about, so that is not only a name.
        let everything = line(news.title.clone(), beginning(&news.text));
        if let Some(CameFrom { thing, from }) = news.about.clone() {
            let (about, what) = kind_of(&thing);
            return Nudge {
                id: card(news.id),
                about,
                says: Says { everything, ..Says::from(from, "", what) },
                thing: Some(thing.clone()),
                open: Rc::new(move |cx| open_thing_from_afar(&thing, cx)),
                or: None,
            };
        }
        self.nudge_with(card(news.id), news.conversation, everything, cx)
    }

    /// Somebody has closed this chat so recently that the hub thinks they still see it, and says nothing.
    pub(crate) fn nudge_about_chat(&self, chat: Uuid, cx: &mut Context<Self>) {
        let title = self.title_of(chat).unwrap_or_else(|| HomeAssistant::name(cx));
        let shown = self.nudge_with(chat_card(chat), Some(chat), line(title, self.what_is_new_in(Some(chat))), cx);
        cx.defer(move |cx| nudge(shown, cx));
    }

    fn nudge_with(&self, id: SharedString, about: Option<Uuid>, everything: Line, cx: &App) -> Nudge {
        Nudge {
            id,
            about: About::Assistant,
            says: Says { everything, ..Says::from(HomeAssistant::name(cx), "", self.what_is_new_in(about)) },
            open: Rc::new(move |cx| match about {
                Some(about) => page::show(about, cx),
                None => page::begin(None, cx),
            }),
            or: None,
            thing: about.map(|about| Thing::new(ThingKind::Chat, about)),
        }
    }

    /// Whoever reads nothing else should still know that the AI cannot go on without them.
    fn what_is_new_in(&self, chat: Option<Uuid>) -> &'static str {
        let chat = chat.and_then(|id| self.conversation(id));
        let asks = chat.is_some_and(|chat| chat.state == ConversationState::Waiting);
        if asks { "New question" } else { "New message" }
    }

    fn is_news_seen(&self, news: &Notification, cx: &App) -> bool {
        let is_open = news.conversation.is_some_and(|about| self.is_seen(InView::Chat(about), cx));
        // Whoever sees it come needs to hear no more than that, unless something was done about it.
        let comes_in_view =
            news.conversation.is_none() && news.about.as_ref().is_some_and(|about| is_in_view(&about.thing, cx));
        is_open || comes_in_view || self.is_seen(InView::News, cx)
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
        cx.defer(move |cx| take_back(&chat_card(conversation), cx));
        let about = self.news.iter().filter(|news| !news.read && news.conversation == Some(conversation));
        self.read(about.map(|news| news.id).collect(), cx);
    }

    /// Whoever sees what came in has seen what was said about it.
    pub fn read_about_thing(&mut self, thing: &Thing, cx: &mut Context<Self>) {
        let is_it = |news: &&Notification| news.about.as_ref().is_some_and(|about| about.thing == *thing);
        let about = self.news.iter().filter(|news| !news.read).filter(is_it);
        self.read(about.map(|news| news.id).collect(), cx);
    }

    /// Whoever sees these cards has read what is on them. What is about no chat stands nowhere else, so it goes with them.
    pub(crate) fn read_these(&mut self, ids: &[Uuid], cx: &mut Context<Self>) {
        let is_seen = |news: &&Notification| ids.contains(&news.id) || news.conversation.is_none();
        let new = self.news.iter().filter(|news| !news.read).filter(is_seen);
        self.read(new.map(|news| news.id).collect(), cx);
    }

    /// What it said by itself lately, for whoever begins something new.
    pub(crate) fn latest_news(&self) -> impl Iterator<Item = &Notification> {
        const MOST: usize = 5;
        let since = Timestamp::now() - LATELY;
        self.news.iter().filter(move |news| !news.repeats && (!news.read || news.created_at > since)).take(MOST)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn news(id: u128, at: i64, read: bool) -> Notification {
        Notification {
            id: Uuid::from_u128(id),
            title: "I need an answer from you".into(),
            text: "Which day suits you?".into(),
            urgent: true,
            conversation: None,
            repeats: true,
            about: None,
            created_at: Timestamp::from_second(at).unwrap(),
            read,
        }
    }

    #[test]
    fn what_came_while_the_computer_was_off_is_told_once() {
        let all = [news(4, 40, false), news(3, 30, true), news(2, 20, false), news(1, 10, false)];
        let missed = |known: &[Notification], old| missed(known, &all, Timestamp::from_second(old).unwrap());
        assert_eq!(missed(&[], 10), [4, 2].map(Uuid::from_u128), "whatever they have read somewhere else is no news");
        assert_eq!(missed(&all[..1], 10), [Uuid::from_u128(2)], "it was heard after something older had been missed");
        assert!(missed(&[], newest(&all).as_second()).is_empty(), "they have just signed in, or were told already");
    }
}
