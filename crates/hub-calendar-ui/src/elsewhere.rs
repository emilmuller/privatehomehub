//! Adding calendars that live somewhere else: paste a link, or sign in to the account they are in.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, FocusHandle, Focusable, SharedString, Window, div, px};
use hub_accounts_ui::{OTHER, PlaceField, Purpose, SignInForm, Went, help, service_head, service_tile, service_tiles};
use hub_app::{Account, Loaded, failure, online};
use hub_client::{
    Error, Session, SignInFor,
    protocol::{
        Role,
        accounts::{FinishSignIn, NewAccount, Service, SignIn},
        calendar::*,
    },
};
use hub_ui::{
    ActiveStyle, Button, Choice, Field, Icon, Kind, Notice, StyledText, Tone, close_dialog, dialog_buttons,
    dialog_content, motion::Rise,
};
use uuid::Uuid;

use crate::{
    page::Known,
    tint::{COLORS, Tint, color_dots},
    words,
};

/// The hub keeps calendars here in step with those in an account.
struct ForCalendars;

impl Purpose for ForCalendars {
    type Opened = AccountCalendars;

    const WHAT: SignInFor = SignInFor::Calendars;
    const NAME: &str = "Email address or name there";
    const WITH_PASSWORD: &str = "Changes go both ways. Your hub keeps the password in its safe.";
    const ON_PAGE: &str = "Changes go both ways.";
    const PLACES: &[PlaceField] = &[PlaceField {
        label: "Where it is",
        example: "caldav.example.com",
        hint: "Its help pages call this the CalDAV address. Leave it empty if your email address is from there.",
    }];

    async fn services(session: Session) -> Result<Vec<Service>, Error> {
        session.calendar_services().await
    }

    async fn sign_in(session: Session, account: NewAccount, _: Vec<Option<String>>) -> Result<AccountCalendars, Error> {
        session.add_calendar_account(&account).await
    }

    async fn finish(session: Session, finish: FinishSignIn) -> Result<AccountCalendars, Error> {
        session.finish_calendar_sign_in(&finish).await
    }
}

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
    /// A service that only gives out links.
    GetLink {
        service: Service,
    },
    SignIn(Entity<SignInForm<ForCalendars>>),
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
        let name = field("Name", window, cx);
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
            Step::Begin | Step::GetLink { .. } => Some(&self.typed),
            Step::Link { .. } | Step::SignIn(_) | Step::Pick { .. } => None,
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
            Step::Begin | Step::GetLink { .. } => self.find(window, cx),
            Step::Link { .. } => self.follow(window, cx),
            // It has buttons of its own.
            Step::SignIn(_) => {}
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
                this.begin_sign_in(service, &username, window, cx);
            }
        };
        self.run(call, done, window, cx);
    }

    fn begin_sign_in(&mut self, service: Service, username: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let SignIn::OnlyLink { .. } = service.sign_in {
            return self.show(Step::GetLink { service }, window, cx);
        }
        // An email address says where the account is.
        let needs_place = service.id == OTHER && !username.contains('@');
        let form = cx.new(|cx| SignInForm::new(service, username, needs_place, window, cx));
        self.show_form(form, window, cx);
    }

    fn show_form(&mut self, form: Entity<SignInForm<ForCalendars>>, window: &mut Window, cx: &mut Context<Self>) {
        cx.subscribe_in(&form, window, |this, _, went: &Went<ForCalendars>, window, cx| match went {
            Went::Opened(found) => this.pick(found.clone(), window, cx),
            Went::Known(services) => this.services = Loaded::Ready(services.clone()),
            Went::Back => this.show(Step::Begin, window, cx),
        })
        .detach();
        self.show(Step::SignIn(form), window, cx);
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

    fn pick(&mut self, found: AccountCalendars, window: &mut Window, cx: &mut Context<Self>) {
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
        let pick = cx.listener(|this, service: &Service, window, cx| {
            this.begin_sign_in(service.clone(), "", window, cx);
        });
        let tiles = service_tiles(&services, pick, cx);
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
                .child(service_tile(&account.service, px(30.), cx))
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
                        this.begin_sign_in(found.account.service.clone(), &found.account.username, window, cx);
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

    fn get_link(&self, service: &Service, cx: &mut Context<Self>) -> AnyElement {
        let SignIn::OnlyLink { about, link } = &service.sign_in else { return div().into_any_element() };
        let name = &service.name;
        let caption = "You see everything here. To change something, open it there.";
        // Only the owner can make the hub known to a service.
        let is_owner = cx.global::<Account>().me.role == Role::Owner;
        let set_up = service.setup.clone().filter(|_| is_owner).map(|_| {
            let service = service.clone();
            Button::new("set-up", format!("Let everyone here sign in to {name}"))
                .kind(Kind::Subtle)
                .icon(Icon::Key)
                .on_click(cx.listener(move |this, _, window, cx| {
                    let form = cx.new(|cx| SignInForm::setting_up(service.clone(), window, cx));
                    this.show_form(form, window, cx);
                }))
        });
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(service_head(service, format!("Get a link from {name}"), caption, cx))
            .child(help(about.clone(), vec![], link.clone(), cx))
            .child(Field::new(&self.typed, "Paste the link here").icon(Icon::Link))
            .children(set_up.map(|button| div().flex().child(button)))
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
                div().flex().items_center().gap(px(14.)).child(service_tile(&account.service, px(44.), cx)).child(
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
            Step::SignIn(_) => div().into_any_element(),
            Step::Begin => {
                let cancel = Button::new("cancel", "Cancel").on_click(|_, window, cx| close_dialog(window, cx));
                dialog_buttons(go_on(main("Continue")), cancel, None, cx).into_any_element()
            }
            Step::Link { .. } => dialog_buttons(go_on(main("Add calendar")), back(), None, cx).into_any_element(),
            Step::GetLink { .. } => dialog_buttons(go_on(main("Continue")), back(), None, cx).into_any_element(),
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
            Step::GetLink { service } => self.get_link(service, cx),
            Step::SignIn(form) => return div().child(form.clone()),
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
