//! What somebody lets the AI do on this computer, in the settings.

use std::io;

use gpui_kit::prelude::*;
use gpui_kit::{AnyView, App, Context, SharedString, Window, div, px};
use hub_local::Folders;
use hub_ui::{ActiveStyle, Card, Icon, Notice, Tone, on_off, row, smooth};

use super::Hands;
use crate::computers::SHARE;

const EVERY_CHAT: &str = "Use in every chat";

struct Settings {
    trouble: Option<SharedString>,
}

pub fn settings(cx: &mut App) -> Option<AnyView> {
    Some(cx.new(|_| Settings { trouble: None }).into())
}

impl Settings {
    fn change(&mut self, act: impl FnOnce(&Folders) -> io::Result<()>, cx: &mut Context<Self>) {
        let folders = Hands::of_the_ai(cx).read(cx).folders.clone();
        let trouble = act(&folders).err();
        self.trouble = trouble.map(|error| format!("Couldn't save this setting: {error}").into());
        cx.notify();
    }
}

impl Render for Settings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let color = cx.style().colors.text_secondary;
        let folders = Hands::of_the_ai(cx).read(cx).folders.clone();
        let this = cx.weak_entity();
        let every_chat = on_off("every-chat", EVERY_CHAT, folders.is_for_every_chat(), cx, move |is_on, _, cx| {
            let _ = this.update(cx, |this, cx| this.change(|folders| folders.let_every_chat(is_on), cx));
        });
        let this = cx.weak_entity();
        let share = on_off("share", SHARE, folders.is_shared(), cx, move |is_on, _, cx| {
            let _ = this.update(cx, |this, cx| this.change(|folders| folders.share(is_on), cx));
        });
        let every_chat_words = "Create files and run Python in any chat, in a separate folder for each. The assistant \
                                asks before it runs a command that changes something.";
        let share_words = "Choose folders on this computer from any device you're signed in to, and let the assistant \
                           work in them.";
        let front = |icon: Icon| icon.size(px(24.)).text_color(color);
        let every_chat =
            row(front(Icon::Assistant), EVERY_CHAT, every_chat_words, vec![every_chat.into_any_element()], true, cx);
        let share = row(front(Icon::Laptop), SHARE, share_words, vec![share.into_any_element()], false, cx);
        let trouble = self.trouble.clone().map(|words| Notice::new(Tone::Critical, words));
        div()
            .child(smooth("trouble").in_gap(px(10.)).children(trouble))
            .child(Card::new().flush().child(every_chat).child(share))
    }
}
