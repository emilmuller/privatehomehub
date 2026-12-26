use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, EventEmitter, Focusable, SharedString, Task, Window, div, px};
use hub_app::{Account, failure, online};
use hub_client::{
    Error, PageSignIn,
    protocol::accounts::{NewAccount, OpenedAccount, Part, Places, Registration, Service, SignIn},
};
use hub_ui::{
    ActiveStyle, Button, Field, Icon, Kind, Notice, StyledText, Tone, dialog_buttons, dialog_content, motion::Appears,
    on_off, smooth,
};
use uuid::Uuid;

use crate::{OTHER, help, parts::about, service_head};

/// What is known when somebody begins to sign in.
#[derive(Clone)]
pub struct Asks {
    pub service: Service,
    /// Who they are there, as far as somebody knows.
    pub username: String,
    /// What the hub should do with the account.
    pub parts: Vec<Part>,
    /// What people can still turn on or off here. The others are clear from where they came from.
    pub choices: Vec<Part>,
    /// Nobody could find out where these are.
    pub needs_places: Vec<Part>,
    /// The account to sign in to again, if it has to be that one.
    pub account: Option<Uuid>,
    /// Why they have to.
    pub trouble: Option<SharedString>,
    /// Whether there is something to go back to.
    pub goes_back: bool,
    /// Whether somebody can also add a calendar with a link, where that is of any use.
    pub takes_link: bool,
}

/// What came of it.
pub enum Signed {
    In(Box<OpenedAccount>),
    /// They would rather use a link.
    Link,
    Back,
}

/// Everything a dialog needs to sign somebody in to a service, with its buttons.
pub struct SignInForm {
    asks: Asks,
    /// An administrator makes the hub known to the service.
    sets_up: bool,
    /// Counts up, so that every step comes in anew.
    turn: usize,
    username: Entity<InputState>,
    password: Entity<InputState>,
    places: PlaceFields,
    /// The codes that a service gave to this hub.
    code: Entity<InputState>,
    secret: Entity<InputState>,
    /// What is going on. Nobody wants the answer any more once this is gone.
    busy: Option<Task<()>>,
    trouble: Option<SharedString>,
}

impl EventEmitter<Signed> for SignInForm {}

impl SignInForm {
    pub fn new(asks: Asks, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let field = |example: &'static str, window: &mut Window, cx: &mut Context<Self>| {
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
        let username = field("you@example.com", window, cx);
        username.update(cx, |state, cx| state.set_value(asks.username.clone(), window, cx));
        let password = field("Paste it here", window, cx);
        let (code, secret) = (field("Client ID", window, cx), field("Client secret", window, cx));
        for hidden in [&password, &secret] {
            hidden.update(cx, |state, cx| state.set_masked(true, window, cx));
        }
        let mut places = |example| field(example, window, cx);
        let mut this = Self {
            sets_up: false,
            turn: 0,
            username,
            password,
            places: PlaceFields::new(&mut places),
            code,
            secret,
            busy: None,
            trouble: asks.trouble.clone(),
            asks,
        };
        // Its page would not let anybody in yet.
        this.sets_up = this.is_unknown() && is_in_charge(cx);
        this.focus(window, cx);
        this
    }

    fn service(&self) -> &Service {
        &self.asks.service
    }

    /// Whether the service has a page to sign in, but does not know the hub.
    fn is_unknown(&self) -> bool {
        let is_known = self.service().setup.as_ref().is_none_or(|setup| setup.is_done);
        matches!(self.service().sign_in, SignIn::Page { .. }) && !is_known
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
        let first = match &self.service().sign_in {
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
                    Err(error) => {
                        this.trouble = Some(failure(&error, cx));
                        // If the name does not lead there, somebody has to say where it is.
                        if this.service().id == OTHER {
                            this.asks.needs_places = this.service().parts.clone();
                        }
                    }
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
        match self.service().sign_in {
            _ if self.sets_up => self.register(window, cx),
            _ if self.asks.parts.is_empty() => {
                self.trouble = Some("Choose what to use this account for.".into());
                cx.notify();
            }
            SignIn::Password { .. } => self.sign_in(window, cx),
            SignIn::Page { .. } if !self.is_unknown() => self.open_page(window, cx),
            _ => cx.emit(Signed::Back),
        }
    }

    fn sign_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let account = NewAccount {
            service: self.service().id.clone(),
            username: read(&self.username, cx),
            password: self.password.read(cx).value().to_string(),
            parts: self.asks.parts.clone(),
            places: self.places.read(&self.places_asked(), cx),
        };
        if account.username.is_empty() || account.password.is_empty() {
            self.trouble = Some("Enter your username and password.".into());
            cx.notify();
            return;
        }
        let session = Account::session(cx);
        let call = async move { session.open_account(&account).await };
        let done = |this: &mut Self, opened, window: &mut Window, cx: &mut Context<Self>| {
            this.password.update(cx, |field, cx| field.set_value("", window, cx));
            cx.emit(Signed::In(Box::new(opened)));
        };
        self.run(call, done, window, cx);
    }

