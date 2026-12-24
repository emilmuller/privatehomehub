//! Setting up the hub of a home: on this computer, or on a small one that is always on. Nobody has to open a terminal for
//! it.

use std::{path::PathBuf, sync::OnceLock};

use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, SharedString, Task, Window, div, px};
use hub_app::{online, words::capital};
use hub_client::{Error, Hub, protocol::HubLink};
use hub_setup::{Computer, Done, Place, Stage};
use hub_ui::{
    ActiveStyle, Button, Door, Icon, Link, Notice, StyledText, Tone, motion::Rise, progress_ring, share_ring, smooth,
    switch,
};
use tokio::sync::mpsc::unbounded_channel;

use super::{
    Ask, Step, Trouble, Welcome,
    view::{GAP, column, heading},
};

/// The folder that the app was installed from, if it has the programs of the hub as well, such as a memory stick.
pub static PACKAGES: OnceLock<PathBuf> = OnceLock::new();

/// A hub that is being put in place.
pub struct Making {
    /// The other computer, or this one.
    there: Option<String>,
    stage: Stage,
    /// Hears how it goes, for as long as somebody looks.
    _work: Task<()>,
}

/// What there is to do, in this order.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Part {
    Greet,
    Get,
    Bring,
    Start,
}

impl Part {
    fn of(stage: &Stage) -> Self {
        match stage {
            Stage::Greeting => Self::Greet,
            Stage::Getting(_) => Self::Get,
            Stage::Sending(_) => Self::Bring,
            Stage::Doing(_) => Self::Start,
        }
    }
}

/// What the switch starts with: a computer that somebody works at does nothing by itself until they want it.
pub const STARTS_BY_ITSELF: bool = false;

impl Welcome {
    /// Whether the app can make a home at all.
    pub(super) fn can_make_hub() -> bool {
        hub_setup::has_hub_for_here()
    }

    pub(super) fn make_hub(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // There is nothing to choose for whoever builds the app: only the hub next to it.
        let step = if hub_setup::has_hub_for_others() { Step::Where } else { Step::Here };
        self.go_to(step, window, cx);
    }

