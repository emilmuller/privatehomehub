use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{Context, Entity, Role, SharedString, Subscription, Window, div, px};
use hub_client::protocol::ai::ConversationState;
use hub_ui::{ActiveStyle, AssistantIcon, Reachable, StyledText, high};

use crate::{assistant::Assistant, page};

/// Whether the AI is busy or needs somebody, for a title bar. Nothing when it rests. It does not say with what, because Home shows it and
/// anybody in the room can read that.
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
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        let has_room = window.viewport_size().width >= px(960.);
        let at_hand = self.assistant.read(cx).lists().at_hand().map(|conversation| {
            let is_waiting = conversation.state == ConversationState::Waiting;
            let words = if is_waiting { "The assistant has a question" } else { "The assistant is working" };
            (conversation.id, SharedString::from(words), is_waiting)
        });
        div().children(at_hand.map(|(id, words, is_waiting)| {
            let hint = words.clone();
            div()
                .id("at-hand")
                .role(Role::Button)
                .aria_label(words.clone())
                .flex()
                .items_center()
                .gap(px(8.))
                .h(high(30.))
                .px(px(9.))
                .rounded(style.metrics.control_radius)
                .hover(|this| this.bg(c.subtle_hover))
                .active(|this| this.bg(c.subtle_pressed))
                .tooltip(move |window, cx| Tooltip::new(hint.clone()).build(window, cx))
                .reachable(cx)
                .on_click(move |_, _, cx| page::show(id, cx))
                .child(AssistantIcon::new("at-hand-light", px(14.)).working(!is_waiting))
                // Somebody has to do something about a question.
                .when(is_waiting && has_room, |this| this.child(div().text_body(&style).child("Question")))
        }))
    }
}
