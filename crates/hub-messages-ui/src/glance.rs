//! What Home shows: whoever is waiting for an answer.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Entity, FontWeight, Subscription, Window, div, px};
use hub_app::go_to;
use hub_client::messenger::{Body, ChatView};
use hub_ui::{ActiveStyle, StyledText, Tile, badge, glance};

use crate::{
    MESSAGES,
    chats::Chats,
    faces::{face, others},
    page::open_apart,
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
    // A call belongs to everybody who was in it.
    if matches!(last.body, Body::Call { .. }) {
        return Some(words);
    }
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
        let c = &style.colors;
        let view = self.chats.read(cx).view().clone();
        // Unread ones first, then the newest.
        let mut chats: Vec<_> = view.chats.iter().filter(|chat| !chat.gone).collect();
        chats.sort_by_key(|chat| chat.unread == 0);
        let is_new = chats.first().is_some_and(|chat| chat.unread > 0);
        let lines: Vec<AnyElement> = chats
            .into_iter()
            .take(2)
            .map(|chat| {
                let words = last_words(chat).unwrap_or_else(|| "Nothing said yet".into());
                let id = chat.id;
                Tile::new(("chat", id.as_u64_pair().1), format!("{}. {words}", chat.title), move |_, _, cx| {
                    open_apart(id, cx);
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(12.))
                        .child(face(chat, px(36.), cx))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    div()
                                        .text_body(&style)
                                        .when(chat.unread > 0, |this| this.font_weight(FontWeight::SEMIBOLD))
                                        .truncate()
                                        .child(chat.title.clone()),
                                )
                                .child(div().text_body(&style).text_color(c.text_secondary).truncate().child(words)),
                        )
                        .when(chat.unread > 0, |this| this.child(badge(chat.unread, &style))),
                )
                .into_any_element()
            })
            .collect();
        let is_empty = lines.is_empty();
        glance(if is_new { "New for you" } else { "Conversations" }, cx).children(lines).when(is_empty, |this| {
            this.child(
                Tile::new("say-hello", "Say hello", |_, _, cx| go_to(MESSAGES.id, cx))
                    .child(div().text_body(&style).child("Say hello"))
                    .child(div().text_body(&style).text_color(c.text_secondary).child("Write to somebody at home")),
            )
        })
    }
}
