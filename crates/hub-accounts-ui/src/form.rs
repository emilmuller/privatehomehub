use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, EventEmitter, Focusable, SharedString, Task, Window, div, px};
use hub_app::{Account, failure, online};
use hub_client::{
    Error, PageSignIn, Session, SignInFor,
    protocol::{
        Role,
        accounts::{FinishSignIn, NewAccount, Registration, Service, SignIn},
    },
};
use hub_ui::{
    ActiveStyle, Button, Field, Icon, Kind, Notice, StyledText, Tone, dialog_buttons, dialog_content, motion::Rise,
};

use crate::{OTHER, help, service_head};

/// What the hub does with an account that somebody signs in to.
pub trait Purpose: 'static {
    /// What there is once the hub is in.
    type Opened: Send + 'static;

    const WHAT: SignInFor;
    /// What somebody is called there.
    const NAME: &str;
    /// Under the title, where the hub gets a password.
    const WITH_PASSWORD: &str;
    /// The same where people sign in on a page of the service.
    const ON_PAGE: &str;
    /// Where another service is. Most people never see these.
    const PLACES: &[PlaceField];

    fn services(session: Session) -> impl Future<Output = Result<Vec<Service>, Error>> + Send + 'static;

    /// `places` are in the order of [`PLACES`](Self::PLACES), if somebody had to say them.
    fn sign_in(
        session: Session,
        account: NewAccount,
        places: Vec<Option<String>>,
    ) -> impl Future<Output = Result<Self::Opened, Error>> + Send + 'static;

    fn finish(
        session: Session,
        finish: FinishSignIn,
    ) -> impl Future<Output = Result<Self::Opened, Error>> + Send + 'static;
}

pub struct PlaceField {
    pub label: &'static str,
    pub example: &'static str,
    pub hint: &'static str,
}

/// What came of it.
pub enum Went<P: Purpose> {
    Opened(P::Opened),
    /// The owner made the hub known to a service, which changes how people sign in there.
    Known(Vec<Service>),
    Back,
}

/// Everything a dialog needs to sign somebody in to a service, with its buttons.
pub struct SignInForm<P: Purpose> {
    service: Service,
    /// The owner makes the hub known to the service.
    sets_up: bool,
    /// Counts up, so that every step comes in anew.
    turn: usize,
    username: Entity<InputState>,
    password: Entity<InputState>,
    places: Vec<Entity<InputState>>,
    needs_places: bool,
    /// The codes that a service gave to this hub.
    code: Entity<InputState>,
    secret: Entity<InputState>,
    /// What is going on. Nobody wants the answer any more once this is gone.
    busy: Option<Task<()>>,
    trouble: Option<SharedString>,
    _purpose: std::marker::PhantomData<P>,
}

impl<P: Purpose> EventEmitter<Went<P>> for SignInForm<P> {}

