//! What somebody sees who isn't signed in. No names, no pictures, no name of the home, and no field for a username, so
//! there is nothing to find out by trying.

use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, SharedString, Window, div, px};
use hub_ui::{ActiveStyle, AssistantIcon, Button, Card, Icon, StyledText};

type GoOn = Rc<dyn Fn(SharedString, &mut Window, &mut App)>;

pub struct SignIn {
    go_on: GoOn,
}

impl SignIn {
    pub fn new(go_on: impl Fn(SharedString, &mut Window, &mut App) + 'static) -> Self {
        Self { go_on: Rc::new(go_on) }
    }

    fn way(&self, id: &'static str, icon: Icon, name: &'static str) -> Button {
        let go_on = self.go_on.clone();
        Button::new(id, name).icon(icon).large().wide().on_click(move |_, window, cx| go_on(id.into(), window, cx))
    }
}

impl Render for SignIn {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let note = "When you close this tab, you are signed out and nothing stays on this computer.";
        let card = Card::new()
            .child(div().flex().justify_center().child(AssistantIcon::new("light", px(72.))))
            .child(div().flex().justify_center().text_title(&style).child("Sign in to your home"))
            .child(self.way("passkey", Icon::Key, "Use a passkey").primary())
            .child(self.way("device", Icon::Devices, "Approve on another device"))
            .child(div().text_note(&style).child(note));
        div().size_full().flex().items_center().justify_center().p(px(16.)).child(div().w(px(380.)).child(card))
    }
}
