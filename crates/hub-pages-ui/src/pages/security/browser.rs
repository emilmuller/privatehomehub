//! Lets somebody sign in on a browser, which shows a code for that.

use gpui_kit::component::input::InputState;
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, Focusable, SharedString, Window, div, px};
use hub_app::{Account, Errand, HubForm};
use hub_client::Browser;
use hub_ui::{ActiveStyle, Asked, Button, Field, StyledText, close_dialog, dialog_buttons, open_dialog};

/// As many letters as a code has, without the line in the middle.
const LETTERS: usize = 8;

struct SignInOnBrowser {
    /// Where the browser shows it, if that is the same everywhere.
    page: Option<SharedString>,
    code: Entity<InputState>,
    errand: Errand,
    /// The browser that shows the code.
    found: Option<Browser>,
}

pub(super) fn sign_in_on_browser(page: Option<SharedString>, window: &mut Window, cx: &mut App) {
    let make = move |window: &mut Window, cx: &mut App| {
        let view = cx.new(|cx| SignInOnBrowser::new(page, window, cx));
        let focus = view.read(cx).code.read(cx).focus_handle(cx);
        Asked::focused(view, focus)
    };
    open_dialog("Sign in on a browser", px(440.), make, window, cx);
}

impl HubForm for SignInOnBrowser {
    fn errand(&mut self) -> &mut Errand {
        &mut self.errand
    }

    fn go_on(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(code) = self.typed(cx).filter(|_| !self.errand.is_busy()) else { return };
        let session = Account::session(cx);
        let call = async move { session.find_browser(&code).await };
        self.run(call, |this, found, _, _| this.found = Some(found), window, cx);
    }
}

impl SignInOnBrowser {
    fn new(page: Option<SharedString>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self { page, code: Self::field("abcd-2345", window, cx), errand: Errand::default(), found: None }
    }

    /// The code, once somebody has typed all of it.
    fn typed(&self, cx: &App) -> Option<String> {
        let typed = self.code.read(cx).value().to_string();
        (typed.chars().filter(char::is_ascii_alphanumeric).count() == LETTERS).then_some(typed)
    }

    fn answer(&mut self, allows: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(browser) = self.found.take() else { return };
        let session = Account::session(cx);
        let call = async move {
            match allows {
                true => session.allow_browser(browser).await,
                false => session.deny_browser(browser).await,
            }
        };
        self.run(call, |_, (), window, cx| close_dialog(window, cx), window, cx);
    }

    fn asks_for_code(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let go_on = Button::new("continue", "Continue")
            .primary()
            .busy(self.errand.is_busy())
            .disabled(self.typed(cx).is_none())
            .on_click(cx.listener(|this, _, window, cx| this.go_on(window, cx)));
        let cancel = Button::cancel("cancel").on_click(|_, window, cx| close_dialog(window, cx));
        let words = match &self.page {
            Some(page) => format!(
                "In the browser, open {page} and select “Approve on another device”. Then enter the code it shows."
            ),
            None => "In the browser, select “Approve on another device”. Then enter the code it shows.".into(),
        };
        div()
            .flex()
            .flex_col()
            .gap(px(18.))
            .child(div().text_body(&cx.style()).child(words))
            .child(Field::new(&self.code, "Code").error(self.errand.trouble.clone()))
            .child(dialog_buttons(go_on, cancel, None, cx))
    }

    fn asks_to_allow(&self, browser: &Browser, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let allow = Button::new("allow", "Allow")
            .primary()
            .on_click(cx.listener(|this, _, window, cx| this.answer(true, window, cx)));
        let deny =
            Button::new("deny", "Deny").on_click(cx.listener(|this, _, window, cx| this.answer(false, window, cx)));
        let words = format!(
            "{} wants to sign in to your account and will see everything that you see. Only allow this if you're using \
             that browser yourself.",
            browser.name()
        );
        div()
            .flex()
            .flex_col()
            .gap(px(18.))
            .child(div().text_body(&cx.style()).child(words))
            .child(dialog_buttons(allow, deny, None, cx))
    }
}

impl Render for SignInOnBrowser {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        match &self.found {
            Some(browser) => self.asks_to_allow(browser, cx).into_any_element(),
            None => self.asks_for_code(cx).into_any_element(),
        }
    }
}
