mod card;
mod form;
mod make;
mod recover;
mod restore;
mod view;
mod write;

use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

use gpui_kit::component::input::OtpState;
use gpui_kit::prelude::*;
use gpui_kit::{
    Context, Entity, EventEmitter, FocusHandle, Focusable, ScrollHandle, SharedString, Subscription, Task, Window,
};
use hub_app::{
    Account, AskHub, TestAccount, copies_of, follow, online, passkeys, test_account,
    words::{capital, explain},
};
use hub_client::{
    Error, Hub, NewCode, SavedSession, Session, SignUp, Strength,
    here::{Again, Start, come_back, find_out, may_be_here, new_here, sign_in, try_again, with_code, with_passkey},
    is_recovery_code,
    protocol::{
        FoundBackup, HubLink, LinkDetails, LinkPurpose, MIN_PASSWORD_CHARS, Me, Restored, Role, clean_name,
        normalize_username,
    },
};
use hub_setup::{CardFor, CardIs};
use hub_ui::InView;
use jiff::Timestamp;

use crate::{
    code::{self, ChooseCode},
    desktop::Inside,
    drives,
    remember::{self, Known, Person, WayIn},
    updates,
};
use form::{Ask, Form};
pub use make::PACKAGES;
use make::{Making, STARTS_BY_ITSELF};
use restore::Source;
use write::Write;

/// Where the copies are with which somebody can go on while their hub cannot be reached. Whoever has their hub on this very
/// computer can start it, which helps them more.
fn copies_for(person: &Person) -> Option<PathBuf> {
    if hub_setup::sleeps() && may_be_here(person.hub.key) { None } else { copies_of(person.account?) }
}

/// Everything before somebody is signed in.
pub struct Welcome {
    form: Form,
    /// Has the focus where there is nothing to fill in, so that Enter is heard there too.
    page: FocusHandle,
    scroll: ScrollHandle,
    /// Where a code is typed.
    code: Entity<OtpState>,
    step: Step,
    /// Whether somebody may be inside before any page is there to see.
    may_walk_in: bool,
    /// The pages to go back to.
    before: Vec<Step>,
    /// Everybody who signed in on this computer before.
    people: Vec<Known>,
    /// Whoever is coming in right now, when the app knows them already.
    who: Option<Known>,
    /// How they want to get in the next time.
    way_in: WayIn,
    /// Whoever comes back with a recovery code may have lost their other devices.
    signs_out_others: bool,
    /// They have just asked to come in, so the system may ask for their passkey without another click.
    is_expected: bool,
    /// Taking people off this computer instead of letting them in.
    tidying: bool,
    busy: bool,
    trouble: Option<Trouble>,
    /// How often a code was wrong.
    wrong: usize,
    /// The passkey of whoever is coming in was refused, so they may pick another one.
    is_passkey_refused: bool,
    strength: Option<Strength>,
    shows_details: bool,
    shows_help: bool,
    /// Scrolls to that when it comes.
    help: InView,
    /// Tries an unreachable hub again every few seconds.
    keep_trying: Option<Task<()>>,
    /// Hubs on this network, while looking for one to connect to.
    nearby: Vec<Hub>,
    looks_around: Option<Task<()>>,
    /// It has looked for so long that there may be none.
    has_looked: bool,
    /// Why the hub on this very computer could not start.
    failure_here: Option<SharedString>,
    /// There is one on this computer, and it is not running.
    hub_sleeps: bool,
    /// A new hub on this very computer, when somebody who knows a hub already has to decide which one they want.
    new_hub_here: Option<Start>,
    /// Since when somebody wants it to start.
    wakes: Option<Instant>,
    looks_here: Option<Task<()>>,
    looks_for_computer: Option<Task<()>>,
    /// Looks for the card that the app prepares, and then for the hub on it.
    looks_for_card: Option<Task<()>>,
    /// The secret of that hub, until it has an owner.
    prepared: Option<String>,
    /// Whether that hub runs from the card or goes into the computer's own storage.
    card_for: CardFor,
    write: Write,
    /// The computer has started from the stick.
    has_started: bool,
    /// Somebody wants to use a link although there are hubs to pick from.
    has_link: bool,
    /// Whether the hub that this computer gets starts with it.
    starts_by_itself: bool,
    /// The small computer that gets the hub was there to be found.
    found_computer: bool,
    /// Puts a hub in place, and tells how it goes.
    made: Option<Task<()>>,
    /// The new hub is one that they have just set up here.
    has_made_hub: bool,
    /// The new hub is there for a home that comes back from a backup. Nobody has to name it.
    wants_backup: bool,
    looks_for_backups: Option<Task<()>>,
    /// The home that came back a moment ago.
    restored: Option<Restored>,
    _listens: Subscription,
}

/// What brought the user here.
pub enum Arrival {
    /// The app just started.
    Start,
    /// Whoever was here is gone, perhaps for a reason they should know.
    SignedOut(Option<SharedString>),
    /// Nobody used the app for a while.
    Locked(Person),
    /// Somebody else takes over.
    Person(Person),
    /// Somebody this computer has not met yet takes over, at the same hub.
    Somebody(Hub),
    /// The hub of this person is gone, and they want its home back on another one.
    Lost(Person),
}

/// How long the hub on this computer may take until it answers, before the app stops being sure that it will.
const WAKES_WITHIN: Duration = Duration::from_secs(30);

