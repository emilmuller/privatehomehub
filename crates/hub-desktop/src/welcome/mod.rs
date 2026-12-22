mod form;
mod start;
mod view;

use std::time::Duration;

use gpui_kit::prelude::*;
use gpui_kit::{Context, Entity, EventEmitter, SharedString, Task, Window};
use hub_app::{
    Account, online,
    words::{capital, explain},
};
use hub_client::{
    Error, Hub, Session, SignUp,
    protocol::{HubLink, LinkDetails, LinkPurpose, MIN_PASSWORD_CHARS, Me, clean_name, normalize_username},
};
use hub_ui::House;

use crate::{
    desktop::Going,
    remember::{self, LastHub},
};
use form::{Ask, Form, Strength};
use start::{Again, Start};

/// Everything before the user is signed in.
pub struct Welcome {
    house: Entity<House>,
    form: Form,
    step: Step,
    busy: bool,
    trouble: Option<Trouble>,
    strength: Option<Strength>,
    shows_details: bool,
    shows_help: bool,
    /// Tries an unreachable hub again every few seconds.
    keep_trying: Option<Task<()>>,
}

enum Step {
    Looking,
    Unreachable(Again),
    Find,
    /// The first half of setting up: names.
    SetUp {
        hub: Hub,
        link: HubLink,
    },
    /// Choosing how to sign in, with a link that says what for.
    Account {
        hub: Hub,
        link: HubLink,
        details: LinkDetails,
    },
    SignIn {
        hub: Hub,
    },
    Arrived {
        name: SharedString,
    },
}

/// What went wrong, and at which field if it was one.
struct Trouble {
    at: Option<Ask>,
    words: SharedString,
}

impl EventEmitter<Going> for Welcome {}

