//! Connects another computer: whoever is in the app types the code that it shows.

use gpui_kit::component::input::{OtpEvent, OtpState};
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, SharedString, Window, div, px};
use hub_app::{Account, failure, online};
use hub_client::{Choosing, protocol::arrival::ArrivingComputer};
use hub_ui::{ActiveStyle, Asked, Button, CodeField, StyledText, close_dialog, open_dialog};

/// Asks for the code that the other computer shows.
struct Connecting {
    computer: ArrivingComputer,
    code: Entity<OtpState>,
    choosing: Option<Choosing>,
    is_busy: bool,
    wrong: usize,
    problem: Option<SharedString>,
}

const DIGITS: usize = 6;

pub fn connect(computer: &ArrivingComputer, window: &mut Window, cx: &mut App) {
    let computer = computer.clone();
    let title = format!("Connect “{}”", computer.name);
    let make = move |window: &mut Window, cx: &mut App| {
        let view = cx.new(|cx| Connecting::new(computer, window, cx));
        let focus = gpui_kit::Focusable::focus_handle(view.read(cx).code.read(cx), cx);
        Asked::focused(view, focus)
    };
    open_dialog(title, px(460.), make, window, cx);
}

impl Connecting {
    fn new(computer: ArrivingComputer, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let code = cx.new(|cx| OtpState::new(DIGITS, window, cx));
        cx.subscribe_in(&code, window, |this, code, event: &OtpEvent, window, cx| {
            if let OtpEvent::Complete = event {
                let typed = code.read(cx).value().to_string();
                this.typed(typed, window, cx);
            }
        })
        .detach();
        let (session, id) = (Account::session(cx), computer.id);
        let chosen = online(cx, async move { session.choose_computer(id).await });
        cx.spawn(async move |this, cx| {
            let chosen = chosen.await;
            this.update(cx, |this, cx| {
                match chosen {
                    Ok(choosing) => this.choosing = Some(choosing),
                    Err(error) => this.problem = Some(failure(&error, cx)),
                }
                cx.notify();
            })
        })
        .detach();
        // Whoever closes this can begin again, with another code.
        cx.on_release(|this, cx| {
            if let Some(choosing) = this.choosing.take() {
                online(cx, async move { drop(choosing.leave().await) }).detach();
            }
        })
        .detach();
        Self { computer, code, choosing: None, is_busy: false, wrong: 0, problem: None }
    }

    fn typed(&mut self, code: String, window: &mut Window, cx: &mut Context<Self>) {
        // It shows no code yet, so nobody can have read it.
        let Some(choosing) = &self.choosing else { return };
        if !choosing.is_code(&code) {
            self.wrong += 1;
            self.problem = Some(format!("Wrong code. Check it on “{}”.", self.computer.name).into());
            self.code.update(cx, |code, cx| code.set_value("", window, cx));
            return cx.notify();
        }
        let Some(choosing) = self.choosing.take() else { return };
        (self.is_busy, self.problem) = (true, None);
        let allowed = online(cx, async move { choosing.allow().await });
        cx.spawn_in(window, async move |this, cx| {
            let allowed = allowed.await;
            this.update_in(cx, |this, window, cx| match allowed {
                Ok(()) => close_dialog(window, cx),
                Err(error) => {
                    (this.is_busy, this.problem) = (false, Some(failure(&error, cx)));
                    cx.notify();
                }
            })
        })
        .detach();
        cx.notify();
    }
}

impl Render for Connecting {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let words = format!(
            "Enter the code shown on “{}”. The assistant can then work in folders you choose there, and run programs.",
            self.computer.name
        );
        let field = CodeField::new(&self.code, "Code").error(self.problem.clone(), self.wrong).busy(self.is_busy);
        div()
            .flex()
            .flex_col()
            .gap(px(20.))
            .child(div().text_body(&style).text_color(style.colors.text_secondary).child(words))
            .child(div().flex().justify_center().child(field))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .child(Button::new("cancel", "Cancel").on_click(|_, window, cx| close_dialog(window, cx))),
            )
    }
}
