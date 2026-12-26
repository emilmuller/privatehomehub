use std::rc::Rc;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Entity, EventEmitter, Focusable, SharedString, Subscription, Window, div, px,
};
use hub_app::{Account, Loaded, failure, online};
use hub_client::{
    Error,
    protocol::accounts::{
        ACCOUNTS, ConnectedAccount, FoundService, Helps, OpenedAccount, Part, PartProblem, PartState, Places, Service,
    },
};
use hub_ui::{
    ActiveStyle, Asked, Button, Field, Icon, Kind, Notice, StyledText, Tone, close_dialog, dialog_buttons,
    dialog_content, motion::Appears, open_dialog, progress_ring,
};
use uuid::Uuid;

use crate::{
    OTHER, PARTS,
    form::{Asks, PlaceFields, SignInForm, Signed},
    parts::{Settings, about, settings_of},
    service_head, service_tile, service_tiles,
};

/// What somebody wants with an account that is here already.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Look {
    SignIn,
    /// To use it for this, or to choose how.
    Part(Part),
}

/// Where somebody goes from here.
pub enum Went {
    /// To where they came from.
    Back,
    Done,
    /// They would rather add a calendar of this service with a link. Only where [`Steps`] is a part of another dialog.
    Link(Service),
}

enum Step {
    /// Which account?
    Begin,
    SignIn(Entity<SignInForm>),
    /// The hub does something that may take a moment, such as finding out whether an account has calendars.
    Wait {
        account: Option<Box<ConnectedAccount>>,
        look: Look,
    },
    /// The hub gets into the account, but somebody has to say where this is.
    Place {
        account: Box<ConnectedAccount>,
        part: Part,
        why: SharedString,
    },
    /// The account is here. `is_new` says that the hub has just begun with these parts of it.
    Choose {
        account: Box<ConnectedAccount>,
        parts: Vec<(Part, Settings)>,
        problems: Vec<PartProblem>,
        is_new: bool,
    },
}

/// From an email address to an account that is in use, and everything somebody can choose about it later.
pub struct Steps {
    /// What somebody wants an account for. They can choose if this is `None`.
    wants: Option<Part>,
    step: Step,
    /// Counts up, so that every step comes in anew.
    turn: usize,
    /// Whether [`Step::Begin`] is where somebody came from.
    has_begun: bool,
    /// Whether this is a part of another dialog.
    is_inside: bool,
    services: Loaded<Vec<Service>>,
    accounts: Loaded<Vec<ConnectedAccount>>,
    name: Entity<InputState>,
    places: PlaceFields,
    /// Somebody wants to turn off what they look at, until they are sure.
    is_leaving: bool,
    busy: bool,
    trouble: Option<SharedString>,
    _listens: Vec<Subscription>,
}

impl EventEmitter<Went> for Steps {}

/// Asks which account somebody has, and lets the hub into it.
pub fn add_account(wants: Option<Part>, window: &mut Window, cx: &mut App) {
    open(title(wants), move |window, cx| Steps::new(wants, window, cx), true, window, cx);
}

/// The same at a service that somebody clicked.
pub fn add_account_at(service: Service, wants: Option<Part>, window: &mut Window, cx: &mut App) {
    let make = move |window: &mut Window, cx: &mut Context<Steps>| Steps::at(service, wants, window, cx);
    open(title(wants), make, false, window, cx);
}

/// Goes on with an account that is here already.
pub fn look_at(account: Uuid, look: Look, window: &mut Window, cx: &mut App) {
    let title = match look {
        Look::SignIn => "Sign in again",
        Look::Part(Part::Mail) => "Mailbox",
        Look::Part(_) => "Calendars",
    };
    open(title, move |window, cx| Steps::known(account, look, window, cx), false, window, cx);
}

fn title(wants: Option<Part>) -> &'static str {
    if wants == Some(Part::Mail) { "Add mailbox" } else { "Add account" }
}

