use std::{collections::HashSet, time::Duration};

use gpui_kit::component::input::InputContentType;
use gpui_kit::prelude::*;
use gpui_kit::{
    Animation, AnimationExt, AnyElement, Context, Div, Entity, FontWeight, KeyDownEvent, Pixels, SharedString, Window,
    div, px, relative,
};
use hub_app::{passkeys, password_meter};
use hub_client::{
    Error, Hub,
    here::Start,
    protocol::{LinkDetails, LinkPurpose},
};
use hub_pages_ui::hub_details;
use hub_ui::{
    ActiveStyle, AssistantIcon, Avatar, Button, CodeField, Door, Field, Icon, Kind, Link, Notice, Portrait, Scrolls,
    StyledText, TitleBar, Tone, by_night, logo, motion::Appears, progress_ring, pt, sheet, smooth, switch,
};

use hub_app::words::{and, explain};

use super::{Ask, Step, Welcome};
use crate::{
    NAME,
    code::ChooseCode,
    remember::{Known, Person, WayIn, about_way_in, choose_way_in},
};

impl Render for Welcome {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // It is dark behind all of it, whether the app is light or dark.
        by_night(cx, |cx| self.view(window, cx))
    }
}

impl Welcome {
    fn view(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let title_bar = TitleBar::new().child(logo(px(16.))).child(NAME);
        let view = div().flex().flex_col().size_full().child(title_bar);
        if self.is_looking() {
            return view.child(looking(cx));
        }
        let can_go_back = !self.before.is_empty() && !matches!(self.step, Step::Making(_));
        let back = (can_go_back && !self.busy).then(|| {
            div().absolute().top(px(14.)).left(px(14.)).child(
                Button::back("back")
                    .kind(Kind::Subtle)
                    .on_click(cx.listener(|this, _, window, cx| this.go_back(window, cx))),
            )
        });
        let page = self
            .page(cx)
            .px(px(36.))
            .pt(if can_go_back { px(12.) } else { px(36.) })
            .pb(px(28.))
            .appears((self.page_name(), self.before.len()));
        // The next page may need more room or less.
        let page = div().id("form").min_h_0().scrolls().track_scroll(&self.scroll).child(smooth("page").child(page));
        let page = page.track_focus(&self.page).on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
            if event.keystroke.key == "enter" && !event.is_held && this.page.is_focused(window) {
                this.submit(window, cx);
            }
        }));
        // Beside the earth, or below it where there is no room beside it.
        let size = window.viewport_size();
        let has_room = size.width > size.height * 1.05;
        view.child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .justify_center()
                .w(relative(if has_room { 0.5 } else { 1. }))
                .min_w(px(480.))
                .px(px(32.))
                .pb(px(32.))
                .child(
                    div()
                        .relative()
                        .flex()
                        .flex_col()
                        .min_h_0()
                        .w_full()
                        .max_w(px(424.))
                        .mx_auto()
                        .child(sheet(RADIUS))
                        // Whatever scrolls stays below the button.
                        .children(can_go_back.then(|| div().flex_none().h(px(48.))))
                        .child(page)
                        .children(back)
                        .children(self.hub().map(|hub| self.hub_chip(hub, cx)))
                        .appears("panel"),
                ),
        )
    }
}

/// As round as a pane on Home, because it floats in front of a picture just the same.
const RADIUS: Pixels = hub_ui::TILE_RADIUS;

/// Only the house at first, because most of the time that is all it takes.
fn looking(cx: &mut Context<Welcome>) -> impl IntoElement {
    div().flex().flex_1().items_center().justify_center().child(progress_ring("looking", px(32.), cx)).with_animation(
        "patience",
        Animation::new(Duration::from_millis(1600)),
        |ring, t| ring.opacity(((t - 0.7) / 0.3).max(0.)),
    )
}