    fn make_hub_there(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.go_to(Step::There, window, cx);
        let look = online(cx, hub_setup::likely_computer());
        cx.spawn_in(window, async move |this, cx| {
            let Some(address) = look.await else { return };
            let _ = this.update_in(cx, |this, window, cx| {
                if matches!(this.step, Step::There) && this.form.is_empty(Ask::Computer, cx) {
                    this.form.set(Ask::Computer, address, window, cx);
                    if this.form.is_focused(Ask::Computer, window, cx) {
                        this.form.focus(Ask::Login, window, cx);
                    }
                    this.found_computer = true;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn submit_there(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let [address, user] = [Ask::Computer, Ask::Login].map(|ask| self.form.text(ask, cx).trim().to_owned());
        let password = self.form.text(Ask::Password, cx).to_string();
        if address.is_empty() {
            let words = "Type what the small computer is called on your network, or its address.";
            return self.complain(Ask::Computer, words, window, cx);
        }
        if user.is_empty() {
            return self.complain(Ask::Login, "Type the user name that you chose for it.", window, cx);
        }
        if password.is_empty() {
            return self.complain(Ask::Password, "Type the password that you chose for it.", window, cx);
        }
        self.form.set(Ask::Password, "", window, cx);
        self.make(Some(address.clone()), Place::There(Computer { address, user, password }), true, window, cx);
    }

    pub(super) fn submit_here(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.make(None, Place::Here, self.starts_by_itself, window, cx);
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
        let stage = if there.is_some() { Stage::Greeting } else { Stage::Getting(0.) };
        let work = cx.spawn_in(window, async move |this, cx| {
            while let Some(stage) = said.recv().await {
                let shown = this.update(cx, |this, cx| {
                    if let Step::Making(making) = &mut this.step {
                        making.stage = stage;
                        cx.notify();
                    }
                });
                if shown.is_err() {
                    return;
                }
            }
            let made = made.await;
            // Going on ends this very task, so that must not happen from inside it.
            let _ = this.update_in(cx, |_, window, cx| {
                cx.defer_in(window, |this, window, cx| this.made(made, window, cx));
            });
        });
        self.go_to(Step::Making(Making { there, stage, _work: work }), window, cx);
        // There is no way back until it is done.
        self.busy = true;
    }

    fn made(&mut self, made: hub_setup::Result<Done>, window: &mut Window, cx: &mut Context<Self>) {
        let Step::Making(Making { there, .. }) = &self.step else { return };
        let address = there.clone().unwrap_or_else(|| "localhost".into());
        match made {
            Ok(Done::New(link)) => self.meet(meet_new(link), window, cx),
            Ok(Done::Known) => self.meet(async move { Ok((Hub::find(&host(&address)).await?, None)) }, window, cx),
            Err(error) => {
                self.go_back(window, cx);
                self.cannot_make(&error, window, cx);
            }
        }
    }

    /// Goes on with the hub that runs now.
    fn meet(
        &mut self,
        hub: impl Future<Output = Result<(Hub, Option<(HubLink, hub_client::protocol::LinkDetails)>), Error>>
        + Send
        + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let hub = online(cx, hub);
        cx.spawn_in(window, async move |this, cx| {
            let hub = hub.await;
            this.update_in(cx, |this, window, cx| {
                match hub {
                    // Nobody goes back from here to where it was made.
                    Ok((hub, link)) => {
                        this.step = Step::Looking;
                        this.before.clear();
                        match link {
                            Some((link, details)) => this.open_link(hub, link, details, window, cx),
                            None => this.show_sign_in(hub, window, cx),
                        }
                    }
                    Err(error) => {
                        this.go_back(window, cx);
                        let words = "The hub is there now, but this computer does not reach it. Look whether both are on \
                                     the same network, and try once more.";
                        tracing::warn!(%error, "the new hub does not answer");
                        this.trouble = Some(Trouble { at: None, words: words.into() });
                    }
                }
                cx.notify();
            })
        })
        .detach();
    }

    fn cannot_make(&mut self, error: &hub_setup::Error, window: &mut Window, cx: &mut Context<Self>) {
        use hub_setup::Error::{Hub, NotSuited, Release, Unreachable, WrongPassword};
        tracing::warn!(%error, "the hub could not be set up");
        match error {
            Unreachable => {
                let words = "No computer answers there. Look whether it is on, connected with your network, and lets \
                             people in with SSH.";
                self.complain(Ask::Computer, words, window, cx);
            }
            WrongPassword => self.complain(Ask::Password, "The user name or the password is not right.", window, cx),
            NotSuited(why) | Hub(why) => self.stumble(sentence(why), cx),
            Release(error) => self.stumble(format!("The hub could not be fetched: {error}."), cx),
            error => self.stumble(sentence(&error.to_string()), cx),
        }
    }

    fn stumble(&mut self, words: String, cx: &mut Context<Self>) {
        self.trouble = Some(Trouble { at: None, words: words.into() });
        cx.notify();
    }

    /// Where the hub is to live.
    pub(super) fn places(&self, cx: &mut Context<Self>) -> Div {
        let small = cx.listener(|this, _, window, cx| this.make_hub_there(window, cx));
        let here = cx.listener(|this, _, window, cx| this.go_to(Step::Here, window, cx));
        let text = "The hub is the program that keeps everything of your home. It lives on a computer of yours.";
        let doors = [
            Door::new("small", "On a small computer", "Such as a Raspberry Pi. It is always on, and always there")
                .icon(Icon::Chip)
                .on_click(small),
            Door::new("here", "On this computer", "It is there whenever this computer is on")
                .icon(Icon::Laptop)
                .on_click(here),
        ];
        column()
            .child(heading("Where should your home live?", text, cx))
            .child(self.notice())
            .child(div().flex().flex_col().gap(px(10.)).children(
                doors.into_iter().enumerate().map(|(turn, door)| div().child(door).rise(("place", turn), turn)),
            ))
            .child(
                div()
                    .text_caption(&cx.style())
                    .child("You can move it to another computer later, with everything that is in it."),
            )
    }

    pub(super) fn here(&self, cx: &mut Context<Self>) -> Div {
        let toggle = cx.listener(|this, on: &bool, _, cx| {
            this.starts_by_itself = *on;
            cx.notify();
        });
        let text = "The others at home reach it whenever this computer is on. Nobody else does.";
        column()
            .child(heading("Your home on this computer", text, cx))
            .child(self.notice())
            .child(switch(
                "by-itself",
                "Start the hub whenever this computer starts",
                self.starts_by_itself,
                cx,
                move |on, window, cx| toggle(&on, window, cx),
            ))
            .child(self.go_on("Set it up", cx))
    }

    pub(super) fn there(&self, cx: &mut Context<Self>) -> Div {
        let text = "The app does everything from here. It only has to be allowed to use that computer once.";
        let hint = if self.found_computer {
            "There is a Raspberry Pi on your network. This is it."
        } else {
            "The name that you gave it, such as raspberrypi.local, or its address."
        };
        let prepare = Link::new(
            "prepare",
            "How do I prepare one?",
            cx.listener(|this, _, _, cx| {
                this.shows_help = !this.shows_help;
                cx.notify();
            }),
        );
        column()
            .child(heading("Your small computer", text, cx))
            .child(self.notice())
            .child(self.field(Ask::Computer, "Name or address").icon(Icon::Chip).hint(hint))
            .child(self.field(Ask::Login, "User name on it").icon(Icon::Person))
            .child(self.field(Ask::Password, "Password on it").icon(Icon::Lock).password())
            .child(self.go_on("Set it up", cx))
            .child(div().flex().child(prepare))
            .child(smooth("help").in_gap(GAP).children(self.shows_help.then(|| {
                Notice::new(Tone::Info, "A Raspberry Pi 4 or 5 is ready in ten minutes").child(steps(
                    [
                        "Put its memory card into this computer and open Raspberry Pi Imager, which is free at \
                         raspberrypi.com/software.",
                        "Choose Raspberry Pi OS Lite (64-bit). When it asks, choose a user name and a password, and \
                         switch SSH on.",
                        "Put the card into the Raspberry Pi, connect it with your router and with power, and give it \
                         a few minutes.",
                    ],
                    cx,
                ))
            })))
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
            there.map(|there| (Part::Greet, format!("Say hello to {there}"))),
            Some((Part::Get, "Get the programs".into())),
            there.map(|_| (Part::Bring, "Bring them over".into())),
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
                .h(px(24.))
                .text_body(&style)
                .when(part > now, |this| this.text_color(style.colors.text_secondary))
                .child(front)
                .child(div().flex_1().min_w_0().truncate().child(words))
                .rise(("part", turn), turn)
        });
        let words: SharedString = match &making.stage {
            Stage::Doing(words) => format!("{words}.").into(),
            _ if there.is_some() => "You can leave this open and do something else.".into(),
            _ => "This takes a few minutes the first time.".into(),
        };
        let asks_first = cfg!(windows) && there.is_none();
        column()
            .child(heading("Making your home", words, cx))
            .child(div().flex().flex_col().gap(px(10.)).children(parts))
            .when(asks_first, |this| {
                this.child(div().text_caption(&style).child(
                    "Windows may ask whether the hub may use your network. Allow it, or the others at home do not find \
                     it.",
                ))
            })
    }

    /// The hub on this very computer is installed, but nobody started it.
    pub(super) fn sleeper(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let notice = self.hub_sleeps.then(|| {
            Notice::new(Tone::Info, "The hub on this computer is not running").child(div().pt(px(8.)).flex().child(
                Button::new("wake", "Start it").icon(Icon::Power).busy(self.wakes).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.wakes = true;
                        if let Err(error) = hub_setup::wake() {
                            tracing::warn!(%error, "the hub on this computer could not be started");
                            this.stumble(format!("The hub could not be started: {error}."), cx);
                        }
                        cx.notify();
                    },
                )),
            ))
        });
        smooth("sleeper").in_gap(GAP).children(notice)
    }
}

fn steps<const N: usize>(steps: [&'static str; N], cx: &Context<Welcome>) -> Div {
    let style = cx.style();
    let secondary = style.colors.text_secondary;
    div().flex().flex_col().gap(px(8.)).pt(px(8.)).children(steps.into_iter().enumerate().map(move |(turn, words)| {
        div()
            .flex()
            .gap(px(10.))
            .text_body(&style)
            .text_color(secondary)
            .child(div().flex_none().w(px(14.)).child(format!("{}.", turn + 1)))
            .child(div().flex_1().min_w_0().child(words))
    }))
}

async fn meet_new(link: HubLink) -> Result<(Hub, Option<(HubLink, hub_client::protocol::LinkDetails)>), Error> {
    let hub = Hub::from_link(&link).await?;
    let details = hub.inspect(&link).await?;
    Ok((hub, Some((link, details))))
}

/// The address of a computer without the port that lets people in to it, because the hub has another one.
fn host(address: &str) -> String {
    match address.rsplit_once(':') {
        Some((host, port)) if !host.contains(':') && port.parse::<u16>().is_ok() => host.into(),
        _ => address.into(),
    }
}

fn sentence(words: &str) -> String {
    let words = capital(words.trim());
    if words.ends_with(['.', '!', '?']) { words.to_string() } else { format!("{words}.") }
}