fn open(
    title: &'static str,
    make: impl FnOnce(&mut Window, &mut Context<Steps>) -> Steps + 'static,
    has_field: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let make = move |window: &mut Window, cx: &mut App| {
        let steps = cx.new(|cx| make(window, cx));
        window.subscribe(&steps, cx, |_, _: &Went, window, cx| close_dialog(window, cx)).detach();
        let name = steps.read(cx).name.focus_handle(cx);
        if has_field { Asked::focused(steps, name) } else { steps.into() }
    };
    open_dialog(title, px(480.), make, window, cx);
}

impl Steps {
    fn new(wants: Option<Part>, window: &mut Window, cx: &mut Context<Self>) -> Self {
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
        Loaded::follow(
            cx,
            &[ACCOUNTS],
            |this: &mut Self| &mut this.services,
            |session| async move { session.account_services_for(&PARTS).await },
        );
        Loaded::follow(
            cx,
            &[ACCOUNTS],
            |this: &mut Self| &mut this.accounts,
            |session| async move { session.accounts().await },
        );
        Self {
            wants,
            step: Step::Begin,
            turn: 0,
            has_begun: true,
            is_inside: false,
            services: Loaded::Loading,
            accounts: Loaded::Loading,
            name: field("you@example.com", window, cx),
            places: PlaceFields::new(&mut |example| field(example, window, cx)),
            is_leaving: false,
            busy: false,
            trouble: None,
            _listens: vec![],
        }
    }

    /// The same as a part of another dialog, so that there is something to go back to.
    fn inside(wants: Part, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self { has_begun: false, is_inside: true, ..Self::new(Some(wants), window, cx) }
    }

    /// Begins at a service, inside another dialog.
    pub fn inside_at(service: Service, wants: Part, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut this = Self::inside(wants, window, cx);
        this.begin_sign_in(service, String::new(), vec![], window, cx);
        this
    }

    /// Goes on with an email address or another name that somebody typed in another dialog.
    pub fn inside_called(name: &str, wants: Part, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut this = Self::inside(wants, window, cx);
        this.name.update(cx, |field, cx| field.set_value(name.to_owned(), window, cx));
        this.step = Step::Wait { account: None, look: Look::Part(wants) };
        this.find(window, cx);
        this
    }

    /// Goes on with an account that is here, inside another dialog.
    pub fn inside_with(account: ConnectedAccount, wants: Part, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut this = Self::inside(wants, window, cx);
        this.go_with(account, Look::Part(wants), window, cx);
        this
    }

    /// Begins at a service that somebody clicked.
    fn at(service: Service, wants: Option<Part>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut this = Self::new(wants, window, cx);
        this.has_begun = false;
        this.begin_sign_in(service, String::new(), vec![], window, cx);
        this
    }

    /// Goes on with an account that is here already.
    fn known(account: Uuid, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut this = Self::new(None, window, cx);
        this.has_begun = false;
        this.fetch(account, look, window, cx);
        this
    }

    fn show(&mut self, step: Step, cx: &mut Context<Self>) {
        self.turn += 1;
        self.busy = false;
        self.trouble = None;
        self.is_leaving = false;
        self.step = step;
        cx.notify();
    }