impl Welcome {
    /// Changes with every new page, so that each one moves into view.
    fn page_name(&self) -> &'static str {
        match self.step {
            Step::Looking => "looking",
            Step::Unreachable(_) => "unreachable",
            Step::Who => "who",
            Step::Find => "find",
            Step::Where => "where",
            Step::Here => "here",
            Step::There => "there",
            Step::Prepare => "prepare",
            Step::Card(_) => "card",
            Step::Arrives => "arrives",
            Step::Making(_) => "making",
            Step::SetUp { .. } => "set-up",
            Step::Backups { .. } => "backups",
            Step::Services { .. } => "services",
            Step::Restore { .. } => "restore",
            Step::Account { .. } => "account",
            Step::SignIn { .. } => "sign-in",
            Step::Code { .. } => "code",
            Step::Passkey { .. } => "passkey",
            Step::Recover { .. } => "recover",
            Step::Waits { .. } => "waits",
            Step::NewCode { .. } => "new-code",
            Step::NewRecoveryCode { code: None, .. } => "new-recovery-code",
            Step::NewRecoveryCode { .. } => "recovery-code",
            Step::NewPasskey { .. } => "new-passkey",
            Step::Assistant(_) => "assistant",
        }
    }

    fn page(&self, cx: &mut Context<Self>) -> Div {
        match &self.step {
            Step::Looking => div(),
            Step::Unreachable(_) => self.unreachable(cx),
            Step::Who => self.who_is_here(cx),
            Step::Find => self.find(cx),
            Step::Where => self.places(cx),
            Step::Here => self.here(cx),
            Step::There => self.there(cx),
            Step::Prepare => self.prepare(cx),
            Step::Card(found) => self.card(*found, cx),
            Step::Arrives => self.arrives(cx),
            Step::Making(making) => self.making(making, cx),
            Step::SetUp { .. } => self.set_up(cx),
            Step::Backups { found, .. } => self.backups(found.as_deref(), cx),
            Step::Services { .. } => self.services(cx),
            Step::Restore { source, .. } => self.restore(source, cx),
            Step::Account { hub, details, .. } => {
                let (title, text) = match details.purpose {
                    LinkPurpose::Claim => {
                        ("Create your account".to_owned(), "You'll use it to sign in on all your devices.".to_owned())
                    }
                    LinkPurpose::Join => {
                        let home = &details.hub_name;
                        let title = match details.person_name.as_deref().and_then(|name| name.split_whitespace().next())
                        {
                            Some(name) => format!("Welcome, {name}"),
                            None => "Welcome".to_owned(),
                        };
                        (title, format!("You've been invited to {home}. Create your account to join."))
                    }
                    LinkPurpose::Recover => {
                        let who = details.username.as_deref().unwrap_or("your account");
                        ("Choose a new password".to_owned(), format!("For {who} at {}.", hub.info().name))
                    }
                };
                self.account(details, title, text, cx)
            }
            Step::SignIn { hub, who } => self.sign_in(hub.info().name.clone(), who.as_ref(), cx),
            Step::Code { hub, who } => self.ask_code(&hub.info().name, &who.person, cx),
            Step::Passkey { hub, who } => self.ask_passkey(&hub.info().name, &who.person, cx),
            Step::Recover { hub, who } => self.recover(&hub.info().name, who.as_ref(), cx),
            Step::Waits { opens_at, .. } => self.waits(*opens_at, cx),
            Step::NewCode { choose, .. } => self.new_code(choose, cx),
            Step::NewRecoveryCode { account, code, .. } => self.new_recovery_code(&account.me, code.as_ref(), cx),
            Step::NewPasskey { new_here, .. } => self.new_passkey(new_here.is_some(), cx),
            Step::Assistant(_) => self.assistant(cx),
        }
    }

    /// Everybody who uses this computer. One click, and a password for whoever wants to be asked for it.
    fn who_is_here(&self, cx: &mut Context<Self>) -> Div {
        let homes: HashSet<_> = self.people.iter().map(|known| known.person.hub.key).collect();
        // Whoever was here last is the first one in the list, but a face that is in another place every time is one that
        // people click by mistake.
        let mut in_order: Vec<usize> = (0..self.people.len()).collect();
        in_order.sort_by_cached_key(|index| self.people[*index].person.name.to_lowercase());
        let portraits = in_order.into_iter().map(|index| {
            let known = &self.people[index];
            let person = &known.person;
            let namesake = |other: &&Known| other.person.first_name() == person.first_name();
            let call = if self.people.iter().filter(namesake).count() > 1 { &person.name } else { person.first_name() };
            let comes = self.busy && self.who.as_ref().is_some_and(|who| who.person.is_same(person));
            Portrait::new(
                ("person", index),
                person.name.clone(),
                call.to_owned(),
                cx.listener(move |this, _, window, cx| {
                    if !this.busy {
                        this.is_expected = true;
                        this.let_in(this.people[index].clone(), window, cx);
                    }
                }),
            )
            .of(person.id)
            .travels()
            .locked(!known.is_open())
            .busy(comes)
            .when(homes.len() > 1, |this| this.note(person.hub.name.clone()))
            .when(self.tidying, |this| {
                this.on_remove(cx.listener(move |this, _, window, cx| this.remove(index, window, cx)))
            })
            .into_any_element()
        });
        let somebody = Portrait::empty("somebody", "Add account").on_click(cx.listener(|this, _, window, cx| {
            if !this.busy {
                this.let_somebody_in(window, cx);
            }
        }));
        let portraits: Vec<_> =
            portraits.chain((!self.tidying).then(|| somebody.into_any_element())).enumerate().collect();
        let (title, text) = if self.tidying {
            ("Remove an account", "Select an account to remove it from this computer. It isn't deleted from the hub.")
        } else {
            ("Who's signing in?", "Select your account.")
        };
        column()
            .child(heading(title, text, cx))
            .child(self.notice(cx))
            .child(div().flex().flex_wrap().gap_x(px(14.)).gap_y(px(8.)).children(
                portraits.into_iter().map(|(turn, portrait)| div().child(portrait).appears(("portrait", turn))),
            ))
            .child(Link::new(
                "tidy",
                if self.tidying { "Done" } else { "Remove an account" },
                cx.listener(|this, _, _, cx| {
                    this.tidying = !this.tidying;
                    cx.notify();
                }),
            ))
    }

    fn unreachable(&self, cx: &mut Context<Self>) -> Div {
        let another = Button::new("another", "Use another hub")
            .on_click(cx.listener(|this, _, window, cx| this.use_another_hub(window, cx)));
        // It takes a moment until it answers, and nothing should change until then.
        if self.hub_sleeps || self.wakes.is_some() {
            return self.asleep(cx).child(another);
        }
        let title = match &self.who {
            Some(known) => format!("Can't connect to {}", known.person.hub.name),
            None => "Can't connect to your hub".into(),
        };
        let words = match &self.trouble {
            Some(trouble) => trouble.words.clone(),
            None => explain(&Error::Unreachable),
        };
        let restore = cx.listener(|this, _, window, cx| this.restore_lost_hub(window, cx));
        column()
            .child(heading(title, words, cx))
            .child(self.failure(cx))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .text_body(&cx.style())
                    .child(progress_ring("trying", px(18.), cx))
                    .child(div().flex_1().min_w_0().child("Retrying. You'll be signed in when the hub responds.")),
            )
            .children(self.new_hub(cx))
            .child(div().flex().flex_wrap().items_center().gap(px(16.)).pt(px(4.)).child(another).child(Link::new(
                "restore",
                "Restore from backup",
                restore,
            )))
    }

    /// Leads to the new hub on this computer.
    fn new_hub(&self, cx: &mut Context<Self>) -> Option<Door> {
        let open = cx.listener(|this, _, window, cx| this.open_new_hub(window, cx));
        let new = Door::new("new-hub", "New hub", "On this computer, not set up yet").on_click(open);
        self.new_hub_here.is_some().then_some(new)
    }

    fn find(&self, cx: &mut Context<Self>) -> Div {
        let new_here = match &self.new_hub_here {
            Some(Start::SetUp(hub, ..)) => Some(hub.key()),
            _ => None,
        };
        let new_hub = self.new_hub(cx);
        let nearby = self.nearby.iter().filter(|hub| Some(hub.key()) != new_here);
        let has_door = new_hub.is_some() || !self.nearby.is_empty();
        let doors = nearby.enumerate().map(|(index, hub)| {
            let info = hub.info();
            let door = if info.claimed {
                let hub = hub.clone();
                let go_in = cx.listener(move |this, _, window, cx| this.show_sign_in(hub.clone(), window, cx));
                Door::new(("door", index), info.name.clone(), "On your network").on_click(go_in)
            } else if self.left_new_hub().is_some_and(|new| new.key() == hub.key()) {
                let go_back = cx.listener(|this, _, window, cx| this.go_back(window, cx));
                Door::new(("door", index), "New hub", "On this computer").on_click(go_back)
            } else if hub_client::local_hub() == Some(hub.key()) && hub_setup::has_hub_for_here() {
                // Installing it again brings its link, and only an administrator can do that.
                let take = cx.listener(|this, _, window, cx| this.go_to(Step::Here, window, cx));
                Door::new(("door", index), "New hub", "On this computer").on_click(take)
            } else if let Some(link) = self.link_of_prepared(hub) {
                let open = cx.listener(move |this, _, window, cx| this.meet_prepared(link.clone(), window, cx));
                Door::new(("door", index), "Your new hub", "Ready to set up").on_click(open)
            } else if let Some(address) = hub.address().filter(|_| hub_setup::has_hub_for_others()) {
                // Whoever can sign in to its computer owns it, so that works as well as the link.
                let take = cx.listener(move |this, _, window, cx| this.take_over(&address, window, cx));
                Door::new(("door", index), "New hub", "Not set up yet").on_click(take)
            } else {
                Door::new(("door", index), "New hub", "Paste the link it shows to set it up")
            };
            div().child(door).appears(("door", index))
        });
        let searching = div()
            .flex()
            .items_center()
            .gap(px(11.))
            .h(px(20.))
            .text_caption(&cx.style())
            .child(progress_ring("searching", px(14.), cx))
            .child(if self.has_looked { "No hub found yet. Still searching…" } else { "Searching your network…" });
        let about = "Your hub is the computer at home that stores your data and runs your assistant.";
        let page = column()
            .child(heading("Connect to your hub", about, cx))
            .child(self.notice(cx))
            .child(self.failure(cx))
            .child(self.sleeper(cx));
        let no_hub = cx.listener(|this, _, window, cx| this.make_hub(window, cx));
        let page = if has_door {
            page.child(div().flex().flex_col().gap(px(10.)).children(doors).children(new_hub))
        } else {
            page.child(searching)
        };
        // One thing at a time: most people only need the door.
        if has_door && !self.has_link && self.form.is_empty(Ask::Place, cx) {
            let use_link = cx.listener(|this, _, window, cx| {
                this.has_link = true;
                this.form.focus(Ask::Place, window, cx);
                cx.notify();
            });
            return page.child(
                div()
                    .flex()
                    .justify_between()
                    .child(Link::new("link", "Enter a link or address", use_link))
                    .child(Link::new("no-hub", "Set up a new hub", no_hub)),
            );
        }
        page.child(
            self.field(Ask::Place, "Invitation or address")
                .icon(Icon::Link)
                .hint("Paste your invitation, or enter the hub's address, such as 192.168.1.20."),
        )
        .child(self.go_on("Continue", cx))
        .children(
            (!has_door)
                .then(|| Door::new("no-hub", "No hub yet?", "Set up a new one").icon(Icon::Add).on_click(no_hub)),
        )
    }

    fn set_up(&self, cx: &mut Context<Self>) -> Div {
        column()
            .child(heading("Set up your home", "Choose a name for your home and enter yours.", cx))
            .child(self.notice(cx))
            .child(self.field(Ask::HubName, "Name of your home").icon(Icon::Home).hint("Shown to everyone you invite."))
            .child(self.field(Ask::Name, "Your name").icon(Icon::Person).content_type(InputContentType::Name))
            .child(self.go_on("Next", cx))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .child(Link::new(
                        "restore",
                        "Restore from backup",
                        cx.listener(|this, _, window, cx| this.choose_backup(window, cx)),
                    ))
                    .children((!self.has_made_hub).then(|| {
                        Link::new(
                            "another",
                            "Connect to an existing hub",
                            cx.listener(|this, _, window, cx| this.use_another_hub(window, cx)),
                        )
                    })),
            )
    }

    fn account(&self, details: &LinkDetails, title: String, text: String, cx: &mut Context<Self>) -> Div {
        let asks = self.asks();
        let is_new = details.purpose != LinkPurpose::Recover;
        let action = if is_new { "Create account" } else { "Save and sign in" };
        let first_names = details.managed_by.iter().filter_map(|name| name.split_whitespace().next());
        let managers = and(first_names);
        let (managed, lost) = match &managers {
            None if is_new => (None, "Next, you can create a recovery code in case you forget it.".to_owned()),
            None => (None, String::new()),
            Some(managers) => (
                Some(Notice::new(Tone::Info, format!("Managed by {managers}")).text(
                    "They can change your profile, sign out your devices, reset your password, and decide who in \
                     other homes can contact you.",
                )),
                format!("If you forget your password, ask {managers}."),
            ),
        };
        let recovery = details.recovery.as_ref();
        let stays_locked = recovery.is_some_and(|recovery| recovery.wrapped_account_key.is_none());
        column()
            .child(heading(title, text, cx))
            .child(self.notice(cx))
            .when(asks.contains(&Ask::Name), |this| {
                this.child(self.field(Ask::Name, "Your name").icon(Icon::Person).content_type(InputContentType::Name))
            })
            .when(asks.contains(&Ask::Username), |this| {
                this.child(
                    self.field(Ask::Username, "Username").icon(Icon::Person).content_type(InputContentType::Username),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(
                        self.field(Ask::Password, "Password")
                            .icon(Icon::Lock)
                            .password()
                            .content_type(InputContentType::NewPassword)
                            .when(self.strength.is_none(), |this| this.hint("At least 10 characters.")),
                    )
                    .child(smooth("strength").in_gap(px(8.)).children(
                        self.strength.filter(|_| self.trouble.is_none()).map(|strength| password_meter(strength, cx)),
                    )),
            )
            .child(self.next_time(cx))
            .children(recovery.map(|_| self.sign_out_others(cx)))
            .children(managed)
            .children(stays_locked.then(|| {
                Notice::new(Tone::Caution, "You'll lose access to your old messages").text(
                    "They're encrypted for you, and a code from the hub's computer can't open them. To keep them, use \
                     your password, a passkey or your own recovery code instead.",
                )
            }))
            .child(self.go_on(action, cx))
            .children((!lost.is_empty()).then(|| div().text_caption(&cx.style()).child(lost)))
    }

    fn assistant(&self, cx: &mut Context<Self>) -> Div {
        let has_name = !self.form.is_empty(Ask::Assistant, cx);
        let text = "Your home has an AI assistant that answers questions and helps in your chats.";
        column()
            .child(AssistantIcon::new("assistant", px(56.)).working(has_name))
            .child(heading("Name your assistant", text, cx))
            .child(self.notice(cx))
            .child(self.field(Ask::Assistant, "Name").icon(Icon::Assistant).hint("You can change this later."))
            .child(self.go_on("Finish", cx))
    }

    fn sign_in(&self, home: String, who: Option<&Known>, cx: &mut Context<Self>) -> Div {
        let top = match who {
            Some(Known { person, .. }) => {
                welcome_back(person, format!("Enter your password to sign in to {home}."), cx)
            }
            None if self.people.is_empty() => heading("Welcome back", format!("Sign in to {home}."), cx),
            None => heading("Sign in", format!("Sign in to {home}."), cx),
        };
        let other = match who {
            Some(_) => self.somebody_else(cx),
            None => Some(Link::new(
                "another",
                "I have an invitation",
                cx.listener(|this, _, window, cx| this.use_another_hub(window, cx)),
            )),
        };
        column()
            .child(top)
            .children(self.restored_notice())
            .child(self.notice(cx))
            .when(who.is_none(), |this| {
                this.child(
                    self.field(Ask::Username, "Username").icon(Icon::Person).content_type(InputContentType::Username),
                )
            })
            .child(
                self.field(Ask::Password, "Password")
                    .icon(Icon::Lock)
                    .password()
                    .content_type(InputContentType::Password),
            )
            .child(self.next_time(cx))
            .child(div().flex().flex_col().gap(px(10.)).child(self.go_on("Sign in", cx)).children(
                passkeys::are_possible().then(|| {
                    Button::new("passkey", "Sign in with a passkey")
                        .icon(Icon::Key)
                        .large()
                        .wide()
                        .disabled(self.busy)
                        .on_click(cx.listener(|this, _, window, cx| this.submit_passkey(window, cx)))
                }),
            ))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .child(Link::new(
                        "forgot",
                        "Forgot your password?",
                        cx.listener(|this, _, window, cx| this.use_recovery_code(window, cx)),
                    ))
                    .children(other),
            )
    }

    /// The page for somebody with a code. The last digit is enough to go on.
    fn ask_code(&self, home: &str, person: &Person, cx: &mut Context<Self>) -> Div {
        let password = cx.listener(|this, _, window, cx| this.use_password(window, cx));
        column()
            .child(welcome_back(person, format!("Enter your PIN to open {home}."), cx))
            .child(
                CodeField::new(&self.code, "PIN")
                    .error(self.trouble.as_ref().map(|trouble| trouble.words.clone()), self.wrong)
                    .busy(self.busy),
            )
            .child(
                div()
                    .flex()
                    .justify_between()
                    .child(Link::new("password", "Use password instead", password))
                    .children(self.somebody_else(cx)),
            )
    }

    /// The page for somebody with a passkey. The system asks for it in a window of its own.
    fn ask_passkey(&self, home: &str, person: &Person, cx: &mut Context<Self>) -> Div {
        let password = cx.listener(|this, _, window, cx| this.use_password(window, cx));
        column()
            .child(welcome_back(person, format!("Use your passkey to sign in to {home}."), cx))
            .child(self.notice(cx))
            .child(self.go_on("Sign in with a passkey", cx))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .child(Link::new("password", "Use password instead", password))
                    .children(self.somebody_else(cx)),
            )
    }

    fn new_passkey(&self, is_new: bool, cx: &mut Context<Self>) -> Div {
        let text = if is_new {
            "Sign in with Windows Hello, your phone or a security key, even if you forget your password."
        } else {
            "Sign in with Windows Hello, your phone or a security key. Your password stays the same."
        };
        let not_now = cx.listener(|this, _, window, cx| this.leave_new_passkey(false, window, cx));
        column()
            .child(heading("Create a passkey", text, cx))
            .child(self.notice(cx))
            .child(self.go_on("Create passkey", cx))
            .child(div().flex().child(Link::new("not-now", "Not now", not_now)))
    }

    fn new_code(&self, choose: &Entity<ChooseCode>, cx: &mut Context<Self>) -> Div {
        let text = "Use a 4-digit PIN to sign in on this computer. Your password stays the same.";
        let not_now = cx.listener(|this, _, _, cx| this.leave_new_code(WayIn::Password, cx));
        column()
            .child(heading("Create a PIN", text, cx))
            .child(choose.clone())
            .child(div().flex().child(Link::new("not-now", "Not now", not_now)))
    }

    /// Whoever shares this computer finds this on the page before.
    fn somebody_else(&self, cx: &mut Context<Self>) -> Option<Link> {
        let go = cx.listener(|this, _, window, cx| this.let_somebody_in(window, cx));
        (!self.is_shared()).then(|| Link::new("somebody", "Use another account", go))
    }

    /// Whoever has this computer to themselves only says whether they stay signed in. Those who share it have more to
    /// choose from.
    fn next_time(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let style = cx.style();
        let pick = cx.listener(|this, way_in: &WayIn, _, cx| {
            this.way_in = *way_in;
            cx.notify();
        });
        let before = self.who.as_ref().map(|known| known.person.way_in);
        let about = match (before, self.way_in) {
            (Some(WayIn::Password), WayIn::Passkey) => "You can create a passkey after you sign in.",
            (_, way_in) => about_way_in(way_in),
        };
        let choice = if self.is_shared() {
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(div().text_label(&style).child("Next time on this computer"))
                .child(
                    div().flex().child(choose_way_in(self.way_in, move |way_in, window, cx| pick(&way_in, window, cx))),
                )
        } else {
            let otherwise = before.filter(|way_in| *way_in != WayIn::Open).unwrap_or(WayIn::Password);
            let stays = self.way_in == WayIn::Open;
            div().flex().child(switch("stay", "Stay signed in", stays, cx, move |stays, window, cx| {
                pick(if stays { &WayIn::Open } else { &otherwise }, window, cx)
            }))
        };
        div().flex().flex_col().gap(px(6.)).child(choice).child(div().text_caption(&style).child(about))
    }

    pub(super) fn field(&self, ask: Ask, label: &'static str) -> Field {
        let error =
            self.trouble.as_ref().filter(|trouble| trouble.at == Some(ask)).map(|trouble| trouble.words.clone());
        Field::new(self.form.state(ask), label).error(error).disabled(self.busy)
    }

    /// Trouble that does not belong to a field.
    pub(super) fn notice(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let trouble = self.trouble.as_ref().filter(|trouble| trouble.at.is_none());
        smooth("notice")
            .in_gap(GAP)
            .children(trouble.map(|trouble| self.caution(trouble.words.clone(), trouble.reason.clone(), cx)))
    }

    /// The hub on this computer could not start.
    pub(super) fn failure(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let words = "Couldn't start the hub on this computer";
        smooth("failure")
            .in_gap(GAP)
            .children(self.failure_here.clone().map(|reason| self.caution(words.into(), Some(reason), cx)))
    }

    /// The reason comes from a program, and is only for whoever asks.
    fn caution(&self, words: SharedString, reason: Option<SharedString>, cx: &Context<Self>) -> Notice {
        let notice = Notice::new(Tone::Caution, words);
        let Some(reason) = reason else { return notice };
        let more = Link::new(
            "why",
            if self.shows_help { "Hide details" } else { "Show details" },
            cx.listener(|this, _, _, cx| {
                this.shows_help = !this.shows_help;
                cx.notify();
            }),
        );
        notice
            .child(
                smooth("reason")
                    .children(self.shows_help.then(|| div().py(px(4.)).text_caption(&cx.style()).child(reason))),
            )
            .child(div().flex().child(more))
    }

    pub(super) fn go_on(&self, label: &'static str, cx: &mut Context<Self>) -> impl IntoElement {
        div().pt(px(4.)).child(
            Button::new("go-on", label)
                .primary()
                .large()
                .wide()
                .busy(self.busy)
                .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx))),
        )
    }

    /// Says which hub this is and that the line is safe. Opens up for whoever wants to know more.
    fn hub_chip(&self, hub: &Hub, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let name = if hub.info().claimed { hub.info().name.clone() } else { "New hub".to_owned() };
        div()
            .flex()
            .flex_col()
            .flex_none()
            .border_t_1()
            .border_color(c.divider)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .py(px(12.))
                    .pl(px(36.))
                    .pr(px(20.))
                    .child(Icon::Shield.size(px(20.)).text_color(c.text_secondary))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_body(&style).truncate().child(name))
                            .child(div().text_caption(&style).child("Encrypted connection")),
                    )
                    .child(
                        Button::arrow_only(
                            "details",
                            self.shows_details,
                            if self.shows_details { "Hide details" } else { "Show details" },
                        )
                        .kind(Kind::Subtle)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.shows_details = !this.shows_details;
                            cx.notify();
                        })),
                    ),
            )
            .child(
                smooth("details")
                    .children(self.shows_details.then(|| div().px(px(36.)).pb(px(24.)).child(hub_details(hub)))),
            )
            .into_any_element()
    }
}

pub(super) const GAP: Pixels = px(18.);

pub(super) fn column() -> Div {
    div().flex().flex_col().gap(GAP)
}

fn welcome_back(person: &Person, text: String, cx: &Context<Welcome>) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(16.))
        .child(Avatar::new(person.name.clone()).of(person.id).size(px(72.)).travels())
        .child(heading(format!("Welcome back, {}", person.first_name()), text, cx))
}

pub(super) fn heading(title: impl Into<SharedString>, text: impl Into<SharedString>, cx: &Context<Welcome>) -> Div {
    let style = cx.style();
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .pb(px(6.))
        .child(div().heading(&style, pt(34.)).font_weight(FontWeight::SEMIBOLD).child(title.into()))
        .child(div().text_note(&style).child(text.into()))
}
