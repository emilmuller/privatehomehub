use gpui_kit::prelude::*;
use gpui_kit::{Context, Entity, Subscription, Window, div, px};
use hub_app::go_to;
use hub_client::protocol::ai::ConversationState;
use hub_ui::{ActiveStyle, Light, StyledText};

use crate::{ASSISTANT, page::Assistant};

/// What the AI is busy with, or what it needs somebody for. Nothing when it rests.
pub struct AtHand {
    /// The one that listens, which knows everything already and keeps up to date.
    assistant: Entity<Assistant>,
    _changes: Subscription,
}

impl AtHand {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let assistant = Assistant::listening(cx);
        let changes = cx.observe(&assistant, |_, _, cx| cx.notify());
        Self { assistant, _changes: changes }
    }
}

impl Render for AtHand {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        let at_hand = self.assistant.read(cx).at_hand().map(|conversation| {
            let title = conversation.title.trim();
            let words = match (conversation.state, title) {
                (ConversationState::Waiting, "") => "Your assistant has a question for you".to_owned(),
                (ConversationState::Waiting, title) => format!("Your assistant needs you: {title}"),
                (_, "") => "Your assistant is working on something".to_owned(),
                (_, title) => format!("Your assistant is working on: {title}"),
            };
            (words, conversation.state == ConversationState::Working)
        });
        div().children(at_hand.map(|(words, is_working)| {
            div()
                .id("at-hand")
                .flex()
                .items_center()
                .gap(px(10.))
                .px(px(8.))
                .py(px(4.))
                .mx(px(-8.))
                .rounded(style.metrics.control_radius)
                .hover(|this| this.bg(c.subtle_hover))
                .on_click(|_, _, cx| go_to(ASSISTANT.id, cx))
                .child(Light::new("at-hand-light", px(12.)).working(is_working))
                .child(div().flex_1().min_w_0().truncate().text_body(&style).child(words))
        }))
    }
}
