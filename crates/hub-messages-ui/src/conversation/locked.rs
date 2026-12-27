//! A chat that a child has no permission for yet. It can write, but nothing leaves or comes in before somebody who manages
//! the child allows everyone in it.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, SharedString, div, px};
use hub_app::{Account, AskHub, failure};
use hub_ui::{Button, Icon, Notice, Tone};
use hub_views::chat::locked;

use super::Conversation;

/// How it stands with the request that the child made here.
#[derive(Default, PartialEq)]
pub(super) enum Asking {
    #[default]
    NotYet,
    Now,
    Done,
    Failed(SharedString),
}

impl Conversation {
    /// Why nothing goes on here. The hub has asked by itself. The button is for after a no, or for a child who has canceled
    /// the request.
    pub(super) fn locked(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let words = locked(self.chat.as_deref()?)?;
        let words = if let Asking::Failed(why) = &self.asking { why.clone() } else { words.into() };
        let is_done = self.asking == Asking::Done;
        let ask = Button::new("ask-permission", if is_done { "Request sent" } else { "Ask again" })
            .icon(if is_done { Icon::Check } else { Icon::Shield })
            .busy(self.asking == Asking::Now)
            .disabled(is_done)
            .on_click(cx.listener(|this, _, _, cx| this.ask_for_permission(cx)));
        let ask = div().flex().pt(px(8.)).child(ask);
        Some(div().pb(px(10.)).child(Notice::new(Tone::Info, words).child(ask)).into_any_element())
    }

    fn ask_for_permission(&mut self, cx: &mut Context<Self>) {
        let Some(people) = self.chat.as_deref().and_then(|chat| chat.locked.clone()) else { return };
        self.asking = Asking::Now;
        let session = Account::session(cx);
        cx.ask(async move { session.ask_for_contacts(&people).await }, |this, answer, cx| {
            this.asking = match answer {
                Ok(()) => Asking::Done,
                Err(error) => Asking::Failed(failure(&error, cx)),
            };
            cx.notify();
        })
        .detach();
        cx.notify();
    }
}