impl Welcome {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let this = Self::with_step(Step::Looking, window, cx);
        let saved = remember::saved_session(cx);
        cx.spawn_in(window, async move |this, cx| {
            let saved = saved.await;
            let start = this.update(cx, |_, cx| online(cx, start::find_out(saved, LastHub::load())))?.await;
            this.update_in(cx, |this, window, cx| this.begin(start, window, cx))
        })
        .detach();
        this
    }

    /// After somebody signed out, on purpose or not.
    pub fn signed_out(reason: Option<SharedString>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let this = Self::with_step(Step::Looking, window, cx);
        let looking = online(cx, start::find_out(None, LastHub::load()));
        cx.spawn_in(window, async move |this, cx| {
            let start = looking.await;
            this.update_in(cx, |this, window, cx| {
                this.begin(start, window, cx);
                this.trouble = reason.map(|words| Trouble { at: None, words });
            })
        })
        .detach();
        this
    }

    fn with_step(step: Step, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            house: cx.new(|cx| House::new(House::portrait(), false, None, cx)),
            form: Form::new(window, cx, Self::enter_pressed, Self::changed),
            step,
            busy: false,
            trouble: None,
            strength: None,
            shows_details: false,
            shows_help: false,
            keep_trying: None,
        }
    }

    fn begin(&mut self, start: Start, window: &mut Window, cx: &mut Context<Self>) {
        match start {
            Start::Inside(session, me) => {
                LastHub { hub: session.hub().known(), username: me.username.clone() }.save();
                cx.emit(Going::Inside(Account { session, me }));
            }
            Start::SetUp(hub, link, details) => self.open_link(hub, link, details, window, cx),
            Start::SignIn(hub) => {
                self.show_sign_in(hub, window, cx);
                self.sign_in_for_a_test(window, cx);
            }
            Start::SignedOut(hub) => {
                remember::forget_session(cx).detach();
                self.show_sign_in(hub, window, cx);
                self.trouble = Some(Trouble { at: None, words: "You were signed out on this device.".into() });
            }
            Start::Unreachable(again, error) => {
                self.trouble = Some(Trouble { at: None, words: explain(&error) });
                if !matches!(self.step, Step::Unreachable(_)) {
                    self.go_to(Step::Unreachable(again), window, cx);
                }
                self.try_again_later(window, cx);
            }
            Start::Find => self.go_to(Step::Find, window, cx),
        }
        cx.notify();
    }

    fn go_to(&mut self, step: Step, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(step, Step::Unreachable(_)) {
            self.trouble = None;
            self.keep_trying = None;
        }
        self.step = step;
        self.busy = false;
        self.shows_help = false;
        // The first thing that still has to be filled in.
        let asks = self.asks();
        if let Some(ask) = asks.iter().find(|ask| self.form.is_empty(**ask, cx)).or(asks.first()) {
            self.form.focus(*ask, window, cx);
        }
        cx.notify();
    }

    fn show_sign_in(&mut self, hub: Hub, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(last) = LastHub::load().filter(|last| last.hub.key == hub.key()) {
            self.form.set(Ask::Username, last.username, window, cx);
        }
        self.form.set(Ask::Password, "", window, cx);
        self.go_to(Step::SignIn { hub }, window, cx);
    }

    fn open_link(
        &mut self,
        hub: Hub,
        link: HubLink,
        details: LinkDetails,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.form.set(Ask::Password, "", window, cx);
        self.form.set(Ask::Username, details.username.clone().unwrap_or_default(), window, cx);
        if let Some(name) = &details.person_name {
            self.form.set(Ask::Name, name.clone(), window, cx);
            self.suggest_username(window, cx);
        }
        let step = match details.purpose {
            LinkPurpose::Claim => Step::SetUp { hub, link },
            LinkPurpose::Join | LinkPurpose::Recover => Step::Account { hub, link, details },
        };
        self.go_to(step, window, cx);
    }

    /// `Kari Nordmann` most likely wants to be `kari`.
    fn suggest_username(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.form.text(Ask::Name, cx);
        if self.form.is_empty(Ask::Username, cx)
            && let Some(username) = name.split_whitespace().next().and_then(|first| normalize_username(first).ok())
        {
            self.form.set(Ask::Username, username, window, cx);
        }
    }

    /// The fields on the current page, from top to bottom.
    fn asks(&self) -> &'static [Ask] {
        match &self.step {
            Step::Looking | Step::Unreachable(_) | Step::Arrived { .. } => &[],
            Step::Find => &[Ask::Place],
            Step::SetUp { .. } => &[Ask::HubName, Ask::Name],
            Step::Account { details, .. } => match details.purpose {
                LinkPurpose::Recover => &[Ask::Password],
                LinkPurpose::Join if details.person_name.is_none() => &[Ask::Name, Ask::Username, Ask::Password],
                LinkPurpose::Join | LinkPurpose::Claim => &[Ask::Username, Ask::Password],
            },
            Step::SignIn { .. } => &[Ask::Username, Ask::Password],
        }
    }

    fn enter_pressed(&mut self, ask: Ask, window: &mut Window, cx: &mut Context<Self>) {
        let empty = |this: &Self, other: &Ask| this.form.is_empty(*other, cx);
        let next = self.asks().iter().skip_while(|other| **other != ask).skip(1).find(|other| empty(self, other));
        match next {
            Some(next) => self.form.focus(*next, window, cx),
            None => self.submit(window, cx),
        }
    }

    fn changed(&mut self, ask: Ask, _: &mut Window, cx: &mut Context<Self>) {
        if self.trouble.as_ref().is_some_and(|trouble| trouble.at == Some(ask)) {
            self.trouble = None;
        }
        if ask == Ask::Password {
            let password = self.form.text(Ask::Password, cx);
            let choosing = matches!(self.step, Step::Account { .. });
            self.strength = (choosing && !password.is_empty()).then(|| {
                let known = [Ask::HubName, Ask::Name, Ask::Username].map(|ask| self.form.text(ask, cx));
                Strength::of(&password, &known.each_ref().map(|word| word.as_ref()))
            });
        }
        cx.notify();
    }

    fn complain(&mut self, at: Ask, words: impl Into<SharedString>, window: &mut Window, cx: &mut Context<Self>) {
        self.trouble = Some(Trouble { at: Some(at), words: words.into() });
        self.form.focus(at, window, cx);
        cx.notify();
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.trouble = None;
        match &self.step {
            Step::Find => self.submit_place(window, cx),
            Step::SetUp { .. } => self.submit_names(window, cx),
            Step::Account { .. } => self.submit_account(window, cx),
            Step::SignIn { hub } => {
                let hub = hub.clone();
                self.submit_sign_in(hub, window, cx);
            }
            Step::Looking | Step::Unreachable(_) | Step::Arrived { .. } => {}
        }
        cx.notify();
    }

    fn submit_place(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let place = self.form.text(Ask::Place, cx).trim().to_owned();
        if place.is_empty() {
            return self.complain(Ask::Place, "Paste the link you got, or type the address of the hub.", window, cx);
        }
        if let Ok(link) = place.parse::<HubLink>() {
            let look = async move {
                let hub = Hub::from_link(&link).await?;
                let details = hub.inspect(&link).await?;
                Ok((hub, link, details))
            };
            self.wait_for(look, window, cx, |this, (hub, link, details), window, cx| {
                this.open_link(hub, link, details, window, cx);
            });
        } else if place.starts_with("homehub:") {
            self.complain(Ask::Place, "Part of this link is missing. Copy all of it and paste it again.", window, cx);
        } else {
            self.wait_for(async move { Hub::find(&place).await }, window, cx, |this, hub, window, cx| {
                if hub.info().claimed {
                    this.show_sign_in(hub, window, cx);
                } else {
                    let words = "This hub is new. Open the app on the computer the hub runs on to set it up, or paste \
                                 the link it shows there.";
                    this.complain(Ask::Place, words, window, cx);
                }
            });
        }
    }

    fn submit_names(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.form.is_empty(Ask::HubName, cx) {
            return self.complain(Ask::HubName, "Give your home a name. You can change it later.", window, cx);
        }
        if clean_name(&self.form.text(Ask::Name, cx)).is_err() {
            return self.complain(Ask::Name, "Type your name, so the others know who you are.", window, cx);
        }
        self.suggest_username(window, cx);
        if let Step::SetUp { hub, link } = &self.step {
            let hub_name = hub.info().name.clone();
            let details = LinkDetails { purpose: LinkPurpose::Claim, hub_name, person_name: None, username: None };
            let step = Step::Account { hub: hub.clone(), link: link.clone(), details };
            self.go_to(step, window, cx);
        }
    }

    fn submit_account(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let asks = self.asks();
        let password = self.form.text(Ask::Password, cx);
        if asks.contains(&Ask::Name) && clean_name(&self.form.text(Ask::Name, cx)).is_err() {
            return self.complain(Ask::Name, "Type your name, so the others know who you are.", window, cx);
        }
        if asks.contains(&Ask::Username)
            && let Err(error) = normalize_username(&self.form.text(Ask::Username, cx))
        {
            return self.complain(Ask::Username, format!("{}.", capital(&error.to_string())), window, cx);
        }
        if password.chars().count() < MIN_PASSWORD_CHARS {
            let words = format!("Use at least {MIN_PASSWORD_CHARS} characters.");
            return self.complain(Ask::Password, words, window, cx);
        }
        if self.strength == Some(Strength::Weak) {
            let words = "This is one of the first passwords somebody would try. A few random words work well.";
            return self.complain(Ask::Password, words, window, cx);
        }
        let Step::Account { hub, link, details } = &self.step else { return };
        let claims = details.purpose == LinkPurpose::Claim;
        let form = SignUp {
            username: self.form.text(Ask::Username, cx).to_string(),
            name: self.form.text(Ask::Name, cx).to_string(),
            password: password.to_string(),
            hub_name: claims.then(|| self.form.text(Ask::HubName, cx).to_string()),
        };
        let (hub, link) = (hub.clone(), link.clone());
        let sign_up = async move {
            let session = hub.sign_up(&link, form).await?;
            let me = session.me().await?;
            Ok((session, me))
        };
        self.wait_for(sign_up, window, cx, Self::arrive);
    }

    fn submit_sign_in(&mut self, hub: Hub, window: &mut Window, cx: &mut Context<Self>) {
        let username = self.form.text(Ask::Username, cx).to_string();
        let password = self.form.text(Ask::Password, cx).to_string();
        if username.trim().is_empty() {
            return self.complain(Ask::Username, "Type your username.", window, cx);
        }
        if password.is_empty() {
            return self.complain(Ask::Password, "Type your password.", window, cx);
        }
        let sign_in = async move {
            let session = hub.sign_in(&username, &password).await?;
            let me = session.me().await?;
            Ok((session, me))
        };
        self.wait_for(sign_in, window, cx, Self::arrive);
    }

    /// Saves developers from typing: `HOMEHUB_SIGN_IN=bob:123` signs in at the start. Not in the app people get.
    fn sign_in_for_a_test(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if cfg!(debug_assertions)
            && let Ok(who) = std::env::var("HOMEHUB_SIGN_IN")
            && let Some((username, password)) = who.split_once(':')
        {
            self.form.set(Ask::Username, username.to_owned(), window, cx);
            self.form.set(Ask::Password, password.to_owned(), window, cx);
            self.submit(window, cx);
        }
    }

    /// Shows that something is going on until the hub has answered, then goes on or says what went wrong.
    fn wait_for<T: Send + 'static>(
        &mut self,
        call: impl Future<Output = Result<T, Error>> + Send + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
        done: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
    ) {
        self.busy = true;
        let call = online(cx, call);
        cx.spawn_in(window, async move |this, cx| {
            let answer = call.await;
            this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match answer {
                    Ok(value) => done(this, value, window, cx),
                    Err(error) => this.fail(&error, window, cx),
                }
                cx.notify();
            })
        })
        .detach();
    }

    fn fail(&mut self, error: &Error, window: &mut Window, cx: &mut Context<Self>) {
        use hub_client::protocol::ProblemCode::{LinkNotValid, UsernameTaken};
        let words = explain(error);
        match (error, &self.step) {
            (Error::WrongPassword, _) => {
                self.form.set(Ask::Password, "", window, cx);
                self.complain(Ask::Password, words, window, cx);
            }
            (Error::Refused(problem), Step::Account { .. }) if problem.code == UsernameTaken => {
                self.complain(Ask::Username, words, window, cx);
            }
            (Error::Refused(problem), Step::Find) if problem.code == LinkNotValid => {
                self.complain(Ask::Place, words, window, cx);
            }
            (Error::Unreachable, Step::Find) => {
                let words = "No hub answers there. Check the address, and that you are on the same network.";
                self.complain(Ask::Place, words, window, cx);
            }
            _ => self.trouble = Some(Trouble { at: None, words }),
        }
    }

    /// The door opens: the lights go on, and a moment later the user is inside.
    fn arrive(&mut self, (session, me): (Session, Me), window: &mut Window, cx: &mut Context<Self>) {
        const MOMENT: Duration = Duration::from_millis(1500);
        self.form.set(Ask::Password, "", window, cx);
        self.house.update(cx, |house, cx| house.turn_lights(true, cx));
        LastHub { hub: session.hub().known(), username: me.username.clone() }.save();
        let saved = remember::save_session(&session, cx);
        let first_name = me.person.name.split_whitespace().next().unwrap_or(&me.username).to_owned();
        self.go_to(Step::Arrived { name: first_name.into() }, window, cx);
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(MOMENT).await;
            saved.await;
            this.update(cx, |_, cx| cx.emit(Going::Inside(Account { session, me })))
        })
        .detach();
    }

    fn try_again_later(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Step::Unreachable(again) = &self.step else { return };
        let again = again.clone();
        self.keep_trying = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(4)).await;
            let Ok(call) = this.update(cx, |_, cx| online(cx, start::try_again(again))) else { return };
            let start = call.await;
            // Going on replaces this very task, so that must not happen from inside it.
            let _ = this.update_in(cx, |_, window, cx| {
                cx.defer_in(window, |this, window, cx| {
                    if matches!(this.step, Step::Unreachable(_)) {
                        this.begin(start, window, cx);
                    }
                });
            });
        }));
    }

    fn use_another_hub(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.form.set(Ask::Place, "", window, cx);
        self.go_to(Step::Find, window, cx);
    }

    fn hub(&self) -> Option<&Hub> {
        match &self.step {
            Step::SetUp { hub, .. } | Step::Account { hub, .. } | Step::SignIn { hub } => Some(hub),
            _ => None,
        }
    }
}