enum Step {
    Looking,
    Unreachable(Again),
    /// Everybody who uses this computer, to pick from.
    Who,
    Find,
    /// There is no hub yet. First, where it is to live.
    Where,
    /// Then on this computer,
    Here,
    /// or on a small one.
    There,
    /// How to get one ready.
    Prepare,
    /// Or in one that starts from a memory card, which the app waits for,
    Card(card::Found),
    /// and then for the hub on it.
    Arrives,
    Making(Making),
    /// The first half of setting up: names.
    SetUp {
        hub: Hub,
        link: HubLink,
    },
    /// Or the home comes back from a backup. First, where that is.
    Backups {
        hub: Hub,
        link: HubLink,
        /// On the disks of the hub's computer. `None` while nobody knows yet.
        found: Option<Vec<FoundBackup>>,
    },
    /// The cloud services it can be with.
    Services {
        hub: Hub,
        link: HubLink,
    },
    /// Then what opens it.
    Restore {
        hub: Hub,
        link: HubLink,
        source: Source,
    },
    /// Choosing how to sign in, with a link that says what for.
    Account {
        hub: Hub,
        link: HubLink,
        details: LinkDetails,
    },
    SignIn {
        hub: Hub,
        who: Option<Known>,
    },
    /// The same for somebody with a code.
    Code {
        hub: Hub,
        who: Known,
    },
    /// The same for somebody with a passkey.
    Passkey {
        hub: Hub,
        who: Known,
    },
    /// They forgot their password and have a recovery code instead.
    Recover {
        hub: Hub,
        who: Option<Known>,
    },
    /// Theirs does not work yet.
    Waits {
        hub: Hub,
        link: HubLink,
        opens_at: Timestamp,
    },
    /// They are signed in, and want to use a code from now on.
    NewCode {
        account: Account,
        choose: Entity<ChooseCode>,
    },
    /// The same with a passkey.
    NewPasskey {
        account: Account,
        /// Set if their account is new. They have already chosen how to sign in here, and the passkey is for the day they
        /// forget their password.
        new_here: Option<NewHere>,
    },
    /// A recovery code for that day.
    NewRecoveryCode {
        account: Account,
        new_here: NewHere,
        /// Once they have it, and only until they go on.
        code: Option<NewCode>,
    },
    /// The home exists and its owner is signed in. Only the assistant has no name yet.
    Assistant(Account),
}

/// What somebody is asked who has just created an account or chosen a new password.
#[derive(Clone, Copy)]
struct NewHere {
    way_in: WayIn,
    offers_passkey: bool,
    offers_recovery_code: bool,
    /// The home is new too, and its assistant has no name yet.
    claims: bool,
}

/// What went wrong, and at which field if it was one.
struct Trouble {
    at: Option<Ask>,
    words: SharedString,
    /// In the words of the programs, for whoever asks.
    reason: Option<SharedString>,
}

impl<T: Into<SharedString>> From<T> for Trouble {
    fn from(words: T) -> Self {
        Self { at: None, words: words.into(), reason: None }
    }
}

impl EventEmitter<Inside> for Welcome {}

impl Welcome {
    /// Waits for `ready` first: whoever left before may still be putting their things away.
    pub fn new(arrival: Arrival, ready: Task<()>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.spawn_in(window, async move |this, cx| {
            ready.await;
            let people = this.update(cx, |_, cx| remember::everybody(cx))?.await;
            this.update_in(cx, |this, window, cx| {
                this.people = people;
                this.arrive_by(arrival, window, cx);
            })
        })
        .detach();
        let (code, listens) = code::field(Self::begin_code, Self::submit_code, window, cx);
        Self {
            code,
            form: Form::new(window, cx, Self::enter_pressed, Self::changed),
            page: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            step: Step::Looking,
            may_walk_in: true,
            before: Vec::new(),
            people: Vec::new(),
            who: None,
            way_in: WayIn::Open,
            signs_out_others: true,
            is_expected: false,
            tidying: false,
            busy: false,
            trouble: None,
            wrong: 0,
            is_passkey_refused: false,
            strength: None,
            shows_details: false,
            shows_help: false,
            help: InView::default(),
            keep_trying: None,
            nearby: Vec::new(),
            looks_around: None,
            has_looked: false,
            failure_here: None,
            hub_sleeps: false,
            new_hub_here: None,
            wakes: None,
            looks_here: None,
            looks_for_computer: None,
            looks_for_card: None,
            prepared: None,
            card_for: CardFor::default(),
            write: Write::default(),
            has_started: false,
            has_link: false,
            starts_by_itself: STARTS_BY_ITSELF,
            found_computer: false,
            made: None,
            has_made_hub: false,
            wants_backup: false,
            looks_for_backups: None,
            restored: None,
            _listens: listens,
        }
    }

    /// Whether nobody may have to do anything here, because somebody stays signed in.
    pub fn may_walk_in(&self) -> bool {
        self.may_walk_in && self.is_looking()
    }

    fn is_looking(&self) -> bool {
        matches!(self.step, Step::Looking)
    }

