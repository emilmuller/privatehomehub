//! What Home shows: whoever is waiting for an answer.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Entity, FontWeight, Subscription, Window, div, px};
use hub_client::messenger::{Body, ChatView};
use hub_ui::{ActiveStyle, StyledText, badge};

use crate::{
    chats::Chats,
    faces::{face, others},
    rows::{first_name, in_short},
};

pub struct Glance {
    chats: Entity<Chats>,
    _changes: Subscription,
}

impl Glance {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let chats = Chats::of(cx);
        let changes = cx.observe(&chats, |_, _, cx| cx.notify());
        Self { chats, _changes: changes }
    }
}

/// The last thing somebody said, with who it was.
pub fn last_words(chat: &ChatView) -> Option<String> {
    let last = chat.messages.iter().rfind(|message| !matches!(message.body, Body::Event(_)))?;
    let words = in_short(last);
    Some(match (last.is_mine, others(chat).count()) {
        (true, _) => format!("You: {words}"),
        (_, 2..) => format!("{}: {words}", first_name(&last.name)),
        _ if last.is_ai => format!("{}: {words}", last.name),
        _ => words,
    })
}

impl Render for Glance {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let view = self.chats.read(cx).view().clone();
        // Unread ones first, then the newest.
        let mut chats: Vec<_> = view.chats.iter().filter(|chat| !chat.gone).collect();
        chats.sort_by_key(|chat| chat.unread == 0);
        let lines: Vec<AnyElement> = chats
            .into_iter()
            .take(2)
            .map(|chat| {
                let words = last_words(chat).unwrap_or_else(|| "Nothing said yet".into());
                div()
                    .flex()
                    .items_center()
                    .gap(px(11.))
                    .child(face(chat, px(32.), cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .text_body(&style)
                                    .line_height(px(18.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .truncate()
                                    .child(chat.title.clone()),
                            )
                            .child(div().text_caption(&style).truncate().child(words)),
                    )
                    .when(chat.unread > 0, |this| this.child(badge(chat.unread, &style)))
                    .into_any_element()
            })
            .collect();
        let is_empty = lines.is_empty();
        div().flex().flex_col().gap(px(9.)).children(lines).when(is_empty, |this| {
            this.child(div().text_subtitle(&style).child("Say hello"))
                .child(div().text_caption(&style).child("Write to somebody at home"))
        })
    }
}
