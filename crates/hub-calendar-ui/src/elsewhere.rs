//! Adding calendars that live somewhere else: paste a link, or sign in to the account they are in.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, BoxShadow, Context, Entity, FocusHandle, Focusable, FontWeight, Hsla, Pixels, SharedString,
    Window, div, linear_color_stop, linear_gradient, px, rgb, white,
};
use hub_app::{Account, Loaded, failure, online};
use hub_client::PageSignIn;
use hub_client::protocol::{
    Role,
    accounts::{NewAccount, Registration, Service, SignIn},
    calendar::*,
};
use hub_ui::{
    ActiveStyle, Button, Choice, Field, Icon, Kind, Notice, StyledText, Tone, close_dialog, colors_of, dialog_buttons,
    dialog_content, motion::Rise,
};
use uuid::Uuid;

use crate::{
    page::Known,
    tint::{COLORS, Tint, color_dots},
    words,
};

/// The service people name themselves.
const OTHER: &str = "other";

/// Where somebody is on the way to their calendar.
enum Step {
    /// What do you have?
    Begin,
    /// Somebody publishes this one.
    Link {
        address: String,
        events: usize,
        next: Vec<Occurrence>,
    },
    SignIn {
        service: Service,
    },
    /// The owner makes the hub known to a service.
    Setup {
        service: Service,
    },
    /// The account is open. Which of its calendars?
    Pick {
        found: AccountCalendars,
        picked: Vec<String>,
    },
}

pub struct Elsewhere {
    known: Known,
    step: Step,
    /// Counts up, so that every step comes in anew.
    turn: usize,
    services: Loaded<Vec<Service>>,
    accounts: Loaded<Vec<AccountCalendars>>,
    /// A link or an email address.
    typed: Entity<InputState>,
    name: Entity<InputState>,
    username: Entity<InputState>,
    password: Entity<InputState>,
    /// Where another service is. Most people never see this.
    place: Entity<InputState>,
    needs_place: bool,
    /// The codes that a service gave to this hub.
    code: Entity<InputState>,
    secret: Entity<InputState>,
    audience: Audience,
    color: String,
    /// The account somebody wants to disconnect, until they are sure.
    leaving: Option<Uuid>,
    busy: bool,
    trouble: Option<SharedString>,
}

impl Elsewhere {
    pub fn new(known: Known, window: &mut Window, cx: &mut Context<Self>) -> Self {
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
        let typed = field("https://school.example/calendar.ics or you@icloud.com", window, cx);
        let (name, username) = (field("Name", window, cx), field("you@example.com", window, cx));
        let (password, place) = (field("Paste or type it", window, cx), field("caldav.example.com", window, cx));
        let (code, secret) = (field("Client ID", window, cx), field("Client secret", window, cx));
        for hidden in [&password, &secret] {
            hidden.update(cx, |state, cx| state.set_masked(true, window, cx));
        }
        let session = Account::session(cx);
        Loaded::fetch(cx, |this: &mut Self| &mut this.services, async move { session.calendar_services().await });
        let session = Account::session(cx);
        Loaded::fetch(cx, |this: &mut Self| &mut this.accounts, async move { session.calendar_accounts().await });
        let used: Vec<&String> = known.calendars.iter().map(|calendar| &calendar.details.color).collect();
        let free = COLORS.iter().find(|color| !used.iter().any(|used| used.eq_ignore_ascii_case(color)));
        Self {
            color: free.unwrap_or(&COLORS[0]).to_string(),
            known,
            step: Step::Begin,
            turn: 0,
            services: Loaded::Loading,
            accounts: Loaded::Loading,
            typed,
            name,
            username,
            password,
            place,
            needs_place: false,
            code,
            secret,
            // Somebody's own account is their own business until they say otherwise.
            audience: Audience::OnlyMe,
            leaving: None,
            busy: false,
            trouble: None,
        }
    }

    /// Whether nobody has gone anywhere yet.
    pub fn begins(&self) -> bool {
        matches!(self.step, Step::Begin)
    }

