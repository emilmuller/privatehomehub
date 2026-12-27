//! What speaks against a mail, above its words.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, div, px};
use hub_client::protocol::mail::{Change, Doubt, FolderRole, Mail};
use hub_ui::{Button, Icon, Kind, Notice, Tone};
use hub_views::mail;

use super::{Reading, Wants};

impl Reading {
    pub(super) fn warning(&self, mail: &Mail, turn: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (title, text) = mail::warning(mail)?;
        let is_grave = mail.doubts.iter().any(Doubt::is_grave);
        let does = |id: &'static str, name: &'static str, change: Change, cx: &mut Context<Self>| {
            Button::new((id, turn), name).on_click(cx.listener(move |_, _, _, cx| cx.emit(Wants::Change(change))))
        };
        let deeds = div()
            .flex()
            .flex_wrap()
            .gap(px(8.))
            .pt(px(8.))
            .when(is_grave, |this| {
                let spam = does("doubt-spam", "Mark as spam", Change::Move(FolderRole::Spam), cx);
                this.child(spam.icon(Icon::Named("not-allowed")))
            })
            .child(does("doubt-fine", "Mark as safe", Change::Vouch(true), cx).kind(Kind::Subtle));
        let tone = if is_grave { Tone::Critical } else { Tone::Caution };
        Some(Notice::new(tone, title).text(text).child(deeds).into_any_element())
    }
}
