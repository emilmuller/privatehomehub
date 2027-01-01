//! Setting up the hub of a home: on this computer, or on a small one that is always on. Nobody has to open a terminal for
//! it.

use std::{
    path::PathBuf,
    sync::OnceLock,
    time::{Duration, Instant},
};

use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, SharedString, Task, Window, div, px};
use hub_app::{AskHub, online, words::capital};
use hub_client::{Error, Hub, protocol::HubLink};
use hub_setup::{Computer, Done, Place, Stage};
use hub_ui::{
    ActiveStyle, Button, Door, Icon, Link, Notice, StyledText, Tone, high, motion::Appears, progress_ring, share_ring,
    smooth, switch,
};
use tokio::sync::mpsc::unbounded_channel;

use super::{
    Ask, Step, Trouble, Welcome,
    view::{GAP, column, heading},
};

/// The folder that the app was installed from, if it has the programs of the hub as well, such as a memory stick.
pub static PACKAGES: OnceLock<PathBuf> = OnceLock::new();

/// Where people get the program that prepares a memory card.
pub(super) const IMAGER: &str = "https://www.raspberrypi.com/software/";

/// A hub that is being put in place.
pub struct Making {
    /// The other computer, or this one.
    there: Option<String>,
    stage: Stage,
}

/// What there is to do, in this order.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Part {
    Get,
    Bring,
    Start,
}

impl Part {
    fn of(stage: &Stage) -> Self {
        match stage {
            // Nobody sees this before the other computer has let the app in.
            Stage::Greeting | Stage::Getting(_) => Self::Get,
            Stage::Sending(_) => Self::Bring,
            Stage::Doing(_) => Self::Start,
        }
    }
}

/// What the switch starts with: a computer that somebody works at does nothing by itself until they want it.
pub const STARTS_BY_ITSELF: bool = false;

impl Welcome {
    pub(super) fn make_hub(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.wants_backup = false;
        self.go_to(Step::Where, window, cx);
    }

    /// From the page that says that the hub can't be reached, which is where Back leads.
    pub(super) fn restore_lost_hub(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let unreachable = std::mem::replace(&mut self.step, Step::Looking);
        self.make_hub(window, cx);
        self.before.push(unreachable);
        self.wants_backup = true;
    }

    /// A new hub that was set up on another computer, but has no owner yet. Setting it up again brings its link.
    pub(super) fn take_over(&mut self, address: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.form.set(Ask::Computer, hub_setup::host(address), window, cx);
        self.go_to(Step::There, window, cx);
    }

    /// Looks for a small computer until there is one, such as while it starts for the first time.
    pub(super) fn look_for_computer(&self, window: &mut Window, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn_in(window, async move |this, cx| {
            loop {
                let Ok(look) = this.update(cx, |_, cx| online(cx, hub_setup::likely_computer())) else { return };
                if let Some(address) = look.await {
                    let _ = this.update_in(cx, |this, window, cx| this.found_computer(address, window, cx));
                    return;
                }
                cx.background_executor().timer(Duration::from_secs(3)).await;
            }
        })
    }

    fn found_computer(&mut self, address: String, window: &mut Window, cx: &mut Context<Self>) {
        if !self.form.is_empty(Ask::Computer, cx) {
            return;
        }
        self.form.set(Ask::Computer, address, window, cx);
        if self.form.is_focused(Ask::Computer, window, cx) {
            self.form.focus(Ask::Login, window, cx);
        }
        self.found_computer = true;
        cx.notify();
    }

    pub(super) fn submit_there(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let [address, user] = [Ask::Computer, Ask::Login].map(|ask| self.form.text(ask, cx).trim().to_owned());
        let password = self.form.text(Ask::Password, cx).to_string();
        if address.is_empty() {
            let words = "Enter the name or address of the computer.";
            return self.complain(Ask::Computer, words, window, cx);
        }
        if user.is_empty() {
            return self.complain(Ask::Login, "Enter the username.", window, cx);
        }
        if password.is_empty() {
            return self.complain(Ask::Password, "Enter the password.", window, cx);
        }
        self.make(Some(address.clone()), Place::There(Computer { address, user, password }), true, window, cx);
        // They stay here until the other computer has let the app in, because what they typed may not be right.
        self.busy = true;
        cx.notify();
    }

    pub(super) fn submit_here(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.make(None, Place::Here, self.starts_by_itself, window, cx);
        self.show_making(None, Stage::Getting(0.), window, cx);
    }