    fn run<T: Send + 'static>(
        &mut self,
        call: impl Future<Output = Result<T, hub_client::Error>> + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.busy = true;
        self.trouble = None;
        let (call, turn) = (online(cx, call), self.turn);
        cx.spawn_in(window, async move |this, cx| {
            let answer = call.await;
            this.update_in(cx, |this, window, cx| {
                // Somebody who went back does not want the answer any more.
                if this.turn != turn {
                    return;
                }
                this.busy = false;
                match answer {
                    Ok(value) => done(this, value, window, cx),
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    fn show(&mut self, step: Step, window: &mut Window, cx: &mut Context<Self>) {
        self.turn += 1;
        self.busy = false;
        self.trouble = None;
        let first = match &step {
            Step::Begin => Some(&self.typed),
            Step::SignIn { service } if matches!(service.sign_in, SignIn::OnlyLink { .. }) => Some(&self.typed),
            Step::SignIn { .. } if self.username.read(cx).value().is_empty() => Some(&self.username),
            Step::SignIn { .. } => Some(&self.password),
            Step::Setup { .. } => Some(&self.code),
            Step::Link { .. } | Step::Pick { .. } => None,
        };
        if let Some(first) = first {
            first.focus_handle(cx).focus(window, cx);
        }
        self.step = step;
        cx.notify();
    }

    /// What Enter and the main button do.
    fn go_on(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        match &self.step {
            Step::Begin => self.find(window, cx),
            Step::Link { .. } => self.follow(window, cx),
            Step::SignIn { service } => match service.sign_in {
                SignIn::Password { .. } => self.sign_in(window, cx),
                SignIn::Page { .. } => self.open_page(window, cx),
                _ => self.find(window, cx),
            },
            Step::Setup { .. } => self.set_up(window, cx),
            Step::Pick { .. } => self.connect(window, cx),
        }
    }

    fn find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.typed.read(cx).value().trim().to_owned();
        if text.is_empty() {
            self.trouble = Some("Paste a link or type your email address first.".into());
            cx.notify();
            return;
        }
        let session = Account::session(cx);
        let call = async move { session.find_calendar(&text).await };
        let done = |this: &mut Self, found: FoundCalendar, window: &mut Window, cx: &mut Context<Self>| match found {
            FoundCalendar::Link { address, name, events, next } => {
                this.name.update(cx, |field, cx| field.set_value(name, window, cx));
                this.show(Step::Link { address, events, next }, window, cx);
            }
            FoundCalendar::Account { service, username } => {
                this.username.update(cx, |field, cx| field.set_value(username, window, cx));
                this.begin_sign_in(service, window, cx);
            }
        };
        self.run(call, done, window, cx);
    }

    fn begin_sign_in(&mut self, service: Service, window: &mut Window, cx: &mut Context<Self>) {
        self.password.update(cx, |field, cx| field.set_value("", window, cx));
        // An email address says where the account is, unless somebody already had to tell.
        let says_where = self.username.read(cx).value().contains('@') && self.place.read(cx).value().is_empty();
        self.needs_place = service.id == OTHER && !says_where;
        self.show(Step::SignIn { service }, window, cx);
    }

    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Step::Link { address, .. } = &self.step else { return };
        let details = CalendarDetails {
            name: self.name.read(cx).value().trim().to_owned(),
            description: String::new(),
            color: self.color.clone(),
            icon: None,
            people: vec![],
            content: CalendarContent::Followed { address: address.clone() },
        };
        let (session, audience) = (Account::session(cx), self.audience);
        let call = async move { session.add_calendar(&NewCalendar { audience, details }).await };
        self.run(call, |_, _, window, cx| close_dialog(window, cx), window, cx);
    }

    fn sign_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Step::SignIn { service } = &self.step else { return };
        let read = |field: &Entity<InputState>| field.read(cx).value().trim().to_owned();
        let place = Some(read(&self.place)).filter(|place| self.needs_place && !place.is_empty());
        let account = NewAccount {
            service: service.id.clone(),
            address: place,
            username: read(&self.username),
            password: self.password.read(cx).value().to_string(),
        };
        if account.username.is_empty() || account.password.is_empty() {
            self.trouble = Some("It needs your name there and a password.".into());
            cx.notify();
            return;
        }
        let is_other = service.id == OTHER;
        let session = Account::session(cx);
        let call = async move { session.add_calendar_account(&account).await };
        self.run(call, |this, found, window, cx| this.pick(found, window, cx), window, cx);
        // If its name does not lead there, the address does.
        self.needs_place |= is_other;
    }

    /// Opens the page of the service, and waits here until somebody signed in there.
    fn open_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Step::SignIn { service } = &self.step else { return };
        let username = Some(self.username.read(cx).value().trim().to_owned()).filter(|name| name.contains('@'));
        let (session, id) = (Account::session(cx), service.id.clone());
        let begin = {
            let session = session.clone();
            async move { PageSignIn::begin(&session, &id, username).await }
        };
        let done = move |this: &mut Self, page: PageSignIn, window: &mut Window, cx: &mut Context<Self>| {
            cx.open_url(page.address());
            let call = async move {
                match page.answer().await {
                    Some(answer) => session.finish_calendar_sign_in(&answer).await.map(Some),
                    None => Ok(None),
                }
            };
            let done =
                |this: &mut Self, found: Option<AccountCalendars>, window: &mut Window, cx: &mut Context<Self>| {
                    match found {
                        Some(found) => this.pick(found, window, cx),
                        None => this.trouble = Some("Nobody signed in. Please try again.".into()),
                    }
                    // They are still in the browser.
                    window.activate_window();
                };
            this.run(call, done, window, cx);
        };
        self.run(begin, done, window, cx);
    }

    fn set_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Step::Setup { service } = &self.step else { return };
        let read = |field: &Entity<InputState>| field.read(cx).value().trim().to_owned();
        let secret = Some(read(&self.secret)).filter(|secret| !secret.is_empty());
        let registration = Registration { id: read(&self.code), secret };
        let (session, id) = (Account::session(cx), service.id.clone());
        let call = {
            let id = id.clone();
            async move {
                session.register_service(&id, &registration).await?;
                session.calendar_services().await
            }
        };
        let done = move |this: &mut Self, services: Vec<Service>, window: &mut Window, cx: &mut Context<Self>| {
            let service = services.iter().find(|service| service.id == id).cloned();
            this.services = Loaded::Ready(services);
            this.secret.update(cx, |field, cx| field.set_value("", window, cx));
            if let Some(service) = service {
                this.begin_sign_in(service, window, cx);
            }
        };
        self.run(call, done, window, cx);
    }

