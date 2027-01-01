//! Asks what should happen to the user's own things when somebody else starts to use this computer too.

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, Focusable, SharedString, Window, div, px};
use hub_app::{Account, passkeys, words::explain};
use hub_client::Session;
use hub_pages_ui::confirm_first;
use hub_ui::{ActiveStyle, Button, Notice, StyledText, Tone, close_dialog, dialog_buttons, open_dialog, smooth};

use crate::{
    code::ChooseCode,
    remember::{self, WayIn, about_way_in, choose_way_in},
};

struct Share {
    way_in: WayIn,
    /// Asks for the code, once they want one.
    choose: Option<Entity<ChooseCode>>,
    /// The system asks for a new passkey.
    busy: bool,
    trouble: Option<SharedString>,
    done: Option<Box<dyn FnOnce(&mut App)>>,
}

/// `done` runs once the user has decided to go on.
pub fn ask(done: impl FnOnce(&mut App) + 'static, window: &mut Window, cx: &mut App) {
    let now = remember::way_in(&Account::session(cx)).filter(|way_in| *way_in != WayIn::Open);
    let way_in = now.unwrap_or(WayIn::Code);
    let share = move |_: &mut Window, cx: &mut App| {
        cx.new(|_| Share { way_in, choose: None, busy: false, trouble: None, done: Some(Box::new(done)) })
    };
    open_dialog("Share this computer", px(440.), share, window, cx);
}

impl Share {
    fn go_on(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let session = Account::session(cx);
        if self.way_in.is_ready(&session) {
            return self.finish(window, cx);
        }
        if self.way_in == WayIn::Passkey {
            let this = cx.weak_entity();
            let create = move |window: &mut Window, cx: &mut App| {
                let _ = this.update(cx, |this, cx| this.create_passkey(&session, window, cx));
            };
            return confirm_first("create a passkey", create, window, cx);
        }
        let choose = cx.new(|cx| ChooseCode::new(Account::session(cx), window, cx));
        cx.subscribe_in(&choose, window, |this, _, _, window, cx| this.finish(window, cx)).detach();
        choose.focus_handle(cx).focus(window, cx);
        self.choose = Some(choose);
        cx.notify();
    }

    fn create_passkey(&mut self, session: &Session, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.trouble = None;
        let call = passkeys::have_one(session, window, cx);
        cx.spawn_in(window, async move |this, cx| {
            let answer = call.await;
            this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match answer {
                    Ok(()) => this.finish(window, cx),
                    Err(error) if passkeys::is_cancelled(&error) => {}
                    Err(error) => this.trouble = Some(explain(&error)),
                }
                cx.notify();
            })
        })
        .detach();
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
            Some(_) => "Use a 4-digit PIN to sign in on this computer. Your password stays the same.",
            None => {
                "Everyone who uses this computer gets their own account in the app. To switch, open Private Home Hub \
                 and click your name."
            }
        };
        let pick = cx.listener(|this, way_in: &WayIn, _, cx| {
            this.way_in = *way_in;
            this.trouble = None;
            cx.notify();
        });
        let question = match &self.choose {
            Some(choose) => div().child(choose.clone()),
            None => div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(div().text_label(&style).child("Next time on this computer"))
                .child(
                    div().flex().child(choose_way_in(self.way_in, move |way_in, window, cx| pick(&way_in, window, cx))),
                )
                .child(div().text_caption(&style).child(about_way_in(self.way_in)))
                .children(self.trouble.clone().map(|words| Notice::new(Tone::Critical, words))),
        };
        let go_on = self.choose.is_none().then(|| {
            Button::new("go-on", "Continue")
                .primary()
                .busy(self.busy)
                .on_click(cx.listener(|this, _, window, cx| this.go_on(window, cx)))
        });
        let cancel = Button::cancel("cancel").on_click(|_, window, cx| close_dialog(window, cx));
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
