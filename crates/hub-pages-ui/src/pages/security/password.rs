//! The password that somebody signs in with, on every device and in every browser.

use gpui_kit::prelude::*;
use gpui_kit::{
    App, Context, Entity, Focusable, SharedString, Subscription, Window,
    component::input::{InputContentType, InputEvent, InputState},
    div, px,
};
use hub_app::{
    Account, AskHub, Loaded, online, passkeys, password_meter, say_here,
    words::{ago, explain},
};
use hub_client::{
    Error, ItIsMe, Strength,
    protocol::{MIN_PASSWORD_CHARS, PasswordState, Role},
};
use hub_ui::{
    ActiveStyle, Asked, Button, Card, Field, Icon, Link, Notice, StyledText, Tone, close_dialog, dialog_buttons,
    open_dialog, row, row_icon, section, smooth, switch,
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
            Some(false) => {
                "Easy to guess, so it only works in the app. To sign in with a browser, choose a stronger one.".into()
            }
            None => "To sign in with a browser, change your password first.".into(),
            Some(true) => format!("Last changed {}.", ago(state.changed_at)),
        };
        // What is changed on a computer that others use too should not outlast it.
        let change = (!cfg!(target_family = "wasm"))
            .then(|| Button::new("change-password", "Change").on_click(|_, window, cx| Change::ask(window, cx)));
        row(
            row_icon(Icon::Key, cx),
            "Password",
            words,
            change.into_iter().map(IntoElement::into_any_element).collect(),
            true,
            cx,
        )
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

/// Where something is wrong.
#[derive(Clone, Copy, PartialEq, Eq)]
enum At {
    Old,
    New,
    Elsewhere,
}

/// What says that it is them.
#[derive(Clone, Copy, PartialEq, Eq)]
enum By {
    Password,
    Passkey,
    RecoveryCode,
}

struct Change {
    old: Entity<InputState>,
    new: Entity<InputState>,
    /// Nothing before there is a new one.
    strength: Option<Strength>,
    /// What a forgotten one can be replaced with.
    code: Entity<InputState>,
    by: By,
    /// Whether they have a passkey, which says as well that it is them.
    has_passkey: bool,
    sign_out_others: bool,
    trouble: Option<(At, SharedString)>,
    busy: bool,
    _listen: [Subscription; 3],
}