    fn pick(&mut self, found: AccountCalendars, window: &mut Window, cx: &mut Context<Self>) {
        self.password.update(cx, |field, cx| field.set_value("", window, cx));
        let new = found.calendars.iter().filter(|calendar| calendar.calendar.is_none());
        let picked = new.map(|calendar| calendar.address.clone()).collect();
        self.show(Step::Pick { found, picked }, window, cx);
    }

    fn connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Step::Pick { found, picked } = &self.step else { return };
        if picked.is_empty() {
            close_dialog(window, cx);
            return;
        }
        let (id, wanted) = (found.account.id, ConnectCalendars { audience: self.audience, addresses: picked.clone() });
        let session = Account::session(cx);
        let call = async move { session.connect_calendars(id, &wanted).await };
        self.run(call, |_, _, window, cx| close_dialog(window, cx), window, cx);
    }

    fn leave(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        let session = Account::session(cx);
        let call = async move {
            session.remove_calendar_account(id).await?;
            session.calendar_accounts().await
        };
        let done = |this: &mut Self, accounts, window: &mut Window, cx: &mut Context<Self>| {
            this.accounts = Loaded::Ready(accounts);
            this.leaving = None;
            this.show(Step::Begin, window, cx);
        };
        self.run(call, done, window, cx);
    }

    fn begin(&self, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let services = self.services.ready().cloned().unwrap_or_default();
        let tiles = services.into_iter().map(|service| {
            let name = if service.id == OTHER { "Other".to_owned() } else { service.name.clone() };
            div()
                .id(SharedString::from(service.id.clone()))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(8.))
                .w(px(62.))
                .py(px(8.))
                .rounded(style.metrics.card_radius)
                .hover(|this| this.bg(style.colors.subtle_hover))
                .active(|this| this.opacity(0.8))
                .cursor_pointer()
                .child(tile(&service, px(40.), cx))
                .child(div().text_caption(&style).child(name))
                .on_click(cx.listener(move |this, _, window, cx| this.begin_sign_in(service.clone(), window, cx)))
        });
        let tiles = div().flex().justify_between().children(tiles.collect::<Vec<_>>());
        let accounts = self.accounts.ready().cloned().unwrap_or_default();
        let rows = accounts.into_iter().map(|found| {
            let count = found.calendars.iter().filter(|calendar| calendar.calendar.is_some()).count();
            let about = match (&found.problem, count) {
                (Some(_), _) => "Needs you to sign in again".to_owned(),
                (None, 0) => "No calendars here yet".into(),
                (None, 1) => "1 calendar here".into(),
                (None, count) => format!("{count} calendars here"),
            };
            let account = found.account.clone();
            div()
                .id(SharedString::from(account.id.to_string()))
                .flex()
                .items_center()
                .gap(px(12.))
                .px(px(10.))
                .py(px(8.))
                .rounded(style.metrics.control_radius)
                .hover(|this| this.bg(style.colors.subtle_hover))
                .cursor_pointer()
                .child(tile(&account.service, px(30.), cx))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(div().text_body(&style).truncate().child(account.username.clone()))
                        .child(div().text_caption(&style).child(about)),
                )
                .child(Icon::ChevronRight.size(px(14.)).text_color(style.colors.text_tertiary))
                .on_click(cx.listener(move |this, _, window, cx| {
                    if found.problem.is_some() {
                        let name = found.account.username.clone();
                        this.username.update(cx, |field, cx| field.set_value(name, window, cx));
                        this.begin_sign_in(found.account.service.clone(), window, cx);
                    } else {
                        this.pick(found.clone(), window, cx);
                    }
                }))
        });
        let rows: Vec<_> = rows.collect();
        let accounts = (!rows.is_empty())
            .then(|| div().flex().flex_col().gap(px(4.)).child(heading("Your accounts", cx)).children(rows));
        div()
            .flex()
            .flex_col()
            .gap(px(18.))
            .child(
                Field::new(&self.typed, "Paste a link, or type your email address")
                    .icon(Icon::Link)
                    .hint("Links come from schools, clubs, and anybody who shares a calendar."),
            )
            .child(
                div().flex().flex_col().gap(px(6.)).child(heading("Or choose where your calendar is", cx)).child(tiles),
            )
            .children(accounts)
            .into_any_element()
    }

    fn link(&self, events: usize, next: &[Occurrence], cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let tint = Tint::of(&self.color, &style);
        let count = match events {
            0 => "Nothing in it yet".to_owned(),
            1 => "1 event".into(),
            count => format!("{count} events"),
        };
        let rows = next.iter().enumerate().map(|(index, occurrence)| {
            div()
                .flex()
                .items_center()
                .gap(px(12.))
                .h(px(34.))
                .child(div().w(px(3.)).h(px(20.)).rounded_full().bg(tint.solid))
                .child(div().flex_1().min_w_0().truncate().text_body(&style).child(occurrence.title.clone()))
                .child(div().flex_none().text_caption(&style).child(words::when(&occurrence.when, self.known.today)))
                .rise(("next", index), index + 1)
        });
        let rows: Vec<_> = rows.collect();
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .px(px(16.))
                    .py(px(12.))
                    .rounded(style.metrics.card_radius)
                    .bg(tint.soft.opacity(0.55))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .pb(px(4.))
                            .text_caption(&style)
                            .child(count)
                            .when(!rows.is_empty(), |this| this.child("·").child("Next up")),
                    )
                    .children(rows),
            )
            .child(
                div()
                    .flex()
                    .gap(px(12.))
                    .child(div().flex_1().min_w_0().child(Field::new(&self.name, "Name")))
                    .child(self.who(cx)),
            )
            .child(self.colors(cx))
            .child(
                div()
                    .text_caption(&style)
                    .child("The hub looks for changes every hour. Only whoever publishes this calendar can change it."),
            )
            .into_any_element()
    }

    fn colors(&self, cx: &mut Context<Self>) -> AnyElement {
        let pick = cx.listener(|this, color: &String, _, cx| {
            this.color = color.clone();
            cx.notify();
        });
        color_dots(&self.color, move |color, window, cx| pick(&color, window, cx), cx)
    }

    fn who(&self, cx: &mut Context<Self>) -> AnyElement {
        let pick = cx.listener(|this, index: &usize, _, cx| {
            this.audience = [Audience::OnlyMe, Audience::Family][*index];
            cx.notify();
        });
        Choice::new(
            "audience",
            vec!["Only you".into(), "The whole family".into()],
            Some(usize::from(self.audience == Audience::Family)),
        )
        .label("Who sees it here")
        .width(px(190.))
        .on_pick(move |index, window, cx| pick(&index, window, cx))
        .into_any_element()
    }

    /// What to know about a service first, and the page where to get what it wants.
    fn help(about: String, steps: Vec<String>, link: Option<String>, cx: &App) -> AnyElement {
        let style = cx.style();
        let is_many = steps.len() > 1;
        let open = link.map(|link| {
            Button::new("open-page", format!("Open {}", host(&link)))
                .icon(Icon::Globe)
                .on_click(move |_, _, cx| cx.open_url(&link))
        });
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .p(px(14.))
            .rounded(style.metrics.card_radius)
            .bg(style.colors.subtle_hover)
            .child(
                div()
                    .flex()
                    .gap(px(10.))
                    .child(Icon::Key.size(px(16.)).text_color(style.colors.accent_text))
                    .child(div().flex_1().min_w_0().text_body(&style).child(about)),
            )
            .children(steps.into_iter().enumerate().map(|(index, step)| {
                let number = is_many.then(|| div().flex_none().w(px(14.)).child(format!("{}.", index + 1)));
                let step = div().flex_1().min_w_0().child(step);
                div().flex().gap(px(8.)).pl(px(26.)).text_body(&style).children(number).child(step)
            }))
            .children(open.map(|open| div().flex().pl(px(26.)).child(open)))
            .into_any_element()
    }

    /// The service with a title, and a line about what is going on.
    fn head(service: &Service, title: String, caption: &'static str, cx: &App) -> AnyElement {
        let style = cx.style();
        div()
            .flex()
            .items_center()
            .gap(px(14.))
            .child(tile(service, px(44.), cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().text_strong(&style).text_as_large_as(px(16.)).child(title))
                    .child(div().text_caption(&style).child(caption)),
            )
            .into_any_element()
    }

    fn sign_in_form(&self, service: &Service, cx: &mut Context<Self>) -> AnyElement {
        let form = div().flex().flex_col().gap(px(16.));
        let sign_in = format!("Sign in to {}", if service.id == OTHER { "your account" } else { &service.name });
        match &service.sign_in {
            SignIn::Password { about, link } => {
                let caption = "Changes go both ways. Your hub keeps the password in its safe.";
                let place = Field::new(&self.place, "Where it is").icon(Icon::Globe).hint(
                    "Its help pages call this the CalDAV address. Leave it empty if your email address is from there.",
                );
                form.child(Self::head(service, sign_in, caption, cx))
                    .children(about.clone().map(|about| Self::help(about, vec![], link.clone(), cx)))
                    .when(self.needs_place, |this| this.child(place))
                    .child(Field::new(&self.username, "Email address or name there").icon(Icon::Person))
                    .child(Field::new(&self.password, "Password").icon(Icon::Key).password())
            }
            SignIn::Page { about } => {
                let name = &service.name;
                let words = format!(
                    "{name} only lets people sign in on its own page, so that one opens in your browser. Your hub never \
                     sees the password."
                );
                let steps = about.iter().cloned().collect();
                form.child(Self::head(service, sign_in, "Changes go both ways.", cx))
                    .child(Self::help(words, steps, None, cx))
                    .children(self.setup_button(service, "Change the codes of your hub".into(), cx).filter(|_| !self.busy))
                    .when(self.busy, |this| {
                        let words = format!("Sign in on the page of {name}. This goes on by itself when you are done.");
                        this.child(div().text_body(&cx.style()).child(words))
                    })
            }
            SignIn::OnlyLink { about, link } => {
                let setup = self.setup_button(service, format!("Let everyone here sign in to {}", service.name), cx);
                let title = format!("Get a link from {}", service.name);
                let caption = "You see everything here. To change something, open it there.";
                form.child(Self::head(service, title, caption, cx))
                    .child(Self::help(about.clone(), vec![], link.clone(), cx))
                    .child(Field::new(&self.typed, "Paste the link here").icon(Icon::Link))
                    .children(setup)
            }
            SignIn::Unknown => form.child(Self::help("Update this app to use this service.".into(), vec![], None, cx)),
        }
        .into_any_element()
    }

    /// Only the owner can make the hub known to a service.
    fn setup_button(&self, service: &Service, label: String, cx: &mut Context<Self>) -> Option<AnyElement> {
        if service.setup.is_none() || cx.global::<Account>().me.role != Role::Owner {
            return None;
        }
        let service = service.clone();
        let button = Button::new("set-up", label).kind(Kind::Subtle).icon(Icon::Key).on_click(
            cx.listener(move |this, _, window, cx| this.show(Step::Setup { service: service.clone() }, window, cx)),
        );
        Some(div().flex().child(button).into_any_element())
    }

    fn setup_form(&self, service: &Service, cx: &mut Context<Self>) -> AnyElement {
        let title = format!("Make your hub known to {}", service.name);
        let help = service.setup.clone().map(|setup| Self::help(setup.about, setup.steps, Some(setup.link), cx));
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(Self::head(service, title, "Once, for everybody at home. Then changes go both ways.", cx))
            .children(help)
            .child(Field::new(&self.code, "Client ID").icon(Icon::Person))
            .child(Field::new(&self.secret, "Client secret").icon(Icon::Key).password())
            .into_any_element()
    }

    fn choose(&self, found: &AccountCalendars, picked: &[String], cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let rows = found.calendars.iter().enumerate().map(|(index, calendar)| {
            let (address, is_here) = (calendar.address.clone(), calendar.calendar.is_some());
            let is_picked = is_here || picked.contains(&address);
            let tint = Tint::of(&calendar.color, &style);
            let about = match (is_here, calendar.can_write) {
                (true, _) => Some("Here already"),
                (false, false) => Some("Only to look at"),
                _ => None,
            };
            div()
                .id(SharedString::from(address.clone()))
                .flex()
                .items_center()
                .gap(px(12.))
                .h(px(40.))
                .px(px(10.))
                .rounded(style.metrics.control_radius)
                .when(!is_here, |this| {
                    this.cursor_pointer().hover(|this| this.bg(c.subtle_hover)).on_click(cx.listener(
                        move |this, _, _, cx| {
                            if let Step::Pick { picked, .. } = &mut this.step {
                                match picked.iter().position(|one| *one == address) {
                                    Some(index) => _ = picked.remove(index),
                                    None => picked.push(address.clone()),
                                }
                            }
                            cx.notify();
                        },
                    ))
                })
                .when(is_here, |this| this.opacity(0.6))
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .size(px(18.))
                        .rounded(px(5.))
                        .border_2()
                        .border_color(tint.solid)
                        .when(is_picked, |this| {
                            this.bg(tint.solid).child(Icon::Check.size(px(12.)).text_color(tint.on_solid))
                        }),
                )
                .child(div().flex_1().min_w_0().truncate().text_body(&style).child(calendar.name.clone()))
                .children(about.map(|about| div().flex_none().text_caption(&style).child(about)))
                .rise(("found", index), index)
        });
        let rows: Vec<_> = rows.collect();
        let account = &found.account;
        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(
                div().flex().items_center().gap(px(14.)).child(tile(&account.service, px(44.), cx)).child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(div().text_strong(&style).text_as_large_as(px(16.)).child("Which calendars?"))
                        .child(div().text_caption(&style).truncate().child(account.username.clone())),
                ),
            )
            .child(div().flex().flex_col().children(rows))
            .when(!picked.is_empty(), |this| this.child(div().flex().child(self.who(cx))))
            .into_any_element()
    }

    fn buttons(&self, cx: &mut Context<Self>) -> AnyElement {
        let back = || {
            Button::new("back", "Back")
                .on_click(cx.listener(|this, _, window, cx| {
                    this.leaving = None;
                    this.show(Step::Begin, window, cx);
                }))
                .into_any_element()
        };
        let main = |label: &str| Button::new("go-on", label.to_owned()).primary().busy(self.busy);
        let go_on = |button: Button| button.on_click(cx.listener(|this, _, window, cx| this.go_on(window, cx)));
        match &self.step {
            Step::Begin => {
                let cancel = Button::new("cancel", "Cancel").on_click(|_, window, cx| close_dialog(window, cx));
                dialog_buttons(go_on(main("Continue")), cancel, None, cx).into_any_element()
            }
            Step::Link { .. } => dialog_buttons(go_on(main("Add calendar")), back(), None, cx).into_any_element(),
            Step::SignIn { service } => {
                let label = match service.sign_in {
                    SignIn::Password { .. } => "Sign in".to_owned(),
                    SignIn::Page { .. } if self.busy => "Waiting for you".into(),
                    SignIn::Page { .. } => format!("Open {}", service.name),
                    _ => "Continue".into(),
                };
                dialog_buttons(go_on(main(&label)), back(), None, cx).into_any_element()
            }
            Step::Setup { .. } => dialog_buttons(go_on(main("Save")), back(), None, cx).into_any_element(),
            Step::Pick { found, picked } => {
                let id = found.account.id;
                if self.leaving == Some(id) {
                    let yes = Button::new("leave", "Disconnect")
                        .kind(Kind::Danger)
                        .busy(self.busy)
                        .on_click(cx.listener(move |this, _, window, cx| this.leave(id, window, cx)));
                    let no = Button::new("stay", "Keep it").on_click(cx.listener(|this, _, _, cx| {
                        this.leaving = None;
                        cx.notify();
                    }));
                    return dialog_buttons(yes, no, None, cx).into_any_element();
                }
                let leave =
                    Button::new("disconnect", "Disconnect account").on_click(cx.listener(move |this, _, _, cx| {
                        this.leaving = Some(id);
                        cx.notify();
                    }));
                let label = match picked.len() {
                    0 => "Done".to_owned(),
                    1 => "Add 1 calendar".into(),
                    count => format!("Add {count} calendars"),
                };
                dialog_buttons(go_on(main(&label)), back(), Some(leave.into_any_element()), cx).into_any_element()
            }
        }
    }
}

