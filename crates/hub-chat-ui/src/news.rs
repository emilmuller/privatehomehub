//! What the AI wants somebody to know: a card that appears wherever they are, and a list in the assistant for whoever
//! was away.

use std::{rc::Rc, time::Duration};

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, SharedString, Window, div, px};
use hub_app::{Account, Nudge, failure, go_to_and, nudge, online, set_badge, take_back, words::ago};
use hub_client::protocol::ai::Notification;
use hub_ui::{ActiveStyle, Button, Icon, StyledText};
use uuid::Uuid;

use crate::{ASSISTANT, page::Assistant};

/// More would push the conversations out of view. The others have a light in the list.
const MOST: usize = 2;

/// The beginning of a text without its formatting, for three lines.
///
/// It ends with a whole word. `text_ellipsis` counts letters as if every line was full to the end, so with long words
/// its dots can end up outside the card.
fn beginning(text: &str) -> SharedString {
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
                Ok(all) => this.set_news(all.into_iter().filter(|news| !news.read).collect(), cx),
                Err(error) => drop(failure(&error, cx)),
            })
        })
        .detach();
    }

    fn set_news(&mut self, news: Vec<Notification>, cx: &mut Context<Self>) {
        if self.listens {
            for gone in self.news.iter().filter(|old| news.iter().all(|new| new.id != old.id)) {
                let id = card(gone.id);
                cx.defer(move |cx| take_back(&id, cx));
            }
            set_badge(ASSISTANT.id, news.len(), cx);
        }
        self.news = news;
        cx.notify();
    }

    pub(crate) fn hear(&mut self, news: Notification, cx: &mut Context<Self>) {
        let id = news.id;
        if self.listens {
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
            icon: Icon::Sparkle,
            color: None,
            title: news.title.clone().into(),
            words: {
                let text = beginning(&news.text);
                Rc::new(move || text.clone())
            },
            stays: Duration::from_secs(if news.urgent { 600 } else { 20 }),
            open: Rc::new(move |cx| {
                let open = move |window: &mut Window, cx: &mut App| {
                    Self::of(window, cx).update(cx, |this, cx| this.open_news(id, cx));
                };
                go_to_and(ASSISTANT.id, open, cx);
            }),
            or: None,
        };
        cx.defer(move |cx| nudge(shown, cx));
    }

    pub(crate) fn news_read(&mut self, ids: &[Uuid], cx: &mut Context<Self>) {
        if self.news.iter().any(|news| ids.contains(&news.id)) {
            let left = self.news.iter().filter(|news| !ids.contains(&news.id)).cloned().collect();
            self.set_news(left, cx);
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
        let about = self.news.iter().filter(|news| news.conversation == Some(conversation));
        self.read(about.map(|news| news.id).collect(), cx);
    }

    fn open_news(&mut self, id: Uuid, cx: &mut Context<Self>) {
        let Some(news) = self.news.iter().find(|news| news.id == id) else { return };
        match news.conversation {
            Some(conversation) => self.show(conversation, cx),
            None => self.read(vec![id], cx),
        }
    }

    /// Whether something about this conversation was not seen yet.
    pub(crate) fn has_news(&self, conversation: Uuid) -> bool {
        self.news.iter().any(|news| news.conversation == Some(conversation))
    }

    /// Above the conversations.
    pub(crate) fn news_list(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        self.news.iter().take(MOST).map(|news| self.one_news(news, cx).into_any_element()).collect()
    }

    fn one_news(&self, news: &Notification, cx: &Context<Self>) -> impl IntoElement + use<> {
        let style = cx.style();
        let c = &style.colors;
        let id = news.id;
        let group = SharedString::from(format!("one-news-{id}"));
        div()
            .id(("news", id.as_u64_pair().1))
            .group(group.clone())
            .relative()
            .flex()
            .flex_col()
            .gap(px(2.))
            .mb(px(4.))
            .px(px(12.))
            .py(px(10.))
            .rounded(style.metrics.control_radius + px(2.))
            .border_1()
            .border_color(c.selected_border)
            .bg(c.selected)
            .cursor_pointer()
            .hover(|this| this.border_color(c.accent_text.opacity(0.6)))
            .on_click(cx.listener(move |this, _, _, cx| this.open_news(id, cx)))
            .child(div().text_body(&style).text_strong(&style).line_clamp(2).text_ellipsis().child(news.title.clone()))
            .child(div().text_caption(&style).text_color(c.text_secondary).line_clamp(3).child(beginning(&news.text)))
            .child(div().pt(px(2.)).text_caption(&style).text_color(c.text_tertiary).child(ago(news.created_at)))
            .child(
                div()
                    .absolute()
                    .top(px(4.))
                    .right(px(4.))
                    .opacity(0.)
                    .group_hover(group, |this| this.opacity(1.))
                    .child(div().rounded(px(6.)).bg(c.flyout).child(
                        Button::icon_only(("seen", id.as_u64_pair().1), Icon::Check, "Seen").on_click(cx.listener(
                            move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.read(vec![id], cx);
                            },
                        )),
                    )),
            )
    }
}
