//! The assistant in a small window over whatever program somebody uses. It opens above the field on the taskbar, or where
//! somebody asked something in another small window.

use gpui_kit::base::input::Escape;
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, Window, px, size};
use hub_app::Account;
use hub_chat_ui::{PANEL, PANEL_RADIUS, Page, panel};
use hub_ui::{Follows, Style};

use crate::{
    desk,
    floating::{self, Stand},
    single::Ask,
};

/// Which one of the [`floating`] windows it is.
const KIND: &str = "assistant";

/// Opens it, or closes it again.
pub fn open(cx: &mut App) {
    open_at(Stand::Over, cx);
}

/// The same right above something, such as the field on the taskbar.
pub fn open_at(stand: Stand, cx: &mut App) {
    if !Account::is_in(cx) {
        return desk::does(Ask::Assistant, cx);
    }
    show(stand, None, cx);
}

/// Answers this in place of the other small window that somebody asked it in.
pub fn answer(question: String, other: &'static str, cx: &mut App) {
    floating::close_kind(KIND, cx);
    show(Stand::InPlaceOf(other), Some(question), cx);
}

fn show(stand: Stand, question: Option<String>, cx: &mut App) {
    let make = |_, window: &mut Window, cx: &mut Context<AssistantPanel>| AssistantPanel {
        page: cx.new(|cx| panel(question, window, cx)),
        _follows: Style::follow_system(window, cx),
    };
    floating::toggle_at(KIND, stand, size(px(PANEL.0), px(PANEL.1)), make, cx);
}

struct AssistantPanel {
    page: Entity<Page>,
    _follows: Follows,
}

impl Render for AssistantPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        floating::card_with(PANEL_RADIUS, size(px(PANEL.0), px(PANEL.1)), cx)
            .on_action(cx.listener(|_, _: &Escape, window, cx| floating::close(KIND, window, cx)))
            .child(self.page.clone())
    }
}