    fn arrive_by(&mut self, arrival: Arrival, window: &mut Window, cx: &mut Context<Self>) {
        let last = self.people.first().cloned();
        if let (Arrival::Start, Some(TestAccount { username, password, hub })) = (&arrival, test_account()) {
            let known = self.people.iter().find(|known| known.person.username == username);
            let saved = known.and_then(|known| known.saved.clone());
            let start = async move {
                let hub = match (Hub::find(&hub).await, last) {
                    (Ok(hub), _) => hub,
                    (Err(error), Some(last)) => {
                        return match last.saved.clone().filter(SavedSession::is_open) {
                            Some(saved) => come_back(saved, move || copies_for(&last.person)).await,
                            None => Start::Unreachable(Again::Hub(last.into()), error),
                        };
                    }
                    (Err(_), None) => return Start::Find,
                };
                match sign_in(&hub, saved, &username, &password).await {
                    Ok((session, me)) => Start::Inside(session, me),
                    Err(_) => Start::SignIn(hub),
                }
            };
            return self.look(start, window, cx);
        }
        self.may_walk_in = false;
        self.is_expected = matches!(arrival, Arrival::Start | Arrival::Person(_));
        match arrival {
            Arrival::Somebody(hub) => {
                self.before.push(Step::Who);
                self.begin(Start::SignIn(hub), window, cx);
            }
            Arrival::Person(person) | Arrival::Locked(person) => {
                let known = self.people.iter().find(|known| known.person.is_same(&person)).cloned();
                match known {
                    Some(known) => {
                        self.before.push(Step::Who);
                        self.let_in(known, window, cx);
                    }
                    None => self.go_to(Step::Who, window, cx),
                }
            }
            Arrival::Lost(person) => match self.people.iter().find(|known| known.person.is_same(&person)).cloned() {
                Some(known) => {
                    self.step = Step::Unreachable(Again::Hub(known.into()));
                    self.restore_lost_hub(window, cx);
                }
                None => self.go_to(Step::Find, window, cx),
            },
            Arrival::Start | Arrival::SignedOut(_) => {
                match self.people.as_slice() {
                    [] => self.look(find_out(None), window, cx),
                    [known] if known.is_open() => self.let_in(known.clone(), window, cx),
                    [known] => {
                        self.who = Some(known.clone());
                        self.look(find_out(last), window, cx);
                    }
                    _ => self.go_to(Step::Who, window, cx),
                }
                if let Arrival::SignedOut(Some(words)) = arrival {
                    self.trouble = Some(words.into());
                }
            }
        }
    }

    /// Somebody this computer knows wants to come in.
    fn let_in(&mut self, known: Known, window: &mut Window, cx: &mut Context<Self>) {
        let open = known.saved.clone().filter(SavedSession::is_open);
        self.may_walk_in = open.is_some();
        self.who = Some(known.clone());
        match open {
            Some(saved) => self.look(come_back(saved, move || copies_for(&known.person)), window, cx),
            None => self.look(try_again(Again::Hub(known.into())), window, cx),
        }
    }

