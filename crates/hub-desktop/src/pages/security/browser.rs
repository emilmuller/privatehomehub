//! Lets somebody sign in on a browser, which shows a code for that.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, Focusable, SharedString, Subscription, Window, div, px};
use hub_app::{Account, online, words::explain};
use hub_client::{Error, approval::Request};
use hub_ui::{ActiveStyle, Asked, Button, Field, StyledText, close_dialog, dialog_buttons, open_dialog};

/// As many letters as a code has, without the line in the middle.
const LETTERS: usize = 8;

struct SignInOnBrowser {
    /// Where the browser shows it.
    page: SharedString,
    code: Entity<InputState>,
    is_busy: bool,
    trouble: Option<SharedString>,
    /// The browser that shows the code.
    found: Option<Request>,
    _listens: Subscription,
}

pub(super) fn sign_in_on_browser(page: SharedString, window: &mut Window, cx: &mut App) {
    let make = move |window: &mut Window, cx: &mut App| {
        let view = cx.new(|cx| SignInOnBrowser::new(page, window, cx));
        let focus = view.read(cx).code.read(cx).focus_handle(cx);
        Asked::focused(view, focus)
    };
    open_dialog("Sign in on a browser", px(440.), make, window, cx);
}

impl SignInOnBrowser {
    fn new(page: SharedString, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let code = cx.new(|cx| InputState::new(window, cx).placeholder("abcd-2345"));
        let listens = cx.subscribe_in(&code, window, |this: &mut Self, _, event, _, cx| match event {
            InputEvent::PressEnter { .. } => this.find(cx),
            InputEvent::Change => {
                this.trouble = None;
                cx.notify();
            }
            _ => {}
        });
        Self { page, code, is_busy: false, trouble: None, found: None, _listens: listens }
    }

    /// The code, once somebody has typed all of it.
    fn typed(&self, cx: &App) -> Option<String> {
        let typed = self.code.read(cx).value().to_string();
        (typed.chars().filter(char::is_ascii_alphanumeric).count() == LETTERS).then_some(typed)
    }

    fn find(&mut self, cx: &mut Context<Self>) {
        let Some(code) = self.typed(cx).filter(|_| !self.is_busy) else { return };
        (self.is_busy, self.trouble) = (true, None);
        let session = Account::session(cx);
        let finds = online(cx, async move { session.find_browser(&code).await });
        cx.spawn(async move |this, cx| {
            let found = finds.await;
            this.update(cx, |this, cx| {
                this.is_busy = false;
                match found {
                    Ok(found) => this.found = Some(found),
                    Err(error) => this.trouble = Some(explain(&error)),
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    fn answer(&mut self, allows: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(browser) = self.found.take() else { return };
        self.is_busy = true;
        let session = Account::session(cx);
        let answers = online(cx, async move {
            match allows {
                true => session.allow_browser(browser).await,
                false => Ok(browser.deny().await?),
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let answer: Result<(), Error> = answers.await;
            this.update_in(cx, |this, window, cx| {
                this.is_busy = false;
                match answer {
                    Err(error) if allows => this.trouble = Some(explain(&error)),
                    _ => close_dialog(window, cx),
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    fn asks_for_code(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let go_on = Button::new("continue", "Continue")
            .primary()
            .busy(self.is_busy)
            .disabled(self.typed(cx).is_none())
            .on_click(cx.listener(|this, _, _, cx| this.find(cx)));
        let cancel = Button::cancel("cancel").on_click(|_, window, cx| close_dialog(window, cx));
        let words = format!(
            "In the browser, open {} and select “Approve on another device”. Then enter the code it shows.",
            self.page
        );
        div()
            .flex()
            .flex_col()
            .gap(px(18.))
            .child(div().text_body(&cx.style()).child(words))
            .child(Field::new(&self.code, "Code").error(self.trouble.clone()))
            .child(dialog_buttons(go_on, cancel, None, cx))
    }

    fn asks_to_allow(&self, browser: &Request, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let style = cx.style();
        let allow = Button::new("allow", "Allow")
            .primary()
            .on_click(cx.listener(|this, _, window, cx| this.answer(true, window, cx)));
        let deny =
            Button::new("deny", "Deny").on_click(cx.listener(|this, _, window, cx| this.answer(false, window, cx)));
        let words = format!(
            "{} wants to sign in to your account. Only allow this if the browser shows the same number:",
            browser.device().name
        );
        div()
            .flex()
            .flex_col()
            .gap(px(18.))
            .child(div().text_body(&style).child(words))
            .child(div().flex().justify_center().text_display(&style).child(browser.digits().to_owned()))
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
