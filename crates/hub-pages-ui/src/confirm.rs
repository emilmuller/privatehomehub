//! Asks somebody who is signed in to show that it is still them, before they change who can sign in as them. Anybody can
//! find a computer open, and what they do there must not let them come back later.

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyWindowHandle, App, Context, Entity, Focusable, SharedString, Window,
    component::input::{InputContentType, InputState},
    div, px,
};
use hub_app::{Account, AskHub, Errand, HubForm, online, passkeys};
use hub_client::{Error, ItIsMe};
use hub_ui::{
    ActiveStyle, Asked, Button, Field, Icon, Link, Notice, StyledText, Tone, close_dialog, dialog_buttons, open_dialog,
    smooth,
};

const GAP: gpui_kit::Pixels = px(16.);

type Then = Box<dyn FnOnce(&mut Window, &mut App)>;

/// What somebody can do who cannot show that it is them.
pub(crate) struct Without {
    /// What is different then.
    pub title: &'static str,
    pub text: &'static str,
    pub button: &'static str,
    pub act: Then,
}

/// Does `then` in this window, at once if they have signed in or confirmed a moment ago. `what` it is for ends the
/// sentence “Enter your password to …”.
pub fn confirm_first(
    what: &'static str,
    then: impl FnOnce(&mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    confirm_or(what, then, None, window, cx);
}

/// The same for something that can also be done without that.
pub(crate) fn confirm_or(
    what: &'static str,
    then: impl FnOnce(&mut Window, &mut App) + 'static,
    without: Option<Without>,
    window: &mut Window,
    cx: &mut App,
) {
    let session = Account::session(cx);
    let place = window.window_handle();
    let counts = online(cx, async move { session.is_confirmed().await });
    cx.spawn(async move |cx| {
        // Whatever keeps the hub from answering is said in the dialog.
        let counts = counts.await.unwrap_or(false);
        let _ = place.update(cx, |_, window, cx| {
            if counts {
                return then(window, cx);
            }
            let then: Then = Box::new(then);
            let make = move |window: &mut Window, cx: &mut App| {
                let confirm = cx.new(|cx| Confirm::new(what, place, then, without, window, cx));
                let focus = confirm.read(cx).password.focus_handle(cx);
                Asked::focused(confirm, focus)
            };
            open_dialog("Confirm it's you", px(400.), make, window, cx);
        });
    })
    .detach();
}

/// What they show it with.
#[derive(Clone, Copy, PartialEq, Eq)]
enum With {
    Password,
    RecoveryCode,
    Nothing,
}

struct Confirm {
    what: &'static str,
    with: With,
    password: Entity<InputState>,
    code: Entity<InputState>,
    has_passkey: bool,
    errand: Errand,
    /// Where it goes on.
    place: AnyWindowHandle,
    /// Taken when it does.
    then: Option<Then>,
    without: Option<Without>,
}

impl HubForm for Confirm {
    fn errand(&mut self) -> &mut Errand {
        &mut self.errand
    }

    fn go_on(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed = |field: &Entity<InputState>| field.read(cx).value().trim().to_string();
        let by = match self.with {
            With::Password => ItIsMe::Password(self.password.read(cx).value().to_string()),
            With::RecoveryCode => ItIsMe::RecoveryCode(typed(&self.code)),
            With::Nothing => {
                let act = self.without.take().map(|without| without.act);
                return self.leave(act, window, cx);
            }
        };
        if !matches!(&by, ItIsMe::Password(words) | ItIsMe::RecoveryCode(words) if words.is_empty()) {
            self.show(by, window, cx);
        }
    }

    fn went_wrong(&mut self, error: &Error) {
        if passkeys::is_cancelled(error) {
            self.errand.trouble = None;
        }
    }
}

impl Confirm {
    fn new(
        what: &'static str,
        place: AnyWindowHandle,
        then: Then,
        without: Option<Without>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let password = Self::field("", window, cx);
        password.update(cx, |password, cx| password.set_masked(true, window, cx));
        let session = Account::session(cx);
        cx.ask(async move { session.passkeys().await }, |this: &mut Self, answer, cx| {
            this.has_passkey = passkeys::are_possible() && answer.is_ok_and(|passkeys| !passkeys.is_empty());
            cx.notify();
        })
        .detach();
        Self {
            what,
            with: With::Password,
            password,
            code: Self::field("XXXX-XXXX-XXXX-…", window, cx),
            has_passkey: false,
            errand: Errand::default(),
            place,
            then: Some(then),
            without,
        }
    }

    fn show(&mut self, by: ItIsMe, window: &mut Window, cx: &mut Context<Self>) {
        if self.errand.is_busy() {
            return;
        }
        let session = Account::session(cx);
        let done = |this: &mut Self, (), window: &mut Window, cx: &mut Context<Self>| {
            let then = this.then.take();
            this.leave(then, window, cx);
        };
        self.run(async move { session.confirm(by).await }, done, window, cx);
    }

    /// Goes on in the window that this was asked in.
    fn leave(&mut self, act: Option<Then>, window: &mut Window, cx: &mut Context<Self>) {
        let place = self.place;
        close_dialog(window, cx);
        cx.defer(move |cx| {
            let _ = place.update(cx, |_, window, cx| act.map(|act| act(window, cx)));
        });
    }

    fn switch_to(&mut self, with: With, window: &mut Window, cx: &mut Context<Self>) {
        self.with = with;
        self.errand.trouble = None;
        match with {
            With::Password => self.password.focus_handle(cx).focus(window, cx),
            With::RecoveryCode => self.code.focus_handle(cx).focus(window, cx),
            With::Nothing => {}
        }
        cx.notify();
    }

    fn link(&self, label: &'static str, with: With, cx: &mut Context<Self>) -> Link {
        Link::new(label, label, cx.listener(move |this, _, window, cx| this.switch_to(with, window, cx)))
    }
}

impl Render for Confirm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let busy = self.errand.is_busy();
        let trouble = self.errand.trouble.clone();
        let (words, asked, links, button): (SharedString, _, Vec<Link>, _) = match self.with {
            With::Password => (
                format!("Enter your password to {}.", self.what).into(),
                Field::new(&self.password, "Password")
                    .icon(Icon::Lock)
                    .password()
                    .content_type(InputContentType::Password)
                    .error(trouble)
                    .disabled(busy)
                    .into_any_element(),
                vec![self.link("Forgot your password?", With::RecoveryCode, cx)],
                "Confirm",
            ),
            With::RecoveryCode => {
                let field = Field::new(&self.code, "Recovery code").icon(Icon::Key).error(trouble).disabled(busy);
                let field = match self.without {
                    Some(_) => field,
                    None => field.hint("You can create one under “Account recovery”, also without your password."),
                };
                let without = self.without.as_ref().map(|_| self.link("I don't have one", With::Nothing, cx));
                let mut links = vec![self.link("Use your password instead", With::Password, cx)];
                links.extend(without);
                let words = format!("Enter your recovery code to {}. You can still use it later.", self.what);
                (words.into(), field.into_any_element(), links, "Confirm")
            }
            With::Nothing => {
                let without = self.without.as_ref();
                let (title, text, button) =
                    without.map_or(("", "", ""), |without| (without.title, without.text, without.button));
                let notice = Notice::new(Tone::Info, title).text(text).into_any_element();
                let links = vec![self.link("Use your password instead", With::Password, cx)];
                ("You can go on without your password.".into(), notice, links, button)
            }
        };
        let main = Button::new("confirm", button)
            .primary()
            .busy(busy)
            .on_click(cx.listener(|this, _, window, cx| this.go_on(window, cx)));
        let cancel = Button::cancel("cancel").on_click(|_, window, cx| close_dialog(window, cx));
        let passkey = (self.has_passkey && self.with != With::Nothing).then(|| {
            let ask = cx.listener(|this, _, window, cx| {
                if let Some(keeper) = passkeys::keeper(window) {
                    this.show(ItIsMe::Passkey(keeper), window, cx);
                }
            });
            Button::new("passkey", "Use a passkey").icon(Icon::Key).disabled(busy).on_click(ask).into_any_element()
        });
        div()
            .flex()
            .flex_col()
            .gap(GAP)
            .child(div().text_note(&style).child(words))
            .child(smooth("asked").child(asked))
            .child(div().flex().justify_between().children(links))
            .child(dialog_buttons(main, cancel, passkey, cx))
    }
}