impl Focusable for Elsewhere {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.typed.focus_handle(cx)
    }
}

impl Render for Elsewhere {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = match &self.step {
            Step::Begin => self.begin(cx),
            Step::Link { events, next, .. } => self.link(*events, next, cx),
            Step::SignIn { service } => self.sign_in_form(service, cx),
            Step::Setup { service } => self.setup_form(service, cx),
            Step::Pick { found, picked } => self.choose(found, picked, cx),
        };
        let content = div().child(content).rise(("step", self.turn), 0);
        let leaving = self.leaving.is_some().then(|| {
            Notice::new(Tone::Caution, "Its calendars disappear here. Nothing changes in the account itself.")
        });
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(dialog_content(content, window, cx))
            .children(leaving)
            .children(self.trouble.clone().map(|words| Notice::new(Tone::Critical, words)))
            .child(self.buttons(cx))
    }
}

fn heading(words: &'static str, cx: &App) -> impl IntoElement + use<> {
    div().text_caption(&cx.style()).child(words)
}

/// Such as `account.apple.com`.
fn host(link: &str) -> String {
    link.split("://").last().and_then(|rest| rest.split('/').next()).unwrap_or(link).to_owned()
}

/// A service as a rounded tile in its colour. The hub draws no logos of others.
fn tile(service: &Service, size: Pixels, cx: &App) -> impl IntoElement + use<> {
    let two = |light: u32, deep: u32| -> (Hsla, Hsla) { (rgb(light).into(), rgb(deep).into()) };
    let (light, deep) = match service.id.as_str() {
        "icloud" => two(0x6cc4f5, 0x2a7de1),
        "google" => two(0x6aa6ff, 0x2f6fe4),
        "microsoft" => two(0x3fa9f0, 0x0f5fb8),
        "fastmail" => two(0x5b7fd6, 0x2b3f8f),
        "yahoo" => two(0x9a5bf0, 0x5b1fc0),
        "zoho" => two(0xf4a340, 0xd9622b),
        _ => colors_of(&service.name),
    };
    let mark = match service.id.as_str() {
        "icloud" => Icon::Cloud.size(size * 0.54).plain().text_color(white()).into_any_element(),
        OTHER => Icon::Server.size(size * 0.48).plain().text_color(white()).into_any_element(),
        _ => {
            let letter = service.name.chars().take(1).collect::<String>();
            div().text_size(size * 0.48).line_height(size).child(letter).into_any_element()
        }
    };
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(size)
        .rounded(size * 0.26)
        .bg(linear_gradient(150., linear_color_stop(light, 0.), linear_color_stop(deep, 1.)))
        .shadow(vec![BoxShadow::new(px(0.), px(1.), white().opacity(0.35)).inset()])
        .font_family(cx.style().text_font.clone())
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(white())
        .child(mark)
}
