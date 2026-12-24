//! Asks what should happen to the user's own things when somebody else starts to use this computer too.

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, Focusable, Window, div, px};
use hub_app::Account;
use hub_ui::{ActiveStyle, Button, Segmented, StyledText, close_dialog, dialog_buttons, open_dialog, smooth};

use crate::{
    code::ChooseCode,
    remember::{self, WayIn},
};

struct Share {
    way_in: WayIn,
    /// Asks for the code, once they want one.
    choose: Option<Entity<ChooseCode>>,
    done: Option<Box<dyn FnOnce(&mut App)>>,
}

/// `done` runs once the user has decided to go on.
pub fn ask(done: impl FnOnce(&mut App) + 'static, window: &mut Window, cx: &mut App) {
    let share = |_: &mut Window, cx: &mut App| {
        cx.new(|_| Share { way_in: WayIn::Code, choose: None, done: Some(Box::new(done)) })
    };
    open_dialog("Share this computer", px(440.), share, window, cx);
}

impl Share {
    fn go_on(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.way_in != WayIn::Code || Account::session(cx).has_code() {
            return self.finish(window, cx);
        }
        let choose = cx.new(|cx| ChooseCode::new(Account::session(cx), window, cx));
        cx.subscribe_in(&choose, window, |this, _, _, window, cx| this.finish(window, cx)).detach();
        choose.focus_handle(cx).focus(window, cx);
        self.choose = Some(choose);
        cx.notify();
    }

    fn finish(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        close_dialog(window, cx);
        let Some(done) = self.done.take() else { return };
        let saved = remember::set_way_in(&Account::session(cx), self.way_in, cx);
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
        let words = match self.choose {
            Some(_) => "Choose a code that lets you in on this computer.",
            None => {
                "Everybody who uses this computer gets their own place in the app. You can switch any time from your \
                 name in the corner."
            }
        };
        let pick = cx.listener(|this, index: &usize, _, cx| {
            this.way_in = WayIn::ALL[*index];
            cx.notify();
        });
        let question = match &self.choose {
            Some(choose) => div().child(choose.clone()),
            None => div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(div().text_label(&style).child("When I come back I get in with"))
                .child(div().flex().child(Segmented::new(
                    "way-in",
                    WayIn::NAMES,
                    self.way_in.position(),
                    move |index, window, cx| pick(&index, window, cx),
                )))
                .child(div().text_caption(&style).child(self.way_in.words())),
        };
        let go_on = self.choose.is_none().then(|| {
            Button::new("go-on", "Continue")
                .primary()
                .on_click(cx.listener(|this, _, window, cx| this.go_on(window, cx)))
        });
        let cancel = Button::new("cancel", "Cancel").on_click(|_, window, cx| close_dialog(window, cx));
        div()
            .flex()
            .flex_col()
            .gap(px(20.))
            .child(div().text_body(&style).text_color(style.colors.text_secondary).child(words))
            .child(smooth("question").child(question))
            .child(match go_on {
                Some(go_on) => dialog_buttons(go_on, cancel, None, cx).into_any_element(),
                None => div().flex().justify_end().child(cancel).into_any_element(),
            })
    }
}
