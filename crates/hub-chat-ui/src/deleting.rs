//! Deleting a chat from which the assistant remembers something. Whoever deletes it sees what that is, and decides whether
//! it goes too.

use gpui_kit::prelude::*;
use gpui_kit::{Context, Entity, FocusHandle, SharedString, Window, div, px};
use hub_client::protocol::wiki::WikiMemo;
use hub_ui::{
    ActiveStyle, Asked, Button, CARD_EDGE, Card, CheckBox, LineAbove, StyledText, close_dialog, dialog_buttons,
    dialog_content_above, open_dialog,
};
use hub_views::wiki::used_in;
use uuid::Uuid;

use crate::assistant::Assistant;

struct Deleting {
    assistant: Entity<Assistant>,
    chat: Uuid,
    title: SharedString,
    memories: Vec<WikiMemo>,
    with_memories: bool,
    focus: FocusHandle,
}

/// Asks what becomes of these memories.
pub fn ask(chat: Uuid, title: SharedString, memories: Vec<WikiMemo>, window: &mut Window, cx: &mut Context<Assistant>) {
    let assistant = cx.entity();
    let make = move |_: &mut Window, cx: &mut gpui_kit::App| {
        let view =
            cx.new(|cx| Deleting { assistant, chat, title, memories, with_memories: false, focus: cx.focus_handle() });
        let focus = view.read(cx).focus.clone();
        Asked::focused(view, focus)
    };
    open_dialog("Delete chat", px(460.), make, window, cx);
}

impl Render for Deleting {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        /// The words above, the box to tick and what is between them.
        const AROUND: gpui_kit::Pixels = px(130.);
        let style = cx.style();
        let is_one = self.memories.len() == 1;
        let rows = self.memories.iter().enumerate().map(|(at, memo)| {
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .px(CARD_EDGE)
                .py(px(10.))
                .when(at > 0, |this| this.line_above(&style))
                .child(div().text_body(&style).child(memo.text.clone()))
                .children(used_in(memo).map(|pages| div().text_caption(&style).child(pages)))
        });
        let list = Card::new().flush().children(rows);
        let (label, about) = match is_one {
            true => ("Delete this memory too", "It's also removed from pages and tables."),
            false => ("Delete these memories too", "They're also removed from pages and tables."),
        };
        let this = cx.weak_entity();
        let too = CheckBox::new("with-memories", label, self.with_memories, move |is_on, _, cx| {
            let _ = this.update(cx, |this, cx| {
                this.with_memories = is_on;
                cx.notify();
            });
        });
        let delete = Button::new("delete", "Delete").primary().on_click(cx.listener(|this, _, window, cx| {
            let (chat, with_memories) = (this.chat, this.with_memories);
            this.assistant.update(cx, |assistant, cx| assistant.delete(chat, with_memories, cx));
            close_dialog(window, cx);
        }));
        let cancel = Button::new("cancel", "Cancel").on_click(|_, window, cx| close_dialog(window, cx));
        div()
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(div().text_body(&style).child(format!("Your assistant remembers this from “{}”:", self.title)))
            .child(dialog_content_above(AROUND, list, window, cx))
            .child(too.about(about))
            .child(dialog_buttons(delete, cancel, None, cx))
    }
}