impl Change {
    fn ask(window: &mut Window, cx: &mut App) {
        let make = |window: &mut Window, cx: &mut App| {
            let change = cx.new(|cx| Self::new(window, cx));
            let focus = change.read(cx).old.focus_handle(cx);
            Asked::focused(change, focus)
        };
        open_dialog("Change password", px(440.), make, window, cx);
    }

    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let [old, new] = [(); 2].map(|()| cx.new(|cx| InputState::new(window, cx).masked(true)));
        let code = cx.new(|cx| InputState::new(window, cx).placeholder("XXXX-XXXX-XXXX-…"));
        let listen = [(&old, At::Old), (&code, At::Old), (&new, At::New)].map(|(field, at)| {
            cx.subscribe_in(field, window, move |this: &mut Self, _, event, window, cx| match event {
                InputEvent::PressEnter { .. } if at == At::Old => this.new.focus_handle(cx).focus(window, cx),
                InputEvent::PressEnter { .. } => this.change(window, cx),
                InputEvent::Change => this.typed(at, cx),
                _ => {}
            })
        });
        let session = Account::session(cx);
        cx.ask(async move { session.passkeys().await }, |this: &mut Self, answer, cx| {
            this.has_passkey = passkeys::are_possible() && answer.is_ok_and(|passkeys| !passkeys.is_empty());
            cx.notify();
        })
        .detach();
        Self {
            old,
            new,
            strength: None,
            code,
            by: By::Password,
            has_passkey: false,
            sign_out_others: false,
            trouble: None,
            busy: false,
            _listen: listen,
        }
    }

    fn typed(&mut self, at: At, cx: &mut Context<Self>) {
        self.trouble.take_if(|(there, _)| *there == at);
        if at == At::New {
            let password = self.new.read(cx).value();
            let me = &cx.global::<Account>().me;
            let known = [me.username.as_str(), &me.person.name, &me.hub.name];
            self.strength = (!password.is_empty()).then(|| Strength::of(&password, &known));
        }
        cx.notify();
    }

    fn complain(&mut self, at: At, words: impl Into<SharedString>, window: &mut Window, cx: &mut Context<Self>) {
        self.trouble = Some((at, words.into()));
        match at {
            At::Old => self.proof().focus_handle(cx).focus(window, cx),
            At::New => self.new.focus_handle(cx).focus(window, cx),
            At::Elsewhere => {}
        }
        cx.notify();
    }

    fn change(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let (old, new) = (self.old.read(cx).value().to_string(), self.new.read(cx).value().to_string());
        let code = self.code.read(cx).value().trim().to_string();
        match self.by {
            By::Password if old.is_empty() => {
                return self.complain(At::Old, "Enter your current password.", window, cx);
            }
            By::RecoveryCode if code.is_empty() => {
                return self.complain(At::Old, "Enter your recovery code.", window, cx);
            }
            _ => {}
        }
        if new.chars().count() < MIN_PASSWORD_CHARS {
            return self.complain(At::New, format!("Use at least {MIN_PASSWORD_CHARS} characters."), window, cx);
        }
        if self.strength == Some(Strength::Weak) {
            return self.complain(At::New, "This password is too common. Try a few random words.", window, cx);
        }
        let by = match (self.by, passkeys::keeper(window)) {
            (By::Password, _) => ItIsMe::Password(old),
            (By::RecoveryCode, _) => ItIsMe::RecoveryCode(code),
            (By::Passkey, Some(keeper)) => ItIsMe::Passkey(keeper),
            (By::Passkey, None) => return,
        };
        self.busy = true;
        self.trouble = None;
        let (session, sign_out_others) = (Account::session(cx), self.sign_out_others);
        let call = online(cx, async move { session.change_password(by, &new, sign_out_others).await });
        cx.spawn_in(window, async move |this, cx| {
            let answer = call.await;
            this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match answer {
                    Ok(()) => {
                        close_dialog(window, cx);
                        say_here("Password changed".into(), cx);
                    }
                    Err(Error::WrongPassword) => this.complain(At::Old, "Wrong password. Try again.", window, cx),
                    Err(error @ (Error::NotARecoveryCode | Error::RecoveryCodeNotValid)) => {
                        this.complain(At::Old, explain(&error), window, cx)
                    }
                    Err(error) if passkeys::is_cancelled(&error) => {}
                    Err(error) => this.complain(At::Elsewhere, explain(&error), window, cx),
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    /// The field in which they show that it is them.
    fn proof(&self) -> &Entity<InputState> {
        if self.by == By::RecoveryCode { &self.code } else { &self.old }
    }

    fn trouble(&self, at: At) -> Option<SharedString> {
        self.trouble.as_ref().filter(|(there, _)| *there == at).map(|(_, words)| words.clone())
    }

    fn is_me(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let turn = |label: &'static str, by: By| {
            let turn = cx.listener(move |this, _, window, cx| {
                this.by = by;
                this.trouble = None;
                let next = if by == By::Passkey { &this.new } else { this.proof() };
                next.focus_handle(cx).focus(window, cx);
                cx.notify();
            });
            Link::new(label, label, turn).comes_last()
        };
        let field = |field: Field| field.error(self.trouble(At::Old)).disabled(self.busy).into_any_element();
        let to_password = turn("Use your current password", By::Password);
        let (shown, links) = match self.by {
            By::Password => {
                let old = Field::new(&self.old, "Current password");
                let forgot = if self.has_passkey { By::Passkey } else { By::RecoveryCode };
                let links = vec![turn("Forgot your password?", forgot)];
                (field(old.password().content_type(InputContentType::Password)), links)
            }
            By::Passkey => {
                let shown = Notice::new(Tone::Info, "You'll confirm with your passkey").into_any_element();
                (shown, vec![to_password, turn("Use a recovery code", By::RecoveryCode)])
            }
            By::RecoveryCode => {
                let hint = if cx.global::<Account>().me.role == Role::Child {
                    "If you don't have one, whoever manages your account can reset your password under “People”."
                } else {
                    "If you don't have one, close this and create one under “Account recovery”."
                };
                let code = Field::new(&self.code, "Recovery code").hint(hint);
                (field(code), vec![to_password])
            }
        };
        let links = div().flex().justify_between().children(links);
        div().flex().flex_col().gap(px(8.)).child(shown).child(links)
    }
}

impl Render for Change {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let new = Field::new(&self.new, "New password")
            .password()
            .content_type(InputContentType::NewPassword)
            .error(self.trouble(At::New))
            .disabled(self.busy)
            .when(self.strength.is_none(), |this| this.hint(format!("At least {MIN_PASSWORD_CHARS} characters.")));
        let strength = self.strength.filter(|_| self.trouble(At::New).is_none());
        let strength =
            smooth("strength").in_gap(px(8.)).children(strength.map(|strength| password_meter(strength, cx)));
        let pick = cx.listener(|this, on: &bool, _, cx| {
            this.sign_out_others = *on;
            cx.notify();
        });
        let others = div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(div().flex().child(switch(
                "sign-out-others",
                "Sign out my other devices",
                self.sign_out_others,
                cx,
                move |on, window, cx| pick(&on, window, cx),
            )))
            .child(
                div()
                    .text_caption(&style)
                    .child("Turn this on if someone else may know your password. Browsers are always signed out."),
            );
        let save = Button::new("save", "Change password")
            .primary()
            .busy(self.busy)
            .on_click(cx.listener(|this, _, window, cx| this.change(window, cx)));
        let cancel = Button::cancel("cancel").on_click(|_, window, cx| close_dialog(window, cx));
        div()
            .flex()
            .flex_col()
            .gap(px(18.))
            .child(smooth("is-me").child(self.is_me(cx)))
            .child(div().flex().flex_col().gap(px(8.)).child(new).child(strength))
            .child(others)
            .child(
                smooth("trouble")
                    .in_gap(px(18.))
                    .children(self.trouble(At::Elsewhere).map(|words| Notice::new(Tone::Critical, words))),
            )
            .child(dialog_buttons(save, cancel, None, cx))
    }
}