    fn go_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.has_begun || matches!(self.step, Step::Begin) {
            return cx.emit(Went::Back);
        }
        self.show(Step::Begin, cx);
        self.name.focus_handle(cx).focus(window, cx);
    }

    fn run<T: Send + 'static>(
        &mut self,
        call: impl Future<Output = Result<T, Error>> + Send + 'static,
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

    /// What Enter and the main button do.
    fn go_on(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        match &self.step {
            Step::Begin | Step::Wait { account: None, .. } => self.find(window, cx),
            // It has buttons of its own.
            Step::SignIn(_) => {}
            Step::Wait { account: Some(account), look } => {
                let (account, look) = (account.clone(), *look);
                self.go_with(*account, look, window, cx);
            }
            Step::Place { account, part, .. } => {
                let (account, part) = (account.clone(), *part);
                let places = self.places.read(&[part], cx);
                if places == Places::default() {
                    self.trouble = Some("Enter the server.".into());
                    return cx.notify();
                }
                self.turn_on(*account, part, places, window, cx);
            }
            Step::Choose { .. } => self.save(|_, _, cx| cx.emit(Went::Done), window, cx),
        }
    }

    /// Finds out where the account of a name is, and whether it is here already.
    fn find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.name.read(cx).value().trim().to_owned();
        if name.is_empty() {
            self.trouble = Some("Enter your email address.".into());
            return cx.notify();
        }
        let session = Account::session(cx);
        let call = {
            let name = name.clone();
            async move {
                let found = session.find_service(&name).await?;
                let known = match found.account {
                    Some(id) => Some(session.account(id).await?),
                    None => None,
                };
                Ok((found, known))
            }
        };
        let done = move |this: &mut Self, (found, known), window: &mut Window, cx: &mut Context<Self>| {
            let (found, known): (FoundService, Option<ConnectedAccount>) = (found, known);
            match (known, this.wants) {
                (None, _) => this.begin_sign_in(found.service, name, found.needs_places, window, cx),
                (Some(account), Some(part)) => this.go_with(account, Look::Part(part), window, cx),
                (Some(account), None) if account.uses.iter().any(is_locked_out) => {
                    this.go_with(account, Look::SignIn, window, cx);
                }
                (Some(account), None) => {
                    this.trouble = Some(format!("You're already signed in to {}.", account.username).into());
                }
            }
        };
        self.run(call, done, window, cx);
    }

    fn fetch(&mut self, id: Uuid, look: Look, window: &mut Window, cx: &mut Context<Self>) {
        self.show(Step::Wait { account: None, look }, cx);
        let session = Account::session(cx);
        let call = async move { session.account(id).await };
        let done = move |this: &mut Self, account, window: &mut Window, cx: &mut Context<Self>| {
            this.go_with(account, look, window, cx);
        };
        self.run(call, done, window, cx);
    }

    /// Goes to what comes next with an account that is here.
    fn go_with(&mut self, account: ConnectedAccount, look: Look, window: &mut Window, cx: &mut Context<Self>) {
        let locked_out = account.uses.iter().find_map(|used| match &used.state {
            PartState::SignIn { reason } => Some(reason.clone()),
            _ => None,
        });
        match look {
            Look::Part(part) if account.used_for(part).is_none() => {
                self.turn_on(account, part, Places::default(), window, cx);
            }
            Look::Part(part) if !account.used_for(part).is_some_and(is_locked_out) => {
                self.choose(account, vec![part], vec![], false, window, cx);
            }
            _ => self.sign_in_again(&account, None, locked_out, window, cx),
        }
    }

    fn turn_on(
        &mut self,
        account: ConnectedAccount,
        part: Part,
        places: Places,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !matches!(self.step, Step::Place { .. }) {
            self.show(Step::Wait { account: Some(Box::new(account.clone())), look: Look::Part(part) }, cx);
        }
        let (session, id) = (Account::session(cx), account.id);
        let call = async move { session.turn_on(id, part, places).await };
        let done = move |this: &mut Self, mut opened: OpenedAccount, window: &mut Window, cx: &mut Context<Self>| {
            let Some(problem) = opened.problems.pop() else {
                return this.choose(opened.account, vec![part], vec![], true, window, cx);
            };
            let reason = problem.reason;
            match problem.helps {
                Helps::SignIn => this.sign_in_again(&opened.account, Some(part), Some(reason), window, cx),
                Helps::Place => {
                    if !matches!(this.step, Step::Place { .. }) {
                        let why = format!("{}.", reason.trim_end_matches('.')).into();
                        this.show(Step::Place { account: Box::new(opened.account), part, why }, cx);
                        if let Some(first) = this.places.of(part).first() {
                            first.focus_handle(cx).focus(window, cx);
                        }
                        return;
                    }
                    this.trouble = Some(reason.into());
                }
                Helps::Later => this.trouble = Some(reason.into()),
            }
        };
        self.run(call, done, window, cx);
    }

    fn begin_sign_in(
        &mut self,
        service: Service,
        username: String,
        needs_places: Vec<Part>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let there: Vec<Part> = PARTS.into_iter().filter(|part| service.parts.contains(part)).collect();
        let (parts, choices) = match self.wants {
            Some(part) => (vec![part], there.into_iter().filter(|other| *other != part).collect()),
            // Many have only one thing to offer, and it would be no good beginning with an error.
            None if service.id == OTHER => (vec![Part::Mail], there),
            None if there.len() > 1 => (there.clone(), there),
            None => (there, vec![]),
        };
        let asks = Asks {
            service,
            username,
            parts,
            choices,
            needs_places,
            account: None,
            trouble: None,
            goes_back: self.goes_back(),
            takes_link: self.is_inside && self.wants == Some(Part::Calendars),
        };
        self.sign_in(asks, vec![], window, cx);
    }

    /// `also` is what the hub should do with the account from now on, and did not before.
    fn sign_in_again(
        &mut self,
        account: &ConnectedAccount,
        also: Option<Part>,
        trouble: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let before: Vec<Part> = account.uses.iter().map(|used| used.part).collect();
        // With a password that is only good for the new part, the hub keeps both.
        let parts = if account.has_password && also.is_some() { vec![] } else { before.clone() };
        let asks = Asks {
            service: account.service.clone(),
            username: account.username.clone(),
            parts: parts.into_iter().chain(also).collect(),
            choices: vec![],
            needs_places: vec![],
            account: Some(account.id),
            trouble: trouble.map(Into::into),
            goes_back: self.goes_back(),
            takes_link: false,
        };
        self.sign_in(asks, before, window, cx);
    }

    fn sign_in(&mut self, asks: Asks, before: Vec<Part>, window: &mut Window, cx: &mut Context<Self>) {
        let service = asks.service.clone();
        let form = cx.new(|cx| SignInForm::new(asks, window, cx));
        cx.subscribe_in(&form, window, move |this, _, signed: &Signed, window, cx| match signed {
            Signed::In(opened) => {
                let OpenedAccount { account, problems } = (**opened).clone();
                let new = account.uses.iter().map(|used| used.part).filter(|part| !before.contains(part));
                let new: Vec<Part> = new.collect();
                // Everything goes on as before.
                if new.is_empty() && problems.is_empty() {
                    return cx.emit(Went::Done);
                }
                this.choose(account, new, problems, true, window, cx);
            }
            Signed::Link => cx.emit(Went::Link(service.clone())),
            Signed::Back => this.go_back(window, cx),
        })
        .detach();
        self.show(Step::SignIn(form), cx);
    }

    fn choose(
        &mut self,
        account: ConnectedAccount,
        parts: Vec<Part>,
        problems: Vec<PartProblem>,
        is_new: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let parts = parts.into_iter();
        let parts = parts.filter_map(|part| Some((part, settings_of(part, &account, is_new, window, cx)?)));
        let parts: Vec<_> = parts.collect();
        let this = cx.weak_entity();
        let on_enter: Rc<dyn Fn(&mut Window, &mut App)> = Rc::new(move |window, cx| {
            let _ = this.update(cx, |this, cx| this.go_on(window, cx));
        });
        self._listens = parts.iter().map(|(_, part)| (part.on_enter)(on_enter.clone(), window, cx)).collect();
        self.show(Step::Choose { account: Box::new(account), parts, problems, is_new }, cx);
    }

    /// Keeps what somebody chose, and then does something.
    fn save(
        &mut self,
        then: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        let Step::Choose { parts, .. } = &self.step else { return };
        let saves: Vec<_> = parts.iter().map(|(_, settings)| settings.save.clone()).collect();
        self.busy = true;
        self.trouble = None;
        cx.spawn_in(window, async move |this, cx| {
            let mut answer = Ok(());
            for save in saves {
                let saved = cx.update(|_, cx| save(cx))?;
                answer = answer.and(saved.await);
            }
            this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match answer {
                    Ok(()) => then(this, window, cx),
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    fn leave(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Step::Choose { account, parts, .. } = &self.step else { return };
        let Some((part, _)) = parts.first() else { return };
        let (session, id, part) = (Account::session(cx), account.id, *part);
        let call = async move { session.turn_off(id, part).await };
        self.run(call, |_, (), _, cx| cx.emit(Went::Done), window, cx);
    }

    fn goes_back(&self) -> bool {
        self.has_begun || self.is_inside
    }

    // Drawing

    fn begin(&self, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let services = self.services.ready().cloned().unwrap_or_default();
        let services: Vec<_> = services
            .into_iter()
            .filter(|service| self.wants.is_none_or(|part| service.parts.contains(&part)))
            .collect();
        let pick = cx.listener(|this, service: &Service, window, cx| {
            let name = this.name.read(cx).value().trim().to_owned();
            this.begin_sign_in(service.clone(), name, vec![], window, cx);
        });
        let field = Field::new(&self.name, "Your email address")
            .icon(Icon::Named("mail"))
            .hint("The hub finds the server settings for you.");
        let tiles = service_tiles(&services, pick, cx);
        div()
            .flex()
            .flex_col()
            .gap(px(18.))
            .children(self.known_ones(cx))
            .child(field)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(div().text_caption(&style).child("Or choose your provider"))
                    .child(tiles),
            )
            .into_any_element()
    }

    /// Accounts that are here for something else. One click is enough for those.
    fn known_ones(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let part = self.wants?;
        let accounts = self.accounts.ready()?.iter();
        let accounts =
            accounts.filter(|account| account.used_for(part).is_none() && account.service.parts.contains(&part));
        let rows = accounts.map(|account| {
            let known = account.clone();
            let used = account.uses.iter().map(|used| about(used.part).name).collect::<Vec<_>>().join(" and ");
            account_row(account, format!("Used for {used}"), cx).on_click(cx.listener(move |this, _, window, cx| {
                this.go_with(known.clone(), Look::Part(part), window, cx);
            }))
        });
        let rows: Vec<_> = rows.collect();
        let heading = "Use an account you're signed in to";
        (!rows.is_empty()).then(|| {
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(div().text_caption(&cx.style()).child(heading))
                .children(rows)
                .into_any_element()
        })
    }

    fn waiting(&self, account: Option<&ConnectedAccount>, cx: &App) -> AnyElement {
        let head = account
            .map(|account| service_head(&account.service, account.username.clone(), account.service.name.clone(), cx));
        let ring = self.busy.then(|| {
            div().flex().items_center().justify_center().py(px(18.)).child(progress_ring("waiting", px(26.), cx))
        });
        div().flex().flex_col().gap(px(14.)).children(head).children(ring).into_any_element()
    }

    fn place(&self, account: &ConnectedAccount, part: Part, why: SharedString, cx: &App) -> AnyElement {
        let title = about(part).name;
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(service_head(&account.service, account.username.clone(), title, cx))
            .child(div().text_body(&cx.style()).child(why))
            .child(self.places.show(&[part], None, cx))
            .into_any_element()
    }

    fn choices(
        &self,
        account: &ConnectedAccount,
        parts: &[(Part, Settings)],
        problems: &[PartProblem],
        is_new: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let style = cx.style();
        let caption = match (is_new, parts) {
            (_, [(Part::Calendars, _)]) => "Choose the calendars to sync".into(),
            (true, [_, ..]) if account.service.id == OTHER => "Signed in".into(),
            (true, [_, ..]) => format!("Signed in to {}", account.service.name),
            _ => account.service.name.clone(),
        };
        let problems = problems.iter().map(|problem| {
            let (part, again) = (problem.part, account.clone());
            let link = account.service.calendar_link.as_ref().filter(|_| part == Part::Calendars);
            let more = link.map(|_| " You can also add this calendar with a link in Calendar.").unwrap_or_default();
            Notice::new(Tone::Caution, format!("Couldn't connect {}", about(part).name))
                .text(format!("{}.{more}", problem.reason.trim_end_matches('.')))
                .child(div().pt(px(8.)).flex().child(Button::new(("again", part as usize), "Try again").on_click(
                    cx.listener(move |this, _, window, cx| {
                        let again = again.clone();
                        let go = move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                            this.go_with(again, Look::Part(part), window, cx);
                        };
                        this.save(go, window, cx);
                    }),
                )))
        });
        let problems: Vec<_> = problems.collect();
        let has_names = parts.len() > 1;
        let parts = parts.iter().map(|(part, settings)| {
            let about = about(*part);
            let heading = has_names.then(|| {
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(about.icon.size(px(16.)).text_color(style.colors.text_secondary))
                    .child(div().text_strong(&style).child(about.name))
            });
            div().flex().flex_col().gap(px(10.)).children(heading).child(settings.view.clone())
        });
        div()
            .flex()
            .flex_col()
            .gap(px(20.))
            .child(service_head(&account.service, account.username.clone(), caption, cx))
            .children(parts)
            .children(problems)
            .into_any_element()
    }

    fn buttons(&self, cx: &mut Context<Self>) -> AnyElement {
        let main = |label: &'static str, cx: &mut Context<Self>| {
            Button::new("go-on", label)
                .primary()
                .busy(self.busy)
                .on_click(cx.listener(|this, _, window, cx| this.go_on(window, cx)))
        };
        let goes_back = if matches!(self.step, Step::Begin) { self.is_inside } else { self.goes_back() };
        let back = if goes_back { Button::new("back", "Back") } else { Button::cancel("back") };
        let back = back.on_click(cx.listener(|this, _, window, cx| this.go_back(window, cx)));
        match &self.step {
            Step::Begin | Step::Place { .. } => dialog_buttons(main("Continue", cx), back, None, cx).into_any_element(),
            Step::SignIn(_) => div().into_any_element(),
            Step::Wait { account: Some(_), .. } if !self.busy => {
                dialog_buttons(main("Try again", cx), back, None, cx).into_any_element()
            }
            Step::Wait { .. } => div().flex().justify_end().child(back).into_any_element(),
            Step::Choose { .. } if self.is_leaving => {
                let yes = Button::new("leave", "Disconnect")
                    .kind(Kind::Danger)
                    .busy(self.busy)
                    .on_click(cx.listener(|this, _, window, cx| this.leave(window, cx)));
                let no = Button::cancel("stay").on_click(cx.listener(|this, _, _, cx| {
                    this.is_leaving = false;
                    cx.notify();
                }));
                dialog_buttons(yes, no, None, cx).into_any_element()
            }
            Step::Choose { is_new: true, .. } => div().flex().justify_end().child(main("Done", cx)).into_any_element(),
            Step::Choose { .. } => {
                let leave = Button::new("disconnect", "Disconnect").on_click(cx.listener(|this, _, _, cx| {
                    this.is_leaving = true;
                    cx.notify();
                }));
                dialog_buttons(main("Save", cx), back, Some(leave.into_any_element()), cx).into_any_element()
            }
        }
    }
}