impl<P: Purpose> SignInForm<P> {
    /// `username` is who they are there, as far as somebody knows. `needs_places` says that nobody could find out where
    /// the service is.
    pub fn new(
        service: Service,
        username: &str,
        needs_places: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let field = |example: &str, window: &mut Window, cx: &mut Context<Self>| {
            let example = example.to_owned();
            let state = cx.new(|cx| InputState::new(window, cx).placeholder(example));
            cx.subscribe_in(&state, window, |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } => this.go_on(window, cx),
                InputEvent::Change => {
                    this.trouble = None;
                    cx.notify();
                }
                _ => {}
            })
            .detach();
            state
        };
        let name = field("you@example.com", window, cx);
        name.update(cx, |state, cx| state.set_value(username.to_owned(), window, cx));
        let password = field("Paste or type it", window, cx);
        let places = P::PLACES.iter().map(|place| field(place.example, window, cx)).collect();
        let (code, secret) = (field("Client ID", window, cx), field("Client secret", window, cx));
        for hidden in [&password, &secret] {
            hidden.update(cx, |state, cx| state.set_masked(true, window, cx));
        }
        let mut this = Self {
            sets_up: false,
            service,
            turn: 0,
            username: name,
            password,
            places,
            needs_places,
            code,
            secret,
            busy: None,
            trouble: None,
            _purpose: std::marker::PhantomData,
        };
        // Its page would not let anybody in yet.
        this.sets_up = this.is_unknown() && is_owner(cx);
        this.focus(window, cx);
        this
    }

    /// Begins with making the hub known to the service.
    pub fn setting_up(service: Service, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut this = Self::new(service, "", false, window, cx);
        this.set_up(true, window, cx);
        this
    }

    /// Whether the service has a page to sign in, but does not know the hub.
    fn is_unknown(&self) -> bool {
        let is_known = self.service.setup.as_ref().is_none_or(|setup| setup.is_done);
        matches!(self.service.sign_in, SignIn::Page { .. }) && !is_known
    }

    fn set_up(&mut self, sets_up: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.sets_up = sets_up;
        self.turn += 1;
        self.busy = None;
        self.trouble = None;
        self.focus(window, cx);
        cx.notify();
    }

    fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        let first = match &self.service.sign_in {
            _ if self.sets_up => &self.code,
            _ if self.username.read(cx).value().is_empty() => &self.username,
            _ => &self.password,
        };
        first.focus_handle(cx).focus(window, cx);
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

    /// What Enter and the main button do.
    fn go_on(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        match self.service.sign_in {
            _ if self.sets_up => self.register(window, cx),
            SignIn::Password { .. } => self.sign_in(window, cx),
            SignIn::Page { .. } if !self.is_unknown() => self.open_page(window, cx),
            _ => cx.emit(Went::Back),
        }
    }

    fn sign_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let read = |field: &Entity<InputState>| field.read(cx).value().trim().to_owned();
        let place = |field| Some(read(field)).filter(|place| self.needs_places && !place.is_empty());
        let places: Vec<_> = self.places.iter().map(place).collect();
        let account = NewAccount {
            service: self.service.id.clone(),
            address: places.first().cloned().flatten(),
            username: read(&self.username),
            password: self.password.read(cx).value().to_string(),
        };
        if account.username.is_empty() || account.password.is_empty() {
            self.trouble = Some("It needs your name there and a password.".into());
            cx.notify();
            return;
        }
        let call = P::sign_in(Account::session(cx), account, places);
        let done = |this: &mut Self, opened, window: &mut Window, cx: &mut Context<Self>| {
            this.password.update(cx, |field, cx| field.set_value("", window, cx));
            cx.emit(Went::Opened(opened));
        };
        self.run(call, done, window, cx);
        // If its name does not lead there, somebody has to say where it is.
        self.needs_places |= self.service.id == OTHER;
    }

    /// Opens the page of the service, and waits here until somebody signed in there.
    fn open_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let username = Some(self.username.read(cx).value().trim().to_owned()).filter(|name| name.contains('@'));
        let (session, id) = (Account::session(cx), self.service.id.clone());
        let begin = {
            let session = session.clone();
            async move { PageSignIn::begin(&session, P::WHAT, &id, username).await }
        };
        let done = move |this: &mut Self, page: PageSignIn, window: &mut Window, cx: &mut Context<Self>| {
            cx.open_url(page.address());
            let call = async move {
                match page.answer().await {
                    Some(answer) => P::finish(session, answer).await.map(Some),
                    None => Ok(None),
                }
            };
            let done = |this: &mut Self, opened: Option<P::Opened>, window: &mut Window, cx: &mut Context<Self>| {
                match opened {
                    Some(opened) => cx.emit(Went::Opened(opened)),
                    None => this.trouble = Some("Nobody signed in. Please try again.".into()),
                }
                // They are still in the browser.
                window.activate_window();
            };
            this.run(call, done, window, cx);
        };
        self.run(begin, done, window, cx);
    }

    fn register(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let read = |field: &Entity<InputState>| field.read(cx).value().trim().to_owned();
        let secret = Some(read(&self.secret)).filter(|secret| !secret.is_empty());
        let registration = Registration { id: read(&self.code), secret };
        let (session, id) = (Account::session(cx), self.service.id.clone());
        let call = async move {
            session.register_service(&id, &registration).await?;
            P::services(session).await
        };
        let done = |this: &mut Self, services: Vec<Service>, window: &mut Window, cx: &mut Context<Self>| {
            this.secret.update(cx, |field, cx| field.set_value("", window, cx));
            if let Some(service) = services.iter().find(|service| service.id == this.service.id) {
                this.service = service.clone();
            }
            cx.emit(Went::Known(services));
            this.set_up(false, window, cx);
        };
        self.run(call, done, window, cx);
    }

    // Drawing

    fn asks(&self, cx: &mut Context<Self>) -> AnyElement {
        let service = &self.service;
        let form = div().flex().flex_col().gap(px(16.));
        let title = format!("Sign in to {}", if service.id == OTHER { "your account" } else { &service.name });
        match &service.sign_in {
            SignIn::Password { about, link } => {
                let places = P::PLACES.iter().zip(&self.places).filter(|_| self.needs_places);
                let places = places.map(|(place, state)| {
                    Field::new(state, place.label).icon(Icon::Globe).hint(place.hint).into_any_element()
                });
                form.child(service_head(service, title, P::WITH_PASSWORD, cx))
                    .children(about.clone().map(|about| help(about, vec![], link.clone(), cx)))
                    .children(places.collect::<Vec<_>>())
                    .child(Field::new(&self.username, P::NAME).icon(Icon::Person))
                    .child(Field::new(&self.password, "Password").icon(Icon::Key).password())
                    .children(self.setup_button(format!("Let everyone here sign in on the page of {}", service.name), cx))
            }
            SignIn::Page { .. } if self.is_unknown() => {
                let name = &service.name;
                let words = format!(
                    "{name} only lets programs in that it knows, and it does not know your hub yet. Whoever runs your \
                     hub can change that here, once for everybody."
                );
                form.child(service_head(service, title, P::ON_PAGE, cx)).child(help(words, vec![], None, cx))
            }
            SignIn::Page { about } => {
                let name = &service.name;
                let words = format!(
                    "{name} only lets people sign in on its own page, so that one opens in your browser. Your hub never \
                     sees the password."
                );
                let steps = about.iter().cloned().collect();
                let is_waiting = self.busy.is_some();
                form.child(service_head(service, title, P::ON_PAGE, cx))
                    .child(help(words, steps, None, cx))
                    .children(self.setup_button("Change the codes of your hub".into(), cx).filter(|_| !is_waiting))
                    .when(is_waiting, |this| {
                        let words = format!("Sign in on the page of {name}. This goes on by itself when you are done.");
                        this.child(div().text_body(&cx.style()).child(words))
                    })
            }
            SignIn::OnlyLink { about, link } => {
                form.child(service_head(service, title, "", cx)).child(help(about.clone(), vec![], link.clone(), cx))
            }
            SignIn::Unknown => form.child(help("Update this app to use this service.".into(), vec![], None, cx)),
        }
        .into_any_element()
    }

    /// Only the owner can make the hub known to a service.
    fn setup_button(&self, label: String, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.service.setup.is_none() || !is_owner(cx) {
            return None;
        }
        let button = Button::new("set-up", label)
            .kind(Kind::Subtle)
            .icon(Icon::Key)
            .on_click(cx.listener(|this, _, window, cx| this.set_up(true, window, cx)));
        Some(div().flex().child(button).into_any_element())
    }

    fn setup_form(&self, cx: &App) -> AnyElement {
        let service = &self.service;
        let title = format!("Make your hub known to {}", service.name);
        let help = service.setup.clone().map(|setup| help(setup.about, setup.steps, Some(setup.link), cx));
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(service_head(service, title, "Once, for everybody at home.", cx))
            .children(help)
            .child(Field::new(&self.code, "Client ID").icon(Icon::Person))
            .child(Field::new(&self.secret, "Client secret").icon(Icon::Key).password())
            .into_any_element()
    }

    fn buttons(&self, cx: &mut Context<Self>) -> AnyElement {
        let is_waiting = self.busy.is_some();
        let main = match self.service.sign_in {
            _ if self.sets_up => Some("Save".to_owned()),
            SignIn::Password { .. } => Some("Sign in".into()),
            SignIn::Page { .. } if self.is_unknown() => None,
            SignIn::Page { .. } if is_waiting => Some("Waiting for you".into()),
            SignIn::Page { .. } => Some(format!("Open {}", self.service.name)),
            _ => None,
        };
        let back = Button::new("back", "Back").on_click(cx.listener(|this, _, window, cx| {
            this.busy = None;
            let can_sign_in = matches!(this.service.sign_in, SignIn::Password { .. } | SignIn::Page { .. });
            if this.sets_up && can_sign_in && !this.is_unknown() {
                this.set_up(false, window, cx);
            } else {
                cx.emit(Went::Back);
            }
        }));
        match main {
            Some(label) => {
                let main = Button::new("go-on", label)
                    .primary()
                    .busy(is_waiting)
                    .on_click(cx.listener(|this, _, window, cx| this.go_on(window, cx)));
                dialog_buttons(main, back, None, cx).into_any_element()
            }
            None => div().flex().justify_end().child(back).into_any_element(),
        }
    }
}

fn is_owner(cx: &App) -> bool {
    cx.global::<Account>().me.role == Role::Owner
}

impl<P: Purpose> Render for SignInForm<P> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = if self.sets_up { self.setup_form(cx) } else { self.asks(cx) };
        let content = div().child(content).rise(("sign-in", self.turn), 0);
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(dialog_content(content, window, cx))
            .children(self.trouble.clone().map(|words| Notice::new(Tone::Critical, words)))
            .child(self.buttons(cx))
    }
}
