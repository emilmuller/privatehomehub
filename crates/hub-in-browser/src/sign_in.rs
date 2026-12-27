//! What somebody sees who isn't signed in. No names, no pictures, no name of the home, and no field for a username, so
//! there is nothing to find out by trying.

use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, EventEmitter, SharedString, Task, Window, div, px};
use hub_client::{
    Error, Session,
    approval::GOOD_FOR,
    browser::{Approval, sign_in_with_passkey},
    passkey::Error as Trouble,
};
use hub_tasks::timeout;
use hub_ui::{ActiveStyle, AssistantIcon, Button, Card, Icon, Notice, StyledText, Tone, progress_ring, smooth};

use crate::Here;

pub struct SignIn {
    here: Rc<Here>,
    step: Step,
    trouble: Option<SharedString>,
    /// Ends when somebody chooses another way.
    _tries: Option<Task<()>>,
}

enum Step {
    Choose,
    /// The browser asks for a passkey, and then the hub.
    Passkey,
    /// Shows a code, once there is one.
    Code(Option<SharedString>),
    /// Shows the digits that the other device shows too.
    Digits(SharedString),
}

impl EventEmitter<Session> for SignIn {}

impl SignIn {
    pub fn new(here: Rc<Here>) -> Self {
        Self { here, step: Step::Choose, trouble: None, _tries: None }
    }

    /// Nothing is wrong if nobody has signed in without a trouble: they changed their mind.
    fn ended(&mut self, answer: Result<Option<Session>, Error>, cx: &mut Context<Self>) {
        self.step = Step::Choose;
        match answer {
            Ok(Some(session)) => cx.emit(session),
            Ok(None) => self.trouble = Some("Sign-in was denied on the other device.".into()),
            Err(error) => self.trouble = Some(explain(&error).into()),
        }
        cx.notify();
    }

    fn with_passkey(&mut self, cx: &mut Context<Self>) {
        (self.step, self.trouble) = (Step::Passkey, None);
        let here = self.here.clone();
        self._tries = Some(cx.spawn(async move |this, cx| {
            let answer = sign_in_with_passkey(here.now(), &here.reach).await;
            _ = this.update(cx, |this, cx| this.ended(answer.map(Some), cx));
        }));
        cx.notify();
    }

    fn with_code(&mut self, cx: &mut Context<Self>) {
        (self.step, self.trouble) = (Step::Code(None), None);
        let here = self.here.clone();
        self._tries = Some(cx.spawn(async move |this, cx| {
            let mut shows = |step: Step| {
                _ = this.update(cx, |this, cx| {
                    this.step = step;
                    cx.notify();
                })
            };
            let approval = async {
                let approval = Approval::start(&here.reach).await?;
                shows(Step::Code(Some(approval.code().to_owned().into())));
                let deciding = approval.asked().await?;
                shows(Step::Digits(deciding.digits().to_owned().into()));
                deciding.answer().await
            };
            let answer = timeout(GOOD_FOR, approval).await;
            _ = this.update(cx, |this, cx| match answer {
                Ok(answer) => this.ended(answer, cx),
                Err(_) => this.with_code(cx),
            });
        }));
        cx.notify();
    }

    fn choices(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let style = cx.style();
        let passkey = Button::new("passkey", "Use a passkey")
            .icon(Icon::Key)
            .large()
            .wide()
            .primary()
            .busy(matches!(self.step, Step::Passkey))
            .on_click(cx.listener(|this, _, _, cx| this.with_passkey(cx)));
        let device = Button::new("device", "Approve on another device")
            .icon(Icon::Devices)
            .large()
            .wide()
            .on_click(cx.listener(|this, _, _, cx| this.with_code(cx)));
        let note = "When you close this tab, you're signed out. Nothing is stored on this device.";
        vec![
            passkey.into_any_element(),
            device.into_any_element(),
            div().text_note(&style).child(note).into_any_element(),
        ]
    }

    fn code(&self, code: Option<&SharedString>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let style = cx.style();
        let words = "On a device where you're signed in, open Settings, then Sign-in and security. Select “Sign in on a \
                     browser” and enter this code:";
        let code = match code {
            Some(code) => div().text_display(&style).child(code.clone()).into_any_element(),
            None => progress_ring("code", px(28.), cx).into_any_element(),
        };
        let place = div().h(px(72.)).flex().items_center().justify_center().child(code);
        vec![div().text_body(&style).child(words).into_any_element(), place.into_any_element(), self.cancel(cx)]
    }

    fn digits(&self, digits: &SharedString, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let style = cx.style();
        let words = "Check that your other device shows the same number, then select “Allow” there.";
        let digits = div().text_display(&style).child(digits.clone());
        let place = div().h(px(72.)).flex().items_center().justify_center().child(digits);
        vec![div().text_body(&style).child(words).into_any_element(), place.into_any_element(), self.cancel(cx)]
    }

    fn cancel(&self, cx: &mut Context<Self>) -> AnyElement {
        let cancel = Button::cancel("cancel").large().wide().on_click(cx.listener(|this, _, _, cx| {
            (this.step, this._tries) = (Step::Choose, None);
            cx.notify();
        }));
        cancel.into_any_element()
    }
}

/// Some things mean something else to people who have no password field and no settings in front of them.
fn explain(error: &Error) -> String {
    match error {
        Error::Unreachable => {
            "Can't connect to your hub. Check that it's turned on, that this device is online and that an administrator \
             has turned on browser access."
        }
        Error::NoPasskey => "This passkey doesn't work with your hub. Use another one, or approve on another device.",
        Error::Passkey(Trouble::NoSecret) => {
            "This passkey can't unlock your encrypted data in this browser. Use another browser, or approve on another \
             device."
        }
        other => return other.explain(),
    }
    .into()
}

impl Render for SignIn {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let rest = match &self.step {
            Step::Choose | Step::Passkey => self.choices(cx),
            Step::Code(code) => self.code(code.as_ref(), cx),
            Step::Digits(digits) => self.digits(digits, cx),
        };
        let trouble = self.trouble.clone().map(|words| Notice::new(Tone::Critical, words));
        let content = div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .p(px(12.))
            .child(div().flex().justify_center().child(AssistantIcon::new("light", px(72.))))
            .child(div().flex().justify_center().text_title(&style).child("Sign in to your home"))
            .child(smooth("trouble").children(trouble))
            .children(rest);
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .p(px(16.))
            .child(div().w_full().max_w(px(380.)).child(Card::new().child(content)))
    }
}