fn is_locked_out(used: &hub_client::protocol::accounts::PartInUse) -> bool {
    matches!(used.state, PartState::SignIn { .. })
}

/// An account to click, with a line about it.
pub fn account_row(
    account: &ConnectedAccount,
    caption: impl Into<SharedString>,
    cx: &App,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    let style = cx.style();
    div()
        .id(SharedString::from(account.id.to_string()))
        .flex()
        .items_center()
        .gap(px(12.))
        .px(px(10.))
        .py(px(8.))
        .rounded(style.metrics.control_radius)
        .hover(|this| this.bg(style.colors.subtle_hover))
        .child(service_tile(&account.service, px(30.), cx))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(div().text_body(&style).truncate().child(account.username.clone()))
                .child(div().text_caption(&style).child(caption.into())),
        )
        .child(Icon::ChevronRight.size(px(14.)).text_color(style.colors.text_tertiary))
}

impl Render for Steps {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = match &self.step {
            Step::Begin => self.begin(cx),
            Step::SignIn(form) => return div().child(form.clone()),
            Step::Wait { account, .. } => self.waiting(account.as_deref(), cx),
            Step::Place { account, part, why } => self.place(account, *part, why.clone(), cx),
            Step::Choose { account, parts, problems, is_new } => {
                let (account, parts, problems) = (account.clone(), parts.clone(), problems.clone());
                self.choices(&account, &parts, &problems, *is_new, cx)
            }
        };
        let content = div().child(content).appears(("step", self.turn));
        let leaving = match &self.step {
            Step::Choose { parts, .. } if self.is_leaving => parts.first().map(|(part, _)| about(*part).leaving),
            _ => None,
        };
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(dialog_content(content, window, cx))
            .children(leaving.map(|words| Notice::new(Tone::Caution, words)))
            .children(self.trouble.clone().map(|words| Notice::new(Tone::Critical, words)))
            .child(self.buttons(cx))
    }
}