    /// Opens the page of the service, and waits here until somebody signed in there.
    fn open_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let username = Some(read(&self.username, cx)).filter(|name| name.contains('@'));
        let (session, id) = (Account::session(cx), self.service().id.clone());
        let begin = {
            let (session, parts, account) = (session.clone(), self.asks.parts.clone(), self.asks.account);
            async move { PageSignIn::begin(&session, &id, parts, username, account).await }
        };
        let done = move |this: &mut Self, page: PageSignIn, window: &mut Window, cx: &mut Context<Self>| {
            cx.open_url(page.address());
            let call = async move {
                match page.answer().await {
                    Some(answer) => session.finish_sign_in(&answer).await.map(Some),
                    None => Ok(None),
                }
            };
            let done = |this: &mut Self, opened: Option<_>, window: &mut Window, cx: &mut Context<Self>| {
                match opened {
                    Some(opened) => cx.emit(Signed::In(Box::new(opened))),
                    None => this.trouble = Some("The sign-in wasn't completed. Try again.".into()),
                }
                // They are still in the browser.
                window.activate_window();
            };
            this.run(call, done, window, cx);
        };
        self.run(begin, done, window, cx);
    }

    fn register(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let secret = Some(read(&self.secret, cx)).filter(|secret| !secret.is_empty());
        let registration = Registration { id: read(&self.code, cx), secret };
        let (session, id) = (Account::session(cx), self.service().id.clone());
        let call = async move {
            session.register_service(&id, &registration).await?;
            session.account_services().await
        };
        let done = |this: &mut Self, services: Vec<Service>, window: &mut Window, cx: &mut Context<Self>| {
            this.secret.update(cx, |field, cx| field.set_value("", window, cx));
            if let Some(service) = services.into_iter().find(|service| service.id == this.service().id) {
                this.asks.service = service;
            }
            this.set_up(false, window, cx);
        };
        self.run(call, done, window, cx);
    }

    /// The parts for which somebody has to say where they are.
    fn places_asked(&self) -> Vec<Part> {
        let asks = &self.asks;
        asks.parts.iter().copied().filter(|part| asks.needs_places.contains(part)).collect()
    }

    // Drawing

    fn asks(&self, cx: &mut Context<Self>) -> AnyElement {
        let service = self.service();
        let form = div().flex().flex_col().gap(px(16.));
        let title = match self.asks.account {
            Some(_) => format!("Sign in to {} again", if service.id == OTHER { "this account" } else { &service.name }),
            None => format!("Sign in to {}", if service.id == OTHER { "your account" } else { &service.name }),
        };
        let has_mail = self.asks.parts.contains(&Part::Mail);
        match &service.sign_in {
            SignIn::Password { about, link } => {
                let caption = "Only you can see this account. Your password is stored encrypted on your hub.";
                let has_address = has_mail || service.id != OTHER;
                let name = if has_address { "Your email address" } else { "Email address or username" };
                let username =
                    Field::new(&self.username, name).icon(Icon::Person).disabled(self.asks.account.is_some());
                form.child(service_head(service, title, caption, cx))
                    .children(about.clone().map(|about| help(about, vec![], link.clone(), cx)))
                    .child(username)
                    .child(Field::new(&self.password, "Password").icon(Icon::Key).password())
                    .children(self.uses(cx))
                    .child(self.places.show(
                        &self.places_asked(),
                        Some("Your hub looks for servers that you leave empty."),
                        cx,
                    ))
                    .children(self.places_button(cx))
                    .children(self.link_button(cx))
                    .children(self.setup_button(format!("Let everyone at home sign in to {}", service.name), cx))
            }
            SignIn::Page { .. } if self.is_unknown() => {
                let name = &service.name;
                let words = format!(
                    "{name} requires your hub to be registered first. An administrator can do this here, once for \
                     everyone."
                );
                form.child(service_head(service, title, self.who_sees_it(), cx)).child(help(words, vec![], None, cx))
            }
            SignIn::Page { about } => {
                let name = &service.name;
                let words = format!("You'll sign in to {name} in your browser. Your hub never sees your password.");
                let steps = about.iter().cloned().collect();
                let is_waiting = self.busy.is_some();
                form.child(service_head(service, title, self.who_sees_it(), cx))
                    .children(self.uses(cx))
                    .child(help(words, steps, None, cx))
                    .children(self.setup_button("Edit client ID and secret".into(), cx).filter(|_| !is_waiting))
                    .when(is_waiting, |this| {
                        let words = format!("Finish signing in on the {name} page. The app continues automatically.");
                        this.child(div().text_body(&cx.style()).child(words))
                    })
            }
            SignIn::Unknown => form.child(help("Update the app to use this service.".into(), vec![], None, cx)),
        }
        .into_any_element()
    }

    fn who_sees_it(&self) -> &'static str {
        match self.asks.parts[..] {
            [Part::Models] => "Only your requests use this plan.",
            _ => "Only you can see this account.",
        }
    }

    /// What to use the account for, as far as somebody can choose it.
    fn uses(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.asks.choices.is_empty() {
            return None;
        }
        let style = cx.style();
        let rows = self.asks.choices.iter().enumerate().map(|(index, &part)| {
            let (about, is_on) = (about(part), self.asks.parts.contains(&part));
            let turn = cx.listener(move |this, on: &bool, _, cx| {
                this.asks.parts.retain(|other| *other != part);
                if *on {
                    this.asks.parts.push(part);
                    this.asks.parts.sort();
                }
                this.trouble = None;
                cx.notify();
            });
            div()
                .flex()
                .items_center()
                .gap(px(12.))
                .px(px(14.))
                .py(px(10.))
                .when(index > 0, |this| this.border_t_1().border_color(style.colors.divider))
                .child(about.icon.size(px(18.)).text_color(style.colors.text_secondary))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(div().text_body(&style).child(about.name))
                        .child(div().text_caption(&style).child(about.does)),
                )
                .child(on_off(("use", index), about.name, is_on, cx, move |on, window, cx| turn(&on, window, cx)))
        });
        let rows: Vec<_> = rows.collect();
        let label = if self.asks.choices.len() > 1 { "Use this account for" } else { "Also use this account for" };
        let card = div()
            .flex()
            .flex_col()
            .rounded(style.metrics.card_radius)
            .bg(style.colors.card)
            .border_1()
            .border_color(style.colors.card_border)
            .children(rows);
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(5.))
                .child(div().text_label(&style).child(label))
                .child(card)
                .into_any_element(),
        )
    }

    /// The hub finds most servers. Whoever knows them can still say it right away.
    fn places_button(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.service().id != OTHER || !self.asks.needs_places.is_empty() {
            return None;
        }
        let button = Button::new("servers", "Enter server settings").kind(Kind::Subtle).icon(Icon::Server);
        let button = button.on_click(cx.listener(|this, _, _, cx| {
            this.asks.needs_places = this.service().parts.clone();
            cx.notify();
        }));
        Some(div().flex().child(button).into_any_element())
    }

    fn link_button(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.asks.service.calendar_link.as_ref().filter(|_| self.asks.takes_link)?;
        let button = Button::new("link", "Use a link instead").kind(Kind::Subtle).icon(Icon::Link);
        let button = button.on_click(cx.listener(|_, _, _, cx| cx.emit(Signed::Link)));
        Some(div().flex().child(button).into_any_element())
    }

    /// Only administrators can make the hub known to a service.
    fn setup_button(&self, label: String, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.service().setup.is_none() || !is_in_charge(cx) {
            return None;
        }
        let button = Button::new("set-up", label)
            .kind(Kind::Subtle)
            .icon(Icon::Key)
            .on_click(cx.listener(|this, _, window, cx| this.set_up(true, window, cx)));
        Some(div().flex().child(button).into_any_element())
    }

    fn setup_form(&self, cx: &App) -> AnyElement {
        let service = self.service();
        let title = format!("Register your hub with {}", service.name);
        let help = service.setup.clone().map(|setup| help(setup.about, setup.steps, Some(setup.link), cx));
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(service_head(service, title, "You only need to do this once for your home.", cx))
            .children(help)
            .child(Field::new(&self.code, "Client ID").icon(Icon::Person))
            .child(Field::new(&self.secret, "Client secret").icon(Icon::Key).password())
            .into_any_element()
    }

    fn buttons(&self, cx: &mut Context<Self>) -> AnyElement {
        let is_waiting = self.busy.is_some();
        let main = match self.service().sign_in {
            _ if self.sets_up => Some("Save".to_owned()),
            SignIn::Password { .. } => Some("Sign in".into()),
            SignIn::Page { .. } if self.is_unknown() => None,
            SignIn::Page { .. } if is_waiting => Some("Waiting for sign-in…".into()),
            SignIn::Page { .. } => Some(format!("Continue with {}", self.service().name)),
            _ => None,
        };
        let back =
            if self.asks.goes_back || self.sets_up { Button::new("back", "Back") } else { Button::cancel("back") };
        let back = back.on_click(cx.listener(|this, _, window, cx| {
            this.busy = None;
            let can_sign_in = matches!(this.service().sign_in, SignIn::Password { .. } | SignIn::Page { .. });
            if this.sets_up && can_sign_in && !this.is_unknown() {
                this.set_up(false, window, cx);
            } else {
                cx.emit(Signed::Back);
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

fn is_in_charge(cx: &App) -> bool {
    cx.global::<Account>().me.role.is_in_charge()
}

fn read(field: &Entity<InputState>, cx: &App) -> String {
    field.read(cx).value().trim().to_owned()
}

/// The fields for where things are. Most people never see them.
pub(crate) struct PlaceFields([Vec<Entity<InputState>>; 2]);

impl PlaceFields {
    /// `field` makes one with this example in it.
    pub fn new(field: &mut dyn FnMut(&'static str) -> Entity<InputState>) -> Self {
        Self(crate::PARTS.map(|part| about(part).places.iter().map(|place| field(place.example)).collect()))
    }

    /// What somebody typed for these parts.
    pub fn read(&self, parts: &[Part], cx: &App) -> Places {
        let typed = |part: Part, at: usize| {
            let fields = parts.contains(&part).then(|| self.of(part))?;
            Some(read(fields.get(at)?, cx)).filter(|place| !place.is_empty())
        };
        Places { calendars: typed(Part::Calendars, 0), mail: typed(Part::Mail, 0), sends: typed(Part::Mail, 1) }
    }

    pub fn of(&self, part: Part) -> &[Entity<InputState>] {
        crate::PARTS.iter().position(|known| *known == part).map_or(&[], |at| &self.0[at])
    }

    /// The fields for these parts, with a line above them.
    pub fn show(&self, parts: &[Part], words: Option<&'static str>, cx: &App) -> impl IntoElement + use<> {
        let fields = parts.iter().flat_map(|part| about(*part).places.iter().zip(self.of(*part)));
        let fields = fields.map(|(place, state)| Field::new(state, place.label).icon(Icon::Globe).hint(place.hint));
        let words = words.map(|words| div().text_caption(&cx.style()).child(words));
        smooth("places").in_gap(px(16.)).children(
            (!parts.is_empty())
                .then(|| div().flex().flex_col().gap(px(16.)).children(words).children(fields.collect::<Vec<_>>())),
        )
    }
}

impl Render for SignInForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = if self.sets_up { self.setup_form(cx) } else { self.asks(cx) };
        let content = div().child(content).appears(("sign-in", self.turn));
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(dialog_content(content, window, cx))
            .children(self.trouble.clone().map(|words| Notice::new(Tone::Critical, words)))
            .child(self.buttons(cx))
    }
}