    /// Somebody else wants to come in, at the hub that everybody here uses.
    fn let_somebody_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.who = None;
        match (&self.step, self.people.first()) {
            (Step::SignIn { hub, .. } | Step::Code { hub, .. } | Step::Passkey { hub, .. }, _) => {
                self.begin(Start::SignIn(hub.clone()), window, cx)
            }
            (_, Some(known)) => self.look(try_again(Again::Hub(known.clone().into())), window, cx),
            (_, None) => self.go_to(Step::Find, window, cx),
        }
    }

    fn look(
        &mut self,
        start: impl Future<Output = Start> + Send + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.busy = true;
        cx.ask_in(window, start, |this, start, window, cx| this.begin(start, window, cx)).detach();
        cx.notify();
    }

    fn begin(&mut self, start: Start, window: &mut Window, cx: &mut Context<Self>) {
        match start {
            Start::Inside(session, me) => self.come_in(session, me, WayIn::Open, cx),
            Start::SetUp(hub, link, details) => self.open_link(hub, link, details, window, cx),
            Start::SignIn(hub) => self.show_sign_in(hub, window, cx),
            Start::SignedOut(hub) => {
                self.show_sign_in(hub, window, cx);
                self.trouble = Some("You've been signed out on this device.".into());
            }
            Start::Unreachable(again, error) => {
                if !matches!(self.step, Step::Unreachable(_)) {
                    self.go_to(Step::Unreachable(again), window, cx);
                }
                self.trouble = Some(explain(&error).into());
                self.try_again_later(window, cx);
            }
            Start::Find => self.go_to(Step::Find, window, cx),
        }
        cx.notify();
    }

    fn go_to(&mut self, step: Step, window: &mut Window, cx: &mut Context<Self>) {
        let left = std::mem::replace(&mut self.step, step);
        if !matches!(left, Step::Looking | Step::Unreachable(_)) {
            self.before.push(left);
        }
        self.show_step(window, cx);
    }

    fn go_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(step) = self.before.pop() {
            self.step = step;
            self.show_step(window, cx);
            self.try_again_later(window, cx);
        }
    }

    fn show_step(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.trouble = None;
        self.keep_trying = None;
        self.looks_around = matches!(self.step, Step::Find).then(|| self.look_around(cx));
        // A test goes to a hub of its own and has nothing to do with the one that lives here.
        self.looks_here = (self.has_no_hub() && test_account().is_none()).then(|| self.look_here(window, cx));
        self.looks_for_computer = matches!(self.step, Step::There).then(|| self.look_for_computer(window, cx));
        self.prepared = card::secret();
        self.write = Write::default();
        self.looks_for_card = match self.step {
            Step::Card(_) => Some(self.look_for_card(window, cx)),
            Step::Arrives => Some(self.look_for_prepared(window, cx)),
            _ => None,
        };
        self.looks_for_backups = matches!(self.step, Step::Backups { .. }).then(|| self.look_for_backups(cx));
        self.busy = false;
        self.shows_help = false;
        self.has_link = false;
        self.tidying = false;
        self.found_computer = false;
        self.wakes = None;
        self.new_hub_here = None;
        self.who = match &self.step {
            Step::SignIn { who, .. } => who.clone(),
            Step::Code { who, .. } | Step::Passkey { who, .. } => Some(who.clone()),
            Step::Recover { who, .. } => who.clone(),
            Step::Unreachable(Again::Hub(known)) => Some(Known::clone(known)),
            Step::Unreachable(Again::Session(saved)) => {
                let is_theirs = |known: &&Known| known.saved.as_ref().is_some_and(|its| its.is_same(saved));
                self.people.iter().find(is_theirs).cloned()
            }
            _ => None,
        };
        self.way_in = match &self.who {
            Some(known) => known.person.way_in,
            None if self.people.is_empty() => WayIn::Open,
            None => WayIn::Code,
        };
        self.form.set(Ask::Password, "", window, cx);
        self.form.set(Ask::RecoveryCode, "", window, cx);
        self.code.update(cx, |code, cx| code.set_value("", window, cx));
        if let Step::Waits { .. } = &self.step {
            self.wait_until_it_works(window, cx);
        }
        match &self.step {
            Step::Code { .. } => self.code.focus_handle(cx).focus(window, cx),
            Step::NewCode { choose, .. } => choose.focus_handle(cx).focus(window, cx),
            _ => {}
        }
        self.focus_next(window, cx);
        cx.notify();
    }

    /// To the first thing that still has to be filled in.
    fn focus_next(&self, window: &mut Window, cx: &mut Context<Self>) {
        let asks = self.asks();
        if let Some(ask) = asks.iter().find(|ask| self.form.is_empty(**ask, cx)).or(asks.first()) {
            self.form.focus(*ask, window, cx);
        } else if !matches!(self.step, Step::Code { .. } | Step::NewCode { .. }) {
            self.page.focus(window, cx);
        }
    }

    fn show_sign_in(&mut self, hub: Hub, window: &mut Window, cx: &mut Context<Self>) {
        // If this app is too old for the hub, nobody could get in.
        updates::look(hub.clone(), cx);
        let who = self.who.take().filter(|known| known.person.hub.key == hub.key());
        self.form.set(Ask::Username, "", window, cx);
        let is_expected = std::mem::take(&mut self.is_expected);
        self.is_passkey_refused = false;
        match who {
            Some(who) if who.has_code() => self.go_to(Step::Code { hub, who }, window, cx),
            Some(who) if who.person.way_in == WayIn::Passkey && passkeys::are_possible() => {
                self.go_to(Step::Passkey { hub, who }, window, cx);
                // Nobody wants to see that question on top of what they are doing in another app.
                if is_expected && window.is_window_active() {
                    self.submit_passkey(window, cx);
                }
            }
            who => self.go_to(Step::SignIn { hub, who }, window, cx),
        }
    }

    /// Whoever does not remember their code, or does not have their phone with them, still has a password.
    fn use_password(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Step::Code { hub, who } | Step::Passkey { hub, who } = &self.step {
            let step = Step::SignIn { hub: hub.clone(), who: Some(who.clone()) };
            self.go_to(step, window, cx);
        }
    }

    /// Finds hubs on this computer and on this network for as long as the page that shows them is open.
    fn look_around(&mut self, cx: &mut Context<Self>) -> Task<()> {
        /// Mostly the first one answers within a second or two.
        const PATIENCE: Duration = Duration::from_secs(8);
        self.nearby.clear();
        self.has_looked = false;
        let here = online(cx, Hub::find("localhost"));
        let mut around = follow(cx, hub_client::nearby());
        cx.spawn(async move |this, cx| {
            let found = |hub: Hub| {
                this.update(&mut cx.clone(), |this, cx| {
                    // The one here can be on the network as well.
                    if this.nearby.iter().all(|known| known.key() != hub.key()) {
                        this.nearby.push(hub);
                        cx.notify();
                    }
                })
            };
            let here = async {
                if let Ok(hub) = here.await
                    && hub.info().claimed
                {
                    let _ = found(hub);
                }
            };
            let around = async {
                while let Some(hub) = around.recv().await
                    && found(hub).is_ok()
                {}
            };
            let patience = async {
                cx.background_executor().timer(PATIENCE).await;
                let _ = this.update(&mut cx.clone(), |this, cx| {
                    this.has_looked = true;
                    cx.notify();
                });
            };
            futures::join!(here, around, patience);
        })
    }

    fn has_no_hub(&self) -> bool {
        matches!(self.step, Step::Find | Step::Unreachable(_))
    }

    /// Watches the hub on this very computer while the app has none to go to. It may only just be starting for the first
    /// time, and when it cannot start, nobody else says so.
    fn look_here(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Task<()> {
        // What happens to another hub on this computer is no answer to why theirs does not respond.
        let wanted = match &self.step {
            Step::Unreachable(again) => Some(again.hub()),
            _ => None,
        };
        cx.spawn_in(window, async move |this, cx| {
            loop {
                let look = async move {
                    let is_theirs = wanted.is_none_or(may_be_here);
                    let failure = hub_client::local_trouble().filter(|_| is_theirs);
                    (new_here().await, failure, is_theirs && hub_setup::sleeps())
                };
                let Ok(call) = this.update(cx, |_, cx| online(cx, look)) else { return };
                let (new, failure, sleeps) = call.await;
                let failure = failure.map(SharedString::from);
                let shown = this.update_in(cx, |this, window, cx| {
                    if this.failure_here != failure {
                        this.failure_here = failure;
                        this.wakes = None;
                        cx.notify();
                    }
                    let gave_up = this.wakes.is_some_and(|since| since.elapsed() > WAKES_WITHIN);
                    if this.hub_sleeps != sleeps || gave_up {
                        this.hub_sleeps = sleeps;
                        this.wakes = this.wakes.filter(|_| !gave_up);
                        cx.notify();
                    }
                    if !this.people.is_empty() {
                        if this.new_hub_here.is_some() != new.is_some() {
                            cx.notify();
                        }
                        this.new_hub_here = new;
                        return;
                    }
                    let Some(new) = new else { return };
                    // Going on replaces this very task, so that must not happen from inside it.
                    cx.defer_in(window, |this, window, cx| {
                        // Whoever is typing an address wants to go somewhere else.
                        let is_elsewhere = !this.form.is_empty(Ask::Place, cx) || this.left_new_hub().is_some();
                        if this.has_no_hub() && !this.busy && !is_elsewhere {
                            // It is as if the app had found it right away.
                            this.step = Step::Looking;
                            this.begin(new, window, cx);
                        }
                    });
                });
                if shown.is_err() {
                    return;
                }
                cx.background_executor().timer(Duration::from_secs(2)).await;
            }
        })
    }

    /// Whether somebody besides the one who is coming in uses this computer.
    fn is_shared(&self) -> bool {
        let who = self.who.as_ref().map(|known| &known.person);
        self.people.iter().any(|known| who.is_none_or(|who| !who.is_same(&known.person)))
    }

    /// Takes somebody off this computer. Their account stays as it is.
    fn remove(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Known { person, saved } = self.people.remove(index);
        let folder = drives::take_away(&person, cx);
        remember::forget(&person, cx).detach();
        if let Some(saved) = saved.filter(|saved| saved.is_open()) {
            // Without a connection it still may not be used again from here.
            online(cx, async move {
                folder.await;
                Session::restore(saved).await?.sign_out().await
            })
            .detach();
        }
        if self.people.is_empty() {
            self.before.clear();
            self.step = Step::Looking;
            self.look(find_out(Some(Known { person, saved: None })), window, cx);
        }
        cx.notify();
    }

    fn open_link(
        &mut self,
        hub: Hub,
        link: HubLink,
        details: LinkDetails,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.form.set(Ask::Username, details.username.clone().unwrap_or_default(), window, cx);
        if let Some(name) = &details.person_name {
            self.form.set(Ask::Name, name.clone(), window, cx);
            self.suggest_username(window, cx);
        }
        self.signs_out_others = true;
        let opens_at = details.recovery.as_ref().and_then(|recovery| recovery.opens_at);
        let step = match details.purpose {
            _ if let Some(opens_at) = opens_at => Step::Waits { hub, link, opens_at },
            LinkPurpose::Claim => Step::SetUp { hub, link },
            LinkPurpose::Join | LinkPurpose::Recover => Step::Account { hub, link, details },
        };
        self.go_to(step, window, cx);
        if std::mem::take(&mut self.wants_backup) {
            self.choose_backup(window, cx);
        }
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
            Step::Looking | Step::Unreachable(_) | Step::Who | Step::Code { .. } | Step::NewCode { .. } => &[],
            Step::Passkey { .. } | Step::NewPasskey { .. } | Step::NewRecoveryCode { .. } => &[],
            Step::Waits { .. } => &[],
            Step::Recover { .. } => &[Ask::RecoveryCode],
            Step::Where | Step::Here | Step::Prepare | Step::Card(_) | Step::Arrives | Step::Making(_) => &[],
            Step::Backups { .. } | Step::Services { .. } => &[],
            Step::Restore { source: Source::Folder, .. } => &[Ask::Folder, Ask::RecoveryKey],
            Step::Restore { .. } => &[Ask::RecoveryKey],
            Step::Find => &[Ask::Place],
            Step::There => &[Ask::Computer, Ask::Login, Ask::Password],
            Step::SetUp { .. } => &[Ask::HubName, Ask::Name],
            Step::Account { details, .. } => match details.purpose {
                LinkPurpose::Recover => &[Ask::Password],
                LinkPurpose::Join if details.person_name.is_none() => &[Ask::Name, Ask::Username, Ask::Password],
                LinkPurpose::Join | LinkPurpose::Claim => &[Ask::Username, Ask::Password],
            },
            Step::SignIn { who: Some(_), .. } => &[Ask::Password],
            Step::SignIn { who: None, .. } => &[Ask::Username, Ask::Password],
            Step::Assistant(_) => &[Ask::Assistant],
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
        self.trouble = Some(Trouble { at: Some(at), ..words.into().into() });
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
            Step::Here => self.submit_here(window, cx),
            Step::There => self.submit_there(window, cx),
            Step::SetUp { .. } => self.submit_names(window, cx),
            Step::Restore { .. } => self.submit_restore(window, cx),
            Step::Account { .. } => self.submit_account(window, cx),
            Step::SignIn { hub, .. } => {
                let hub = hub.clone();
                self.submit_sign_in(hub, window, cx);
            }
            Step::Recover { hub, .. } => {
                let hub = hub.clone();
                self.submit_recovery_code(hub, window, cx);
            }
            Step::NewRecoveryCode { .. } => self.submit_new_recovery_code(window, cx),
            Step::Assistant(account) => {
                let account = account.clone();
                self.submit_assistant(account, window, cx);
            }
            Step::Passkey { .. } => self.submit_passkey(window, cx),
            Step::NewPasskey { account, .. } => {
                let session = account.session.clone();
                self.submit_new_passkey(&session, window, cx);
            }
            Step::Looking | Step::Unreachable(_) | Step::Who | Step::Code { .. } | Step::NewCode { .. } => {}
            Step::Where | Step::Prepare | Step::Making(_) | Step::Backups { .. } | Step::Services { .. } => {}
            Step::Waits { .. } | Step::Arrives => {}
            Step::Card(Some(CardIs::Ready)) => self.go_to(Step::Arrives, window, cx),
            Step::Card(_) => {}
        }
        cx.notify();
    }

    fn submit_place(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let place = self.form.text(Ask::Place, cx).trim().to_owned();
        if place.is_empty() {
            return self.complain(Ask::Place, "Paste your invitation link or enter the hub's address.", window, cx);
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
        } else if is_recovery_code(&place) {
            let words = "This is a recovery code. Connect to your hub first, then choose “Forgot your password?”.";
            self.complain(Ask::Place, words, window, cx);
        } else if place.contains("homehub:") {
            self.complain(Ask::Place, "This link is incomplete. Copy the whole link and paste it again.", window, cx);
        } else {
            self.wait_for(async move { Hub::find(&place).await }, window, cx, |this, hub, window, cx| {
                if hub.info().claimed {
                    this.show_sign_in(hub, window, cx);
                } else {
                    let words = "This hub hasn't been set up yet. Open the app on the computer it runs on, or paste \
                                 the link shown there.";
                    this.complain(Ask::Place, words, window, cx);
                }
            });
        }
    }

    fn submit_names(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.form.is_empty(Ask::HubName, cx) {
            return self.complain(Ask::HubName, "Enter a name for your home.", window, cx);
        }
        if clean_name(&self.form.text(Ask::Name, cx)).is_err() {
            return self.complain(Ask::Name, "Enter your name.", window, cx);
        }
        self.suggest_username(window, cx);
        if let Step::SetUp { hub, link } = &self.step {
            let hub_name = hub.info().name.clone();
            let details = LinkDetails {
                purpose: LinkPurpose::Claim,
                hub_name,
                person_name: None,
                username: None,
                managed_by: vec![],
                recovery: None,
            };
            let step = Step::Account { hub: hub.clone(), link: link.clone(), details };
            self.go_to(step, window, cx);
        }
    }

    fn submit_account(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let asks = self.asks();
        let password = self.form.text(Ask::Password, cx);
        if asks.contains(&Ask::Name) && clean_name(&self.form.text(Ask::Name, cx)).is_err() {
            return self.complain(Ask::Name, "Enter your name.", window, cx);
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
            let words = "This password is too common. Try a few random words.";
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
        let used = link.clone();
        let recovers = details.recovery.is_some();
        let known = details.username.as_ref().and_then(|name| self.people.iter().find(|one| one.person.is(&hub, name)));
        let saved = known.and_then(|known| known.saved.clone());
        let signs_out_others = self.signs_out_others;
        let sign_up = async move {
            let session = match recovers {
                true => hub.get_back_in(&link, form.password, signs_out_others, saved.as_ref()).await?,
                false => hub.sign_up(&link, form).await?,
            };
            let me = session.me().await?;
            // Whoever chooses a new password may have one from before.
            let has_no_passkey = passkeys::are_possible() && session.passkeys().await.is_ok_and(|all| all.is_empty());
            Ok((session, me, has_no_passkey))
        };
        self.wait_for(sign_up, window, cx, move |this, (session, me, has_no_passkey), window, cx| {
            this.forget_prepared(&used);
            // Others who use this computer could sign in with its passkeys too, so there it has to be their own idea.
            let offers_passkey = has_no_passkey && !this.is_shared();
            // Those who look after a child can always let it back in.
            let offers_recovery_code = me.role != Role::Child;
            if !claims && !offers_passkey && !offers_recovery_code {
                return this.arrive((session, me), window, cx);
            }
            // Whoever closes the app now has an account already, and comes back to it.
            let way_in = if this.way_in.is_ready(&session) { this.way_in } else { WayIn::Password };
            remember::came_in(&session, &me, way_in, cx).detach();
            let new_here = NewHere { way_in, offers_passkey, offers_recovery_code, claims };
            this.ask_next(Account { session, me }, new_here, window, cx);
        });
    }

    /// Goes to the first thing that somebody who is new here has not been asked yet.
    fn ask_next(&mut self, account: Account, new_here: NewHere, window: &mut Window, cx: &mut Context<Self>) {
        let step = if new_here.offers_passkey {
            Step::NewPasskey { account, new_here: Some(NewHere { offers_passkey: false, ..new_here }) }
        } else if new_here.offers_recovery_code {
            let new_here = NewHere { offers_recovery_code: false, ..new_here };
            Step::NewRecoveryCode { account, new_here, code: None }
        } else if new_here.claims {
            Step::Assistant(account)
        } else {
            return self.come_in(account.session, account.me, new_here.way_in, cx);
        };
        self.go_to(step, window, cx);
        self.before.clear();
    }

    /// Without a name it stays the assistant.
    fn submit_assistant(&mut self, account: Account, window: &mut Window, cx: &mut Context<Self>) {
        if self.form.is_empty(Ask::Assistant, cx) {
            return cx.emit(Inside(account));
        }
        let Ok(name) = clean_name(&self.form.text(Ask::Assistant, cx)) else {
            return self.complain(Ask::Assistant, "Use a shorter name.", window, cx);
        };
        let session = account.session.clone();
        let call = async move { session.name_assistant(&name).await };
        self.wait_for(call, window, cx, move |_, (), _, cx| cx.emit(Inside(account)));
    }

    fn submit_sign_in(&mut self, hub: Hub, window: &mut Window, cx: &mut Context<Self>) {
        let username = match &self.who {
            Some(known) => known.person.username.clone(),
            None => self.form.text(Ask::Username, cx).trim().to_lowercase(),
        };
        let password = self.form.text(Ask::Password, cx).to_string();
        if username.is_empty() {
            return self.complain(Ask::Username, "Enter your username.", window, cx);
        }
        if password.is_empty() {
            return self.complain(Ask::Password, "Enter your password.", window, cx);
        }
        let known = self.people.iter().find(|known| known.person.is(&hub, &username));
        let saved = known.and_then(|known| known.saved.clone());
        let sign_in = async move { sign_in(&hub, saved, &username, &password).await };
        self.wait_for(sign_in, window, cx, Self::arrive);
    }

    fn begin_code(&mut self, cx: &mut Context<Self>) {
        self.trouble = None;
        cx.notify();
    }

    fn submit_code(&mut self, code: String, window: &mut Window, cx: &mut Context<Self>) {
        let Step::Code { hub, who: Known { saved: Some(saved), .. } } = &self.step else { return };
        let (hub, saved) = (hub.clone(), saved.clone());
        let sign_in = async move { with_code(&hub, &saved, &code).await };
        self.wait_for(sign_in, window, cx, Self::arrive);
    }

    /// The system asks for the passkey of whoever this page is for. Where that is nobody in particular, or their own did
    /// not work, they pick one, and that says who they are.
    fn submit_passkey(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Step::Passkey { hub, .. } | Step::SignIn { hub, .. }) = &self.step else { return };
        let hub = hub.clone();
        let who = self.who.as_ref().filter(|_| !self.is_passkey_refused).and_then(|who| who.person.id);
        let Some(keeper) = passkeys::keeper(window).filter(|_| !self.busy) else { return };
        self.trouble = None;
        let of_hub = |known: &&Known| known.person.hub.key == hub.key();
        let known = self.people.iter().filter(of_hub);
        let known = known.filter_map(|known| Some((known.person.id?, known.saved.clone()?))).collect();
        let sign_in = async move { with_passkey(&hub, keeper, known, who).await };
        self.wait_for(sign_in, window, cx, |this, (session, me): (Session, Me), window, cx| {
            let known = this.people.iter().find(|known| known.person.is(session.hub(), &me.username));
            let is_who = this.who.as_ref().is_some_and(|who| who.person.is(session.hub(), &me.username));
            match known {
                Some(known) if !is_who => this.way_in = known.person.way_in,
                // A PIN is only what the page suggests, and they already have something better.
                None if this.way_in == WayIn::Code => this.way_in = WayIn::Passkey,
                _ => {}
            }
            this.arrive((session, me), window, cx);
        });
        cx.notify();
    }

    fn submit_new_passkey(&mut self, session: &Session, window: &mut Window, cx: &mut Context<Self>) {
        let call = passkeys::have_one(session, window, cx);
        self.wait_for(call, window, cx, |this, (), window, cx| this.leave_new_passkey(true, window, cx));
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
        cx.ask_in(window, call, |this, answer, window, cx| {
            this.busy = false;
            match answer {
                Ok(value) => done(this, value, window, cx),
                Err(error) => this.fail(&error, window, cx),
            }
            cx.notify();
        })
        .detach();
    }

    fn fail(&mut self, error: &Error, window: &mut Window, cx: &mut Context<Self>) {
        use hub_client::protocol::ProblemCode::{LinkNotValid, UsernameTaken, WrongKey};
        let words = explain(error);
        match (error, &self.step) {
            (Error::WrongCode { left: 1.. }, _) => {
                self.wrong += 1;
                self.code.update(cx, |code, cx| code.set_value("", window, cx));
                self.trouble = Some(words.into());
            }
            (Error::WrongCode { .. } | Error::NoCode, _) => {
                self.use_password(window, cx);
                self.complain(Ask::Password, words, window, cx);
            }
            (error, _) if passkeys::is_cancelled(error) => {}
            (Error::NoPasskey | Error::NoPasskeyHere, _) => {
                if matches!(error, Error::NoPasskey) {
                    self.forget_passkey();
                }
                self.use_password(window, cx);
                // With the password they are in, and get to make a passkey that works here.
                if self.way_in == WayIn::Password {
                    self.way_in = WayIn::Passkey;
                }
                self.focus_next(window, cx);
                self.trouble = Some(words.into());
            }
            (Error::WrongPassword, _) => {
                self.form.set(Ask::Password, "", window, cx);
                self.complain(Ask::Password, words, window, cx);
            }
            (Error::NotARecoveryCode | Error::RecoveryCodeNotValid, Step::Recover { .. }) => {
                self.complain(Ask::RecoveryCode, words, window, cx);
            }
            (Error::Refused(problem), Step::Account { .. }) if problem.code == UsernameTaken => {
                self.complain(Ask::Username, words, window, cx);
            }
            (Error::Refused(problem), Step::Restore { .. }) if problem.code == WrongKey => {
                self.complain(Ask::RecoveryKey, words, window, cx);
            }
            (Error::Refused(problem), Step::Find) if problem.code == LinkNotValid => {
                self.complain(Ask::Place, words, window, cx);
            }
            (Error::Unreachable, Step::Find) => {
                let words = "No hub found at this address. Check the address and that you're on the same network.";
                self.complain(Ask::Place, words, window, cx);
            }
            _ => self.trouble = Some(words.into()),
        }
    }

    /// It was removed or is not theirs, so nothing should ask for it again.
    fn forget_passkey(&mut self) {
        self.is_passkey_refused = true;
        if let Some(who) = &self.who
            && let Some(known) = self.people.iter_mut().find(|known| known.person.is_same(&who.person))
        {
            known.saved = known.saved.take().map(SavedSession::without_passkey);
        }
    }

    fn arrive(&mut self, (session, me): (Session, Me), window: &mut Window, cx: &mut Context<Self>) {
        self.form.set(Ask::Password, "", window, cx);
        if self.way_in.is_ready(&session) {
            return self.come_in(session, me, self.way_in, cx);
        }
        // Whoever closes the app now still finds everything the next time, with their password.
        remember::came_in(&session, &me, WayIn::Password, cx).detach();
        let step = if self.way_in == WayIn::Passkey {
            Step::NewPasskey { account: Account { session, me }, new_here: None }
        } else {
            let choose = cx.new(|cx| ChooseCode::new(session.clone(), window, cx));
            cx.subscribe(&choose, |this, _, _, cx| this.leave_new_code(WayIn::Code, cx)).detach();
            Step::NewCode { account: Account { session, me }, choose }
        };
        self.go_to(step, window, cx);
        self.before.clear();
    }

    /// From the page that asks for a new code.
    fn leave_new_code(&mut self, way_in: WayIn, cx: &mut Context<Self>) {
        if let Step::NewCode { account: Account { session, me }, .. } = &self.step {
            self.come_in(session.clone(), me.clone(), way_in, cx);
            cx.notify();
        }
    }

    /// From the page that asks for a new passkey.
    fn leave_new_passkey(&mut self, has_one: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Step::NewPasskey { account, new_here } = &self.step else { return };
        let (account, new_here) = (account.clone(), *new_here);
        if let Some(new_here) = new_here {
            // Now with the passkey.
            remember::came_in(&account.session, &account.me, new_here.way_in, cx).detach();
            self.ask_next(account, new_here, window, cx);
        } else {
            let way_in = if has_one { WayIn::Passkey } else { WayIn::Password };
            self.come_in(account.session, account.me, way_in, cx);
        }
        cx.notify();
    }

    fn come_in(&mut self, session: Session, me: Me, way_in: WayIn, cx: &mut Context<Self>) {
        let saved = remember::came_in(&session, &me, way_in, cx);
        self.busy = true;
        cx.spawn(async move |this, cx| {
            saved.await;
            this.update(cx, |_, cx| cx.emit(Inside(Account { session, me })))
        })
        .detach();
    }

    fn try_again_later(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Step::Unreachable(again) = &self.step else { return };
        let again = again.clone();
        self.keep_trying = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(4)).await;
            let Ok(call) = this.update(cx, |_, cx| online(cx, try_again(again))) else { return };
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

    /// Sets up the new hub on this computer. They can still go back.
    fn open_new_hub(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(new) = self.new_hub_here.take() else { return };
        if let Step::Unreachable(_) = self.step {
            self.before.push(std::mem::replace(&mut self.step, Step::Looking));
        }
        self.begin(new, window, cx);
    }

    fn use_another_hub(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.form.set(Ask::Place, "", window, cx);
        self.go_to(Step::Find, window, cx);
        self.has_link = true;
    }

    /// The new hub on this computer, if somebody saw it and went on to look for another one. They can go back to it.
    fn left_new_hub(&self) -> Option<&Hub> {
        match self.before.last() {
            Some(Step::SetUp { hub, .. }) if matches!(self.step, Step::Find) => Some(hub),
            _ => None,
        }
    }

    fn hub(&self) -> Option<&Hub> {
        match &self.step {
            Step::SetUp { hub, .. } | Step::Account { hub, .. } | Step::SignIn { hub, .. } => Some(hub),
            Step::Code { hub, .. } | Step::Passkey { hub, .. } => Some(hub),
            Step::Recover { hub, .. } | Step::Waits { hub, .. } => Some(hub),
            Step::Backups { hub, .. } | Step::Services { hub, .. } | Step::Restore { hub, .. } => Some(hub),
            _ => None,
        }
    }
}