    fn make(
        &mut self,
        there: Option<String>,
        place: Place,
        by_itself: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (say, mut said) = unbounded_channel();
        let made = online(cx, async move {
            let made = hub_setup::set_up_hub(place, PACKAGES.get().cloned(), by_itself, move |stage| {
                let _ = say.send(stage);
            });
            made.await
        });
        self.made = Some(cx.spawn_in(window, async move |this, cx| {
            while let Some(stage) = said.recv().await {
                let there = there.clone();
                if this.update_in(cx, |this, window, cx| this.show_making(there, stage, window, cx)).is_err() {
                    return;
                }
            }
            let made = made.await;
            let _ = this.update_in(cx, |this, window, cx| this.made(there, made, window, cx));
        }));
    }

    fn show_making(&mut self, there: Option<String>, stage: Stage, window: &mut Window, cx: &mut Context<Self>) {
        match &mut self.step {
            Step::Making(making) => making.stage = stage,
            _ if stage == Stage::Greeting => {}
            _ => {
                self.go_to(Step::Making(Making { there, stage }), window, cx);
                // There is no way back until it is done.
                self.busy = true;
            }
        }
        cx.notify();
    }

    fn made(
        &mut self,
        there: Option<String>,
        made: hub_setup::Result<Done>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let address = there.unwrap_or_else(|| "localhost".into());
        match made {
            Ok(Done::New(link)) => self.meet(meet_new(link), window, cx),
            Ok(Done::Known) => {
                self.meet(async move { Ok((Hub::find(&hub_setup::host(&address)).await?, None)) }, window, cx)
            }
            Err(error) => {
                self.leave_making(window, cx);
                self.cannot_make(&error, window, cx);
            }
        }
    }

    /// Back to where they can try again.
    fn leave_making(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.busy = false;
        if matches!(self.step, Step::Making(_)) {
            self.go_back(window, cx);
        }
    }

    /// Goes on with the hub that runs now.
    pub(super) fn meet(
        &mut self,
        hub: impl Future<Output = Result<(Hub, Option<(HubLink, hub_client::protocol::LinkDetails)>), Error>>
        + Send
        + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.ask_in(window, hub, |this, hub, window, cx| {
            match hub {
                // Nobody goes back from here to where it was made.
                Ok((hub, link)) => {
                    this.step = Step::Looking;
                    this.before.clear();
                    this.has_made_hub = true;
                    match link {
                        Some((link, details)) => this.open_link(hub, link, details, window, cx),
                        None => this.show_sign_in(hub, window, cx),
                    }
                }
                Err(error) => {
                    this.leave_making(window, cx);
                    let words = "The hub was installed, but this computer can't connect to it. Check that both \
                                     are on the same network, and try again.";
                    tracing::warn!(%error, "the new hub does not answer");
                    this.trouble = Some(words.into());
                }
            }
            cx.notify();
        })
        .detach();
    }

    fn cannot_make(&mut self, error: &hub_setup::Error, window: &mut Window, cx: &mut Context<Self>) {
        use hub_setup::Error::{Hub, NotSuited, Refused, Release, Unreachable, WrongPassword};
        tracing::warn!(%error, "the hub could not be set up");
        match error {
            Unreachable => {
                let words = "Can't connect to this computer. Check that it's turned on, connected to your network, \
                             and that SSH is enabled.";
                self.complain(Ask::Computer, words, window, cx);
            }
            WrongPassword => {
                self.form.set(Ask::Password, "", window, cx);
                self.complain(Ask::Password, "Wrong username or password.", window, cx);
            }
            Refused => {
                let words = "Windows needs administrator permission to install the hub. Try again and choose Yes.";
                self.stumble(words, None, cx);
            }
            // Says it in words for people.
            NotSuited(why) => self.stumble(sentence(why), None, cx),
            Hub(why) => {
                let words =
                    "The hub was installed but couldn't start. Its computer needs internet access the first time.";
                self.stumble(words, Some(sentence(why)), cx);
            }
            Release(error) => {
                let words = "Couldn't download the hub. Check this computer's internet connection.";
                self.stumble(words, Some(sentence(&error.to_string())), cx);
            }
            error => self.stumble("Something went wrong.", Some(sentence(&error.to_string())), cx),
        }
    }

    pub(super) fn stumble(&mut self, words: impl Into<SharedString>, reason: Option<String>, cx: &mut Context<Self>) {
        self.trouble = Some(Trouble { at: None, words: words.into(), reason: reason.map(Into::into) });
        cx.notify();
    }

