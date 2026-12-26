//! Signing in to the service behind a connector.
//!
//! It opens the page of the service at once, waits until somebody has signed in there, and goes on by itself. Some services
//! only let in programs that they know. Then somebody registers the hub there first.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Entity, EventEmitter, Focusable, SharedString, Subscription, Task, Window, div, px,
};
use hub_app::{Account, failure, online};
use hub_client::{
    ConnectorPage, Error, PageSignIn,
    protocol::connectors::{Connector, HubThere},
};
use hub_ui::{
    ActiveStyle, Button, CARD_EDGE, Copyable, Field, FormGroup, Icon, Notice, StyledText, Tone, close_dialog,
    come_back_to_front, dialog_buttons, dialog_content, letter_tile, motion::Appears, open_dialog, progress_ring, pt,
};
use uuid::Uuid;

use crate::look::host;

/// Where a dialog with a sign-in has its buttons and fields.
pub const WIDTH: f32 = 480.;
/// What the hub is, for a service that wants to know that.
const WEBSITE: &str = "https://github.com/emilmuller/privatehomehub";

pub struct SignIn {
    connector: Uuid,
    name: SharedString,
    step: Step,
    client: Entity<InputState>,
    secret: Entity<InputState>,
    /// What is going on. Nobody wants the answer any more once this is gone.
    busy: Option<Task<()>>,
    trouble: Option<SharedString>,
    _listens: Vec<Subscription>,
}

enum Step {
    /// The hub asks the service where to sign in.
    Opening,
    /// Somebody signs in there, in their browser.
    Waiting {
        address: String,
    },
    Register {
        site: String,
        go_back_to: String,
        page: Option<String>,
    },
}

/// What came of it.
pub enum Signed {
    In(Box<Connector>),
    Left,
}

impl EventEmitter<Signed> for SignIn {}

/// Opens the sign-in of a connector, wherever somebody is in the app.
pub fn sign_in_again(connector: Uuid, name: impl Into<SharedString>, window: &mut Window, cx: &mut App) {
    let name = name.into();
    let make = move |window: &mut Window, cx: &mut App| {
        let sign_in = cx.new(|cx| SignIn::new(connector, name, window, cx));
        window.subscribe(&sign_in, cx, |_, _: &Signed, window, cx| close_dialog(window, cx)).detach();
        sign_in
    };
    open_dialog("Sign in", px(WIDTH), make, window, cx);
}

