//! What somebody sees who isn't signed in. No names, no pictures and no name of the home, and whatever they try, the hub
//! answers a name that nobody has like a wrong password.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Entity, EventEmitter, Focusable, SharedString, Task, Window, div, px};
use hub_client::{Error, Hub, Session, browser::Approval, protocol::in_browser::APPROVAL_LASTS};
use hub_tasks::timeout;
use hub_ui::{
    ActiveStyle, AssistantIcon, Button, Card, Field, Icon, Notice, StyledText, Tone, progress_ring, smooth,
};

pub struct SignIn {
    username: Entity<InputState>,
    password: Entity<InputState>,
    step: Step,
    trouble: Option<SharedString>,
    /// Ends when somebody chooses another way.
    _tries: Option<Task<()>>,
}

#[derive(PartialEq)]
enum Step {
    Form,
    /// The hub looks at what somebody has typed.
    Checking,
    /// Shows a code, once there is one.
    Code(Option<SharedString>),
}

impl EventEmitter<Session> for SignIn {}

impl SignIn {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let field = |is_password: bool, window: &mut Window, cx: &mut Context<Self>| {
            let state = cx.new(|cx| InputState::new(window, cx).masked(is_password));
            cx.subscribe_in(&state, window, move |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } if is_password => this.with_password(window, cx),
                InputEvent::PressEnter { .. } => this.password.update(cx, |state, cx| state.focus(window, cx)),
                InputEvent::Change => {
                    this.trouble = None;
                    cx.notify();
                }
                _ => {}
            })
            .detach();
            state
        };
        let (username, password) = (field(false, window, cx), field(true, window, cx));
        window.focus(&username.focus_handle(cx), cx);
        Self { username, password, step: Step::Form, trouble: None, _tries: None }
    }

    /// Nothing is wrong if nobody has signed in without a trouble: they changed their mind.
    fn ended(&mut self, answer: Result<Option<Session>, Error>, cx: &mut Context<Self>) {
        self.step = Step::Form;
        match answer {
            Ok(Some(session)) => cx.emit(session),
            Ok(None) => self.trouble = Some("Sign-in was denied on the other device.".into()),
            Err(error) => self.trouble = Some(explain(&error).into()),
        }
        cx.notify();
    }

    fn typed(&self, cx: &Context<Self>) -> Option<(String, String)> {
        let [username, password] = [&self.username, &self.password].map(|field| field.read(cx).value().to_string());
        (!username.trim().is_empty() && !password.is_empty()).then_some((username, password))
    }

    fn with_password(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((username, password)) = self.typed(cx).filter(|_| self.step == Step::Form) else { return };
        (self.step, self.trouble) = (Step::Checking, None);
        // It stays nowhere, whether it was right or not.
        self.password.update(cx, |state, cx| state.set_value("", window, cx));
        self._tries = Some(cx.spawn_in(window, async move |this, cx| {
            let answer = async { Hub::of_this_page().await?.sign_in(&username, &password).await };
            let answer = answer.await.map(Some);
            _ = this.update_in(cx, |this, window, cx| {
                if answer.is_err() {
                    this.password.update(cx, |state, cx| state.focus(window, cx));
                }
                this.ended(answer, cx);
            });
        }));
        cx.notify();
    }

    fn with_code(&mut self, cx: &mut Context<Self>) {
        (self.step, self.trouble) = (Step::Code(None), None);
        self._tries = Some(cx.spawn(async move |this, cx| {
            let approval = async {
                let approval = Approval::new(Hub::of_this_page().await?).await?;
                let code = approval.code().to_owned().into();
                _ = this.update(cx, |this, cx| {
                    this.step = Step::Code(Some(code));
                    cx.notify();
                });
                approval.answer().await
            };
            let answer = timeout(APPROVAL_LASTS, approval).await;
            _ = this.update(cx, |this, cx| match answer {
                Ok(answer) => this.ended(answer, cx),
                Err(_) => this.with_code(cx),
            });
        }));
        cx.notify();
    }

    fn form(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let sign_in = Button::new("sign-in", "Sign in")
            .large()
            .wide()
            .primary()
            .busy(self.step == Step::Checking)
            .disabled(self.typed(cx).is_none())
            .on_click(cx.listener(|this, _, window, cx| this.with_password(window, cx)));
        let device = Button::new("device", "Approve on another device")
            .icon(Icon::Devices)
            .large()
            .wide()
            .on_click(cx.listener(|this, _, _, cx| this.with_code(cx)));
        let note = "When you close this tab, you're signed out. Nothing is stored on this device.";
        vec![
            Field::new(&self.username, "Username").icon(Icon::Person).into_any_element(),
            Field::new(&self.password, "Password").icon(Icon::Lock).password().into_any_element(),
            sign_in.into_any_element(),
            device.into_any_element(),
            div().text_note(&cx.style()).child(note).into_any_element(),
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
        let cancel = Button::cancel("cancel").large().wide().on_click(cx.listener(|this, _, _, cx| {
            (this.step, this._tries) = (Step::Form, None);
            cx.notify();
        }));
        vec![
            div().text_body(&style).child(words).into_any_element(),
            place.into_any_element(),
            cancel.into_any_element(),
        ]
    }
}

/// Some things mean something else to people who have no app in front of them.
fn explain(error: &Error) -> String {
    match error {
        Error::Unreachable => "Can't connect to your hub. Check your internet connection and try again.",
        // The hub never says which of these it was.
        Error::WrongPassword => {
            "Wrong username or password. If your password is easy to guess, it only works in the app. Choose a stronger \
             one there, or approve on another device."
        }
        other => return other.explain(),
    }
    .into()
}

impl Render for SignIn {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let rest = match &self.step {
            Step::Form | Step::Checking => self.form(cx),
            Step::Code(code) => self.code(code.as_ref(), cx),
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