    /// Where the hub is to live.
    pub(super) fn places(&self, cx: &mut Context<Self>) -> Div {
        let green = cx.listener(|this, _, window, cx| this.go_to(Step::Card(None), window, cx));
        let small = cx.listener(|this, _, window, cx| this.go_to(Step::There, window, cx));
        let here = cx.listener(|this, _, window, cx| this.go_to(Step::Here, window, cx));
        let text = "The hub is the program that stores your home's data. It runs on a computer you own.";
        // Whoever builds the app has only the hub next to it, which is for this computer.
        let small = hub_setup::has_hub_for_others().then(|| {
            Door::new("small", "Another computer", "Such as a Raspberry Pi. Best if it's always on")
                .icon(Icon::Chip)
                .on_click(small)
        });
        let green = Door::new("green", "Home Assistant Green", "You need a microSD card or a USB stick")
            .icon(Icon::Home)
            .on_click(green);
        let here = hub_setup::has_hub_for_here().then(|| {
            Door::new("here", "This computer", "Available when this computer is on").icon(Icon::Laptop).on_click(here)
        });
        let doors = [small, Some(green), here].into_iter().flatten();
        column()
            .child(heading("Where do you want to install the hub?", text, cx))
            .child(self.notice(cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .children(doors.enumerate().map(|(turn, door)| div().child(door).appears(("place", turn)))),
            )
            .child(
                div().text_caption(&cx.style()).child("You can move the hub and its data to another computer later."),
            )
    }

    pub(super) fn here(&self, cx: &mut Context<Self>) -> Div {
        let toggle = cx.listener(|this, on: &bool, _, cx| {
            this.starts_by_itself = *on;
            cx.notify();
        });
        let text = if self.starts_by_itself {
            "Others can connect whenever this computer is on."
        } else {
            "Others can connect until you turn off this computer. After that, you have to start the hub from the app."
        };
        column()
            .child(heading("Install on this computer", text, cx))
            .child(self.notice(cx))
            .child(switch("by-itself", "Start with the computer", self.starts_by_itself, cx, move |on, window, cx| {
                toggle(&on, window, cx)
            }))
            .child(self.go_on("Install", cx))
            .when(cfg!(windows), |this| {
                this.child(div().text_caption(&cx.style()).child(
                    "Windows asks for administrator permission, because the hub gets its own account on this computer. \
                     That way, other programs can't read your home's data.",
                ))
            })
    }

    pub(super) fn there(&self, cx: &mut Context<Self>) -> Div {
        let text = "The app installs the hub over SSH. You only need to sign in once.";
        let hint = if self.found_computer {
            "We found this Raspberry Pi on your network."
        } else {
            "For example raspberrypi.local or an IP address."
        };
        let prepare = cx.listener(|this, _, window, cx| this.go_to(Step::Prepare, window, cx));
        column()
            .child(heading("Install on another computer", text, cx))
            .child(self.notice(cx))
            .child(self.field(Ask::Computer, "Name or address").icon(Icon::Chip).hint(hint))
            .child(self.field(Ask::Login, "Username").icon(Icon::Person))
            .child(self.field(Ask::Password, "Password").icon(Icon::Lock).password())
            .child(self.go_on("Install", cx))
            .child(div().flex().child(Link::new("prepare", "How to prepare a Raspberry Pi", prepare)))
    }

    /// How a computer gets ready that has nothing on it yet.
    pub(super) fn prepare(&self, cx: &mut Context<Self>) -> Div {
        let text = "You need a Raspberry Pi 4 or 5. This takes about ten minutes.";
        let steps = [
            "Insert the Raspberry Pi's memory card into this computer and open Raspberry Pi Imager (free).",
            "Choose Raspberry Pi OS Lite (64-bit). Set a username and password, and enable SSH.",
            "Insert the card into the Raspberry Pi. Connect it to your router, then to power, and wait a few minutes.",
        ];
        let ready = cx.listener(|this, _, window, cx| this.go_back(window, cx));
        column()
            .child(heading("Prepare a Raspberry Pi", text, cx))
            .child(numbered(steps, cx))
            .child(Button::new("ready", "Continue").primary().large().wide().on_click(ready))
            .child(
                div().flex().child(Link::new("imager", "Download Raspberry Pi Imager", |_, _, cx| cx.open_url(IMAGER))),
            )
    }

    pub(super) fn making(&self, making: &Making, cx: &mut Context<Self>) -> Div {
        let style = cx.style();
        let now = Part::of(&making.stage);
        let share = match making.stage {
            Stage::Getting(done) | Stage::Sending(done) => Some(done),
            Stage::Greeting | Stage::Doing(_) => None,
        };
        let there = making.there.as_deref();
        let parts = [
            Some((Part::Get, "Download the hub".into())),
            there.map(|there| (Part::Bring, format!("Copy it to {}", hub_setup::host(there)))),
            Some((Part::Start, "Start the hub and its database".into())),
        ];
        let parts = parts.into_iter().flatten().enumerate().map(|(turn, (part, words))| {
            let size = px(20.);
            let front = if part < now {
                Icon::Check.size(size).text_color(style.colors.accent_text).into_any_element()
            } else if part > now {
                let dot = div().size(px(6.)).rounded_full().bg(style.colors.divider);
                div().flex().items_center().justify_center().size(size).child(dot).into_any_element()
            } else if let Some(share) = share {
                share_ring(share, size, style.colors.accent_text).into_any_element()
            } else {
                progress_ring(("part", turn), size, cx).into_any_element()
            };
            div()
                .flex()
                .items_center()
                .gap(px(12.))
                .h(high(24.))
                .text_body(&style)
                .when(part > now, |this| this.text_color(style.colors.text_secondary))
                .child(front)
                .child(div().flex_1().min_w_0().truncate().child(words))
                .appears(("part", turn))
        });
        let words: SharedString = match &making.stage {
            Stage::Doing(words) => format!("{words}.").into(),
            _ if there.is_some() => "You can keep using your computer in the meantime.".into(),
            _ => "This takes a few minutes the first time.".into(),
        };
        column()
            .child(heading("Installing your hub", words, cx))
            .child(div().flex().flex_col().gap(px(10.)).children(parts))
    }

    /// The hub on this very computer is installed, but nobody started it.
    pub(super) fn sleeper(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let notice = self.hub_sleeps.then(|| {
            Notice::new(Tone::Info, "The hub on this computer isn't running")
                .child(div().pt(px(8.)).flex().child(self.wake_button(cx)))
        });
        smooth("sleeper").in_gap(GAP).children(notice)
    }

    /// The same for somebody who knows a hub.
    pub(super) fn asleep(&self, cx: &mut Context<Self>) -> Div {
        // That it does not answer is no news here, unlike why it could not be started.
        let is_news = self.trouble.as_ref().is_some_and(|trouble| trouble.reason.is_some());
        column()
            .child(heading("Your hub isn't running", "It's installed on this computer. Start it to continue.", cx))
            .children(is_news.then(|| self.notice(cx)))
            .child(self.failure(cx))
            .child(div().pt(px(4.)).child(self.wake_button(cx).primary().large().wide()))
    }

    fn wake_button(&self, cx: &Context<Self>) -> Button {
        let wake = cx.listener(|this, _, _, cx| {
            this.wakes = Some(Instant::now());
            if let Err(error) = hub_setup::wake() {
                tracing::warn!(%error, "the hub on this computer could not be started");
                this.wakes = None;
                this.stumble("Couldn't start the hub.", Some(sentence(&error.to_string())), cx);
            }
            cx.notify();
        });
        Button::new("wake", "Start hub").icon(Icon::Power).busy(self.wakes.is_some()).on_click(wake)
    }
}

pub(super) fn numbered<const N: usize>(steps: [&'static str; N], cx: &Context<Welcome>) -> Div {
    let style = cx.style();
    div().flex().flex_col().gap(px(14.)).children(steps.into_iter().enumerate().map(|(turn, words)| {
        let number = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(28.))
            .rounded_full()
            .bg(style.colors.subtle_hover)
            .text_strong(&style)
            .child((turn + 1).to_string());
        div()
            .flex()
            .gap(px(12.))
            .text_body(&style)
            .child(number)
            .child(div().flex_1().min_w_0().pt(px(4.)).child(words))
            .appears(("step", turn))
    }))
}

pub(super) async fn meet_new(
    link: HubLink,
) -> Result<(Hub, Option<(HubLink, hub_client::protocol::LinkDetails)>), Error> {
    let hub = Hub::from_link(&link).await?;
    let details = hub.inspect(&link).await?;
    Ok((hub, Some((link, details))))
}

pub(super) fn sentence(words: &str) -> String {
    let words = capital(words.trim());
    if words.ends_with(['.', '!', '?']) { words.to_string() } else { format!("{words}.") }
}
