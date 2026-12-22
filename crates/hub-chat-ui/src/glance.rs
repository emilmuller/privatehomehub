//! What Home shows of the AI: a field to ask something right there, and what it is busy with.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{Context, Entity, Subscription, Window, div, px};
use hub_app::{go_to, keep};
use hub_client::protocol::ai::ConversationState;
use hub_ui::{ActiveStyle, Field, Light, StyledText};

use crate::{ASSISTANT, page::Assistant};

pub struct Glance {
    text: Entity<InputState>,
    /// The page itself, which knows everything already and keeps up to date.
    assistant: Entity<Assistant>,
    _changes: [Subscription; 2],
}

impl Glance {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let assistant = keep(cx, Assistant::new);
        let text = cx.new(|cx| InputState::new(window, cx).placeholder("Ask anything"));
        let changes = [
            cx.observe(&assistant, |_, _, cx| cx.notify()),
            cx.subscribe_in(&text, window, |this, text, event, window, cx| {
                let InputEvent::PressEnter { .. } = event else { return };
                let words = text.read(cx).value().trim().to_owned();
                if words.is_empty() {
                    return;
                }
                text.update(cx, |text, cx| text.set_value("", window, cx));
                if this.assistant.read(cx).is_ready() {
                    this.assistant.update(cx, |assistant, cx| assistant.ask(words, cx));
                }
                go_to(ASSISTANT.id, cx);
            }),
        ];
        Self { text, assistant, _changes: changes }
    }
}

impl Render for Glance {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let at_hand = self.assistant.read(cx).at_hand();
        let is_working = at_hand.is_some_and(|conversation| conversation.state == ConversationState::Working);
        let words = match at_hand.map(|conversation| (conversation.state, conversation.title.trim())) {
            Some((ConversationState::Waiting, "")) => "It has a question for you".to_owned(),
            Some((ConversationState::Waiting, title)) => format!("Needs you: {title}"),
            Some((_, "")) => "Working on something".to_owned(),
            Some((_, title)) => format!("Working on: {title}"),
            None => "It works on when you are away".to_owned(),
        };
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(
                // The tile around it leads to the page. A click in here is for writing.
                div()
                    .id("ask")
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(Field::new(&self.text, "Ask the AI").bare()),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(9.))
                    .text_caption(&style)
                    .children(at_hand.map(|_| Light::new("at-hand", px(12.)).working(is_working)))
                    .child(div().flex_1().min_w_0().truncate().child(words)),
            )
    }
}
