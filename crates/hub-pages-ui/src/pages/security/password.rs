//! The password that somebody signs in with, on every device and in every browser.

use gpui_kit::component::input::InputState;
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, Focusable, Window, div, px};
use hub_app::{Account, Errand, HubForm, Loaded, password_meter, words::ago};
use hub_client::{
    Error, Strength,
    protocol::{MIN_PASSWORD_CHARS, PasswordState},
};
use hub_ui::{
    ActiveStyle, Asked, Button, Card, Field, Icon, close_dialog, dialog_buttons, open_dialog, row, section, smooth,
};

pub(super) struct Password(Loaded<PasswordState>);

impl Password {
    pub(super) fn new(cx: &mut Context<Self>) -> Self {
        // It says something new when browsers were signed out because of it.
        let ask = |session: hub_client::Session| async move { session.password_state().await };
        Loaded::follow(cx, &["devices"], |this: &mut Self| &mut this.0, ask);
        Self(Loaded::Loading)
    }

    fn row(&self, state: PasswordState, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let words = match state.is_strong {
            Some(false) => "Easy to guess, so it only works in the app. To sign in with a browser, choose a stronger one.".into(),
            None => "To sign in with a browser, change your password first.".into(),
            Some(true) => format!("Last changed {}.", ago(state.changed_at)),
        };
        // What is changed on a computer that others use too should not outlast it.
        let change = (!cfg!(target_family = "wasm"))
            .then(|| Button::new("change-password", "Change").on_click(|_, window, cx| change_password(window, cx)));
        let front = Icon::Lock.size(px(24.)).text_color(cx.style().colors.text_secondary);
        row(front, "Password", words, change.into_iter().map(IntoElement::into_any_element).collect(), true, cx)
    }
}

impl Render for Password {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = match &self.0 {
            Loaded::Ready(state) => {
                let state = *state;
                Card::new().flush().child(self.row(state, cx)).into_any_element()
            }
            waiting => waiting.show(cx, |_| div().into_any_element()),
        };
        section("Password", "You need it to sign in on a new device or with a browser.", cx).child(state)
    }
}

struct ChangePassword {
    current: Entity<InputState>,
    new: Entity<InputState>,
    errand: Errand,
}

fn change_password(window: &mut Window, cx: &mut App) {
    let make = |window: &mut Window, cx: &mut App| {
        let view = cx.new(|cx| {
            let field = |window: &mut Window, cx: &mut Context<ChangePassword>| {
                let field = ChangePassword::field("", window, cx);
                field.update(cx, |state, cx| state.set_masked(true, window, cx));
                field
            };
            ChangePassword { current: field(window, cx), new: field(window, cx), errand: Errand::default() }
        });
        let focus = view.read(cx).current.read(cx).focus_handle(cx);
        Asked::focused(view, focus)
    };
    open_dialog("Change password", px(440.), make, window, cx);
}

impl HubForm for ChangePassword {
    fn errand(&mut self) -> &mut Errand {
        &mut self.errand
    }

    fn went_wrong(&mut self, error: &Error) {
        if matches!(error, Error::WrongPassword) {
            self.errand.trouble = Some("This isn't your current password. Enter it again.".into());
        }
    }

    fn go_on(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let [current, new] = [&self.current, &self.new].map(|field| field.read(cx).value().to_string());
        if current.is_empty() || new.is_empty() || self.errand.is_busy() {
            return;
        }
        let trouble = match strength(&new, cx) {
            _ if new.chars().count() < MIN_PASSWORD_CHARS => Some(format!("Use at least {MIN_PASSWORD_CHARS} characters.")),
            Strength::Weak => Some("This password is too common. Try a few random words.".into()),
            _ => None,
        };
        if let Some(trouble) = trouble {
            self.errand.trouble = Some(trouble.into());
            return cx.notify();
        }
        let session = Account::session(cx);
        let call = async move { session.change_password(&current, &new).await };
        self.run(call, |_, (), window, cx| close_dialog(window, cx), window, cx);
    }
}

fn strength(password: &str, cx: &App) -> Strength {
    let me = &cx.global::<Account>().me;
    Strength::of(password, &[&me.username, &me.person.name])
}

impl Render for ChangePassword {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let new = self.new.read(cx).value();
        let is_ready = !new.is_empty() && !self.current.read(cx).value().is_empty();
        let strength = (!new.is_empty()).then(|| password_meter(strength(&new, cx), cx));
        let change = Button::new("change", "Change password")
            .primary()
            .busy(self.errand.is_busy())
            .disabled(!is_ready)
            .on_click(cx.listener(|this, _, window, cx| this.go_on(window, cx)));
        let cancel = Button::cancel("cancel").on_click(|_, window, cx| close_dialog(window, cx));
        div()
            .flex()
            .flex_col()
            .gap(px(18.))
            .child(Field::new(&self.current, "Current password").password())
            .child(Field::new(&self.new, "New password").password().error(self.errand.trouble.clone()))
            .child(smooth("strength").children(strength))
            .child(dialog_buttons(change, cancel, None, cx))
    }
}
