//! Asks what should happen to the user's own things when somebody else starts to use this computer too.

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Window, div, px};
use hub_app::Account;
use hub_ui::{ActiveStyle, Button, StyledText, close_dialog, dialog_buttons, open_dialog, switch};

use crate::remember;

struct Share {
    asks: bool,
    done: Option<Box<dyn FnOnce(&mut App)>>,
}

/// `done` runs once the user has decided to go on.
pub fn ask(done: impl FnOnce(&mut App) + 'static, window: &mut Window, cx: &mut App) {
    let share = |_: &mut Window, cx: &mut App| cx.new(|_| Share { asks: true, done: Some(Box::new(done)) });
    open_dialog("Share this computer", px(440.), share, window, cx);
}

impl Share {
    fn go_on(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        close_dialog(window, cx);
        let Some(done) = self.done.take() else { return };
        let saved = remember::set_stays(&Account::session(cx), !self.asks, cx);
        cx.spawn(async move |_, cx| {
            saved.await;
            cx.update(done)
        })
        .detach();
    }
}

impl Render for Share {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let words = "Everybody who uses this computer gets their own place in the app. You can switch any time from \
                     your name in the corner.";
        let toggle = cx.listener(|this, asks: &bool, _, cx| {
            this.asks = *asks;
            cx.notify();
        });
        let hint = if self.asks {
            "Nobody else here can open what is yours."
        } else {
            "Anybody who uses this computer can open what is yours, with one click."
        };
        div()
            .flex()
            .flex_col()
            .gap(px(20.))
            .child(div().text_body(&style).text_color(style.colors.text_secondary).child(words))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(switch(
                        "asks",
                        "Ask for my password when I come back",
                        self.asks,
                        cx,
                        move |asks, window, cx| {
                            toggle(&asks, window, cx);
                        },
                    ))
                    .child(div().pl(px(54.)).text_caption(&style).child(hint)),
            )
            .child(dialog_buttons(
                Button::new("go-on", "Continue")
                    .primary()
                    .on_click(cx.listener(|this, _, window, cx| this.go_on(window, cx))),
                Button::new("cancel", "Cancel").on_click(|_, window, cx| close_dialog(window, cx)),
                None,
                cx,
            ))
    }
}
