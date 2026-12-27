//! Another password for whoever is signed in.

use gpui_kit::prelude::*;
use gpui_kit::{
    App, Context, Entity, Focusable, SharedString, Subscription, Window,
    component::input::{InputContentType, InputEvent, InputState},
    div, px,
};
use hub_app::{Account, AskHub, online, passkeys, say_here, words::explain};
use hub_client::{Error, ItIsMe, protocol::MIN_PASSWORD_CHARS};
use hub_ui::{
    ActiveStyle, Asked, Button, Card, Field, Icon, Link, Notice, StyledText, Tone, close_dialog, dialog_buttons,
    open_dialog, row, smooth, switch,
};

use crate::strength::{Strength, meter};

pub(super) struct Password;

impl Render for Password {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let front = Icon::Key.size(px(24.)).text_color(cx.style().colors.text_secondary);
        let words = "For new devices, or if your PIN or passkey doesn't work.";
        let change =
            Button::new("change-password", "Change password").on_click(|_, window, cx| Change::ask(window, cx));
        Card::new().flush().child(row(front, "Password", words, vec![change.into_any_element()], true, cx))
    }
}

/// Where something is wrong.
#[derive(Clone, Copy, PartialEq, Eq)]
enum At {
    Old,
    New,
    Elsewhere,
}

struct Change {
    old: Entity<InputState>,
    new: Entity<InputState>,
    /// Nothing before there is a new one.
    strength: Option<Strength>,
    /// They don't know the old one any more.
    forgot: bool,
    /// Whether they have a passkey, which says as well that it is them.
    has_passkey: bool,
    sign_out_others: bool,
    trouble: Option<(At, SharedString)>,
    busy: bool,
    _listen: [Subscription; 2],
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
        let listen = [(&old, At::Old), (&new, At::New)].map(|(field, at)| {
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
            forgot: false,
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
            At::Old => self.old.focus_handle(cx).focus(window, cx),
            At::New => self.new.focus_handle(cx).focus(window, cx),
            At::Elsewhere => {}
        }
        cx.notify();
    }

    fn change(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || !self.is_possible() {
            return;
        }
        let (old, new) = (self.old.read(cx).value().to_string(), self.new.read(cx).value().to_string());
        if !self.forgot && old.is_empty() {
            return self.complain(At::Old, "Enter your current password.", window, cx);
        }
        if new.chars().count() < MIN_PASSWORD_CHARS {
            return self.complain(At::New, format!("Use at least {MIN_PASSWORD_CHARS} characters."), window, cx);
        }
        if self.strength == Some(Strength::Weak) {
            return self.complain(At::New, "This password is too common. Try a few random words.", window, cx);
        }
        let by = match passkeys::keeper(window).filter(|_| self.forgot) {
            Some(keeper) => ItIsMe::Passkey(keeper),
            None => ItIsMe::Password(old),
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
                    Err(error) if passkeys::is_cancelled(&error) => {}
                    Err(error) => this.complain(At::Elsewhere, explain(&error), window, cx),
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    /// Whether there is any way for them to show that it is them.
    fn is_possible(&self) -> bool {
        !self.forgot || self.has_passkey
    }

    fn trouble(&self, at: At) -> Option<SharedString> {
        self.trouble.as_ref().filter(|(there, _)| *there == at).map(|(_, words)| words.clone())
    }

    fn is_me(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let turn = |label: &'static str, cx: &mut Context<Self>| {
            Link::new(
                "forgot",
                label,
                cx.listener(|this, _, window, cx| {
                    this.forgot = !this.forgot;
                    this.trouble = None;
                    let next = if this.forgot { &this.new } else { &this.old };
                    next.focus_handle(cx).focus(window, cx);
                    cx.notify();
                }),
            )
            .comes_last()
        };
        let shown = if !self.forgot {
            Field::new(&self.old, "Current password")
                .password()
                .content_type(InputContentType::Password)
                .error(self.trouble(At::Old))
                .disabled(self.busy)
                .into_any_element()
        } else if self.has_passkey {
            Notice::new(Tone::Info, "You'll confirm with your passkey").into_any_element()
        } else if passkeys::are_possible() {
            Notice::new(Tone::Info, "Create a passkey first")
                .text("Close this and create one under “Passkeys”. You can then confirm with it instead of your password.")
                .into_any_element()
        } else {
            Notice::new(Tone::Info, "You need a reset link")
                .text(
                    "If someone manages your account, they can create one under “People”. Otherwise, ask the hub's \
                     owner.",
                )
                .into_any_element()
        };
        let label = if self.forgot { "Use your current password" } else { "Forgot your password?" };
        div().flex().flex_col().gap(px(8.)).child(shown).child(div().flex().child(turn(label, cx)))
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
        let strength = smooth("strength").in_gap(px(8.)).children(strength.map(|strength| meter(strength, cx)));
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
            .child(div().text_caption(&style).child("Turn this on if someone else may know your password."));
        let save = Button::new("save", "Change password")
            .primary()
            .busy(self.busy)
            .disabled(!self.is_possible())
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
