//! Adding calendars that live somewhere else: paste a link, or sign in to the account they are in.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, FocusHandle, Focusable, SharedString, Window, div, px};
use hub_accounts_ui::{Steps, Went, account_row, help, service_head, service_tiles};
use hub_app::{Account, Loaded, failure, online, visible_to};
use hub_client::{
    Session,
    protocol::{
        Audience,
        accounts::{ACCOUNTS, ConnectedAccount, Part, PartState, Service},
        calendar::*,
        colors,
    },
};
use hub_ui::{
    ActiveStyle, Button, Field, Icon, Notice, StyledText, Tone, close_dialog, dialog_buttons, dialog_content, high,
    motion::Rise,
};

use crate::{
    page::Known,
    tint::{Tint, color_dots},
    words,
};

/// Where somebody is on the way to their calendar.
enum Step {
    /// What do you have?
    Begin,
    /// Somebody publishes this one.
    Link { address: String, events: usize, next: Vec<Occurrence> },
    /// A service that gives out links.
    GetLink { service: Service },
    /// Signing in to an account, and choosing its calendars.
    Account(Entity<Steps>),
}

pub struct Elsewhere {
    known: Known,
    step: Step,
    /// Counts up, so that every step comes in anew.
    turn: usize,
    services: Loaded<Vec<Service>>,
    accounts: Loaded<Vec<ConnectedAccount>>,
    /// A link or an email address.
    typed: Entity<InputState>,
    name: Entity<InputState>,
    audience: Audience,
    color: String,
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
        let services = |session: Session| async move { session.account_services_for(&[Part::Calendars]).await };
        Loaded::follow(cx, &[ACCOUNTS], |this: &mut Self| &mut this.services, services);
        let accounts = |session: Session| async move { session.accounts().await };
        Loaded::follow(cx, &[ACCOUNTS], |this: &mut Self| &mut this.accounts, accounts);
        let free = colors::free(known.calendars.iter().map(|calendar| calendar.details.color.as_str()));
        Self {
            color: free.to_owned(),
            known,
            step: Step::Begin,
            turn: 0,
            services: Loaded::Loading,
            accounts: Loaded::Loading,
            typed,
            name,
            audience: Audience::Private,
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
            Step::Link { .. } | Step::Account(_) => None,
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
            Step::Account(_) => {}
        }
    }

    /// Goes on with a link that somebody opened somewhere else.
    pub fn find_link(&mut self, link: String, window: &mut Window, cx: &mut Context<Self>) {
        self.typed.update(cx, |field, cx| field.set_value(link, window, cx));
        self.find(window, cx);
    }

    fn find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.typed.read(cx).value().trim().to_owned();
        if text.is_empty() {
            self.trouble = Some("Paste a link or enter your email address.".into());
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
            FoundCalendar::Account { service, .. } if !service.parts.contains(&Part::Calendars) => {
                this.show(Step::GetLink { service }, window, cx);
            }
            FoundCalendar::Account { username, .. } => {
                let steps = cx.new(|cx| Steps::inside_called(&username, Part::Calendars, window, cx));
                this.go_through(steps, window, cx);
            }
        };
        self.run(call, done, window, cx);
    }

    fn begin_sign_in(&mut self, service: Service, window: &mut Window, cx: &mut Context<Self>) {
        if !service.parts.contains(&Part::Calendars) {
            return self.show(Step::GetLink { service }, window, cx);
        }
        let steps = cx.new(|cx| Steps::inside_at(service, Part::Calendars, window, cx));
        self.go_through(steps, window, cx);
    }

    /// Goes on in an account, until its calendars are here.
    fn go_through(&mut self, steps: Entity<Steps>, window: &mut Window, cx: &mut Context<Self>) {
        cx.subscribe_in(&steps, window, |this, _, went: &Went, window, cx| match went {
            Went::Back => this.show(Step::Begin, window, cx),
            Went::Link(service) => {
                this.typed.update(cx, |field, cx| field.set_value("", window, cx));
                this.show(Step::GetLink { service: service.clone() }, window, cx);
            }
            Went::Done => close_dialog(window, cx),
        })
        .detach();
        self.show(Step::Account(steps), window, cx);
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

    fn begin(&self, cx: &mut Context<Self>) -> AnyElement {
        let services = self.services.ready().cloned().unwrap_or_default();
        let pick = cx.listener(|this, service: &Service, window, cx| {
            this.begin_sign_in(service.clone(), window, cx);
        });
        let tiles = service_tiles(&services, pick, cx);
        let accounts = self.accounts.ready().cloned().unwrap_or_default();
        let accounts = accounts.into_iter().filter(|account| account.service.parts.contains(&Part::Calendars));
        let rows = accounts.map(|account| {
            let used = account.used_for(Part::Calendars);
            let about = match used.map(|used| (&used.state, used.names.len())) {
                None => "Not used for Calendar yet".to_owned(),
                Some((PartState::SignIn { .. }, _)) => "Sign in again".into(),
                Some((_, 0)) => "No calendars added".into(),
                Some((_, 1)) => "1 calendar".into(),
                Some((_, count)) => format!("{count} calendars"),
            };
            account_row(&account, about, cx).on_click(cx.listener(move |this, _, window, cx| {
                let account = account.clone();
                let steps = cx.new(|cx| Steps::inside_with(account, Part::Calendars, window, cx));
                this.go_through(steps, window, cx);
            }))
        });
        let rows: Vec<_> = rows.collect();
        let accounts = (!rows.is_empty())
            .then(|| div().flex().flex_col().gap(px(4.)).child(heading("Your accounts", cx)).children(rows));
        div()
            .flex()
            .flex_col()
            .gap(px(18.))
            // One click is less than signing in once more.
            .children(accounts)
            .child(
                Field::new(&self.typed, "Paste a link or enter your email address")
                    .icon(Icon::Link)
                    .hint("You can get links from schools, clubs and other shared calendars."),
            )
            .child(div().flex().flex_col().gap(px(6.)).child(heading("Or choose a service", cx)).child(tiles))
            .into_any_element()
    }

    fn link(&self, events: usize, next: &[Occurrence], cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let tint = Tint::of(&self.color, &style);
        let count = match events {
            0 => "No upcoming events".to_owned(),
            1 => "1 event".into(),
            count => format!("{count} events"),
        };
        let rows = next.iter().enumerate().map(|(index, occurrence)| {
            div()
                .flex()
                .items_center()
                .gap(px(12.))
                .h(high(34.))
                .child(div().w(px(3.)).h(px(20.)).rounded_full().bg(tint.plain))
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
                            .when(!rows.is_empty(), |this| this.child("·").child("Upcoming")),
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
            .child(div().text_caption(&style).child("Checked for updates every hour. This calendar is read-only."))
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
        let pick = cx.listener(|this, audience: &Audience, _, cx| {
            this.audience = *audience;
            cx.notify();
        });
        visible_to("audience", self.audience, cx, move |audience, window, cx| pick(&audience, window, cx))
            .width(px(190.))
            .into_any_element()
    }

    fn get_link(&self, service: &Service, cx: &mut Context<Self>) -> AnyElement {
        let Some(link) = service.calendar_link.clone() else { return div().into_any_element() };
        let caption = "This calendar is read-only here.";
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(service_head(service, format!("Get a link from {}", service.name), caption, cx))
            .child(help(link.about, vec![], Some(link.link), cx))
            .child(Field::new(&self.typed, "Paste link").icon(Icon::Link))
            .into_any_element()
    }

    fn buttons(&self, cx: &mut Context<Self>) -> AnyElement {
        let back = || {
            Button::new("back", "Back")
                .on_click(cx.listener(|this, _, window, cx| this.show(Step::Begin, window, cx)))
                .into_any_element()
        };
        let main = |label: &str| Button::new("go-on", label.to_owned()).primary().busy(self.busy);
        let go_on = |button: Button| button.on_click(cx.listener(|this, _, window, cx| this.go_on(window, cx)));
        match &self.step {
            Step::Account(_) => div().into_any_element(),
            Step::Begin => {
                let cancel = Button::cancel("cancel").on_click(|_, window, cx| close_dialog(window, cx));
                dialog_buttons(go_on(main("Continue")), cancel, None, cx).into_any_element()
            }
            Step::Link { .. } => dialog_buttons(go_on(main("Add calendar")), back(), None, cx).into_any_element(),
            Step::GetLink { .. } => dialog_buttons(go_on(main("Continue")), back(), None, cx).into_any_element(),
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
            Step::Account(steps) => return div().child(steps.clone()),
        };
        let content = div().child(content).rise(("step", self.turn), 0);
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(dialog_content(content, window, cx))
            .children(self.trouble.clone().map(|words| Notice::new(Tone::Critical, words)))
            .child(self.buttons(cx))
    }
}

fn heading(words: &'static str, cx: &App) -> impl IntoElement + use<> {
    div().text_caption(&cx.style()).child(words)
}