impl SignIn {
    pub fn new(connector: Uuid, name: SharedString, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let field = |hidden: bool, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| {
                let mut field = InputState::new(window, cx);
                field.set_masked(hidden, window, cx);
                field
            })
        };
        let (client, secret) = (field(false, window, cx), field(true, window, cx));
        let listens = [&client, &secret].map(|field| {
            cx.subscribe_in(field, window, |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } => this.register(window, cx),
                InputEvent::Change => {
                    this.trouble = None;
                    cx.notify();
                }
                _ => {}
            })
        });
        let mut this = Self {
            connector,
            name,
            step: Step::Opening,
            client,
            secret,
            busy: None,
            trouble: None,
            _listens: listens.into(),
        };
        this.begin(None, window, cx);
        this
    }

    fn run<T: Send + 'static>(
        &mut self,
        call: impl Future<Output = Result<T, Error>> + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.trouble = None;
        let call = online(cx, call);
        self.busy = Some(cx.spawn_in(window, async move |this, cx| {
            let answer = call.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = None;
                match answer {
                    Ok(value) => done(this, value, window, cx),
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Finds out where to sign in, and goes there.
    fn begin(&mut self, client: Option<HubThere>, window: &mut Window, cx: &mut Context<Self>) {
        if client.is_none() {
            self.step = Step::Opening;
        }
        let (session, id) = (Account::session(cx), self.connector);
        let call = async move { session.sign_in_to_connector(id, client).await };
        let done = |this: &mut Self, page, window: &mut Window, cx: &mut Context<Self>| match page {
            ConnectorPage::Open(page) => this.wait(page, window, cx),
            ConnectorPage::Register { site, go_back_to, page } => {
                this.step = Step::Register { site, go_back_to, page };
                this.client.focus_handle(cx).focus(window, cx);
            }
        };
        self.run(call, done, window, cx);
    }

    fn wait(&mut self, page: PageSignIn, window: &mut Window, cx: &mut Context<Self>) {
        cx.open_url(page.address());
        self.step = Step::Waiting { address: page.address().to_owned() };
        let session = Account::session(cx);
        let call = async move {
            match page.answer().await {
                Some(answer) => session.finish_connector_sign_in(&answer).await.map(Some),
                None => Ok(None),
            }
        };
        let done = |this: &mut Self, connector: Option<Connector>, window: &mut Window, cx: &mut Context<Self>| {
            match connector {
                Some(connector) => {
                    this.secret.update(cx, |field, cx| field.set_value("", window, cx));
                    cx.emit(Signed::In(Box::new(connector)));
                }
                None => this.trouble = Some("The sign-in wasn't completed. Try again.".into()),
            }
            // They are still in the browser.
            come_back_to_front(window);
        };
        self.run(call, done, window, cx);
    }

    fn register(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let read = |field: &Entity<InputState>| field.read(cx).value().trim().to_owned();
        let (id, secret) = (read(&self.client), read(&self.secret));
        if self.busy.is_some() {
            return;
        }
        if id.is_empty() {
            self.trouble = Some("Enter the client ID.".into());
            cx.notify();
            return;
        }
        let secret = Some(secret).filter(|secret| !secret.is_empty());
        self.begin(Some(HubThere { id, secret }), window, cx);
    }

    fn head(&self, words: impl Into<SharedString>, cx: &App) -> AnyElement {
        head(&self.name, format!("Sign in to {}", self.name), words, cx)
    }

    fn opening(&self, cx: &App) -> AnyElement {
        let words = "You sign in on the page of the service. Your hub never sees your password.";
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(self.head(words, cx))
            .when(self.busy.is_some(), |this| this.child(waits("Opening the sign-in page…", cx)))
            .into_any_element()
    }

    fn waiting(&self, address: &str, cx: &App) -> AnyElement {
        let words = format!("You sign in at {}. Your hub never sees your password.", host(address));
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(self.head(words, cx))
            .when(self.busy.is_some(), |this| {
                this.child(waits("Finish signing in in your browser. The app continues automatically.", cx))
            })
            .into_any_element()
    }

    fn registering(&self, site: &str, go_back_to: &str, knows_page: bool, cx: &App) -> AnyElement {
        let style = cx.style();
        let steps = [
            match knows_page {
                true => format!("Open {site} and create an OAuth app. The form may be filled in already."),
                false => format!("Open the developer settings of {site} and create an OAuth app."),
            },
            "Enter the website and the redirect URL below. The redirect URL is also called callback URL.".into(),
            "Create a client secret there, and copy it and the client ID.".into(),
        ];
        let steps = steps.into_iter().enumerate().map(|(index, step)| {
            div()
                .flex()
                .gap(px(8.))
                .text_body(&style)
                .child(div().flex_none().w(px(14.)).child(format!("{}.", index + 1)))
                .child(div().flex_1().min_w_0().child(step))
        });
        let words = format!("{site} only lets in apps that are registered there. You do this once.");
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(head(&self.name, format!("Register your hub with {}", self.name), words, cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .px(CARD_EDGE)
                    .py(px(12.))
                    .rounded(style.metrics.card_radius)
                    .bg(style.colors.subtle_hover)
                    .children(steps),
            )
            .child(
                FormGroup::new()
                    .child(Copyable::new("website", "Website", WEBSITE.to_owned()))
                    .child(Copyable::new("redirect", "Redirect URL", go_back_to.to_owned()))
                    .child(Field::new(&self.client, "Client ID"))
                    .child(Field::new(&self.secret, "Client secret").password()),
            )
            .into_any_element()
    }

    fn buttons(&self, cx: &mut Context<Self>) -> AnyElement {
        let is_busy = self.busy.is_some();
        let leave = Button::cancel("leave").on_click(cx.listener(|this, _, _, cx| {
            this.busy = None;
            cx.emit(Signed::Left);
        }));
        let main = match &self.step {
            Step::Register { site, page, .. } => {
                let there = page.clone().map(|page| {
                    let button = Button::new("open-page", format!("Open {site}")).icon(Icon::Globe);
                    button.on_click(move |_, _, cx| cx.open_url(&page)).into_any_element()
                });
                let go_on = Button::new("register", "Continue").busy(is_busy);
                let go_on = go_on.on_click(cx.listener(|this, _, window, cx| this.register(window, cx)));
                return dialog_buttons(go_on.primary(), leave, there, cx).into_any_element();
            }
            _ if is_busy => {
                let again = match &self.step {
                    Step::Waiting { address } => Some(address.clone()),
                    _ => None,
                };
                let again = again.map(|address| {
                    let button = Button::new("open-again", "Open browser again").icon(Icon::Globe);
                    button.on_click(move |_, _, cx| cx.open_url(&address)).into_any_element()
                });
                return dialog_buttons(leave, div(), again, cx).into_any_element();
            }
            _ => Button::new("again", "Try again")
                .on_click(cx.listener(|this, _, window, cx| this.begin(None, window, cx))),
        };
        dialog_buttons(main.primary(), leave, None, cx).into_any_element()
    }
}

/// What this is about: the letter of the service, a title, and a line about what is going on.
pub fn head(name: &str, title: impl Into<SharedString>, words: impl Into<SharedString>, cx: &App) -> AnyElement {
    let style = cx.style();
    div()
        .flex()
        .items_center()
        .gap(px(14.))
        .child(letter_tile(name, px(44.), cx))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(div().text_strong(&style).text_as_large_as(pt(16.)).truncate().child(title.into()))
                .child(div().text_caption(&style).child(words.into())),
        )
        .into_any_element()
}

fn waits(words: impl Into<SharedString>, cx: &App) -> AnyElement {
    let style = cx.style();
    div()
        .flex()
        .items_center()
        .gap(px(10.))
        .text_body(&style)
        .child(progress_ring("waits", px(18.), cx))
        .child(div().flex_1().min_w_0().child(words.into()))
        .into_any_element()
}

impl Render for SignIn {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (turn, content) = match &self.step {
            Step::Opening => (0_usize, self.opening(cx)),
            Step::Waiting { address } => (0, self.waiting(address, cx)),
            Step::Register { site, go_back_to, page } => (1, self.registering(site, go_back_to, page.is_some(), cx)),
        };
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(dialog_content(div().child(content).appears(("sign-in", turn)), window, cx))
            .children(self.trouble.clone().map(|words| Notice::new(Tone::Critical, words)))
            .child(self.buttons(cx))
    }
}
