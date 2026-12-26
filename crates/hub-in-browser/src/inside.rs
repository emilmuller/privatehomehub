//! What somebody sees who is signed in.

use std::{pin::pin, time::Duration};

use futures::StreamExt;
use gpui_kit::prelude::*;
use gpui_kit::{Context, SharedString, Subscription, Task, Window, div, px};
use hub_app::{Account, follow_window, frame};
use hub_client::{
    Error, Session,
    protocol::{Device, Me},
};
use hub_tasks::{Instant, sleep, timeout};
use hub_ui::{ActiveStyle, Avatar, Button, Card, Icon, Notice, Tone, progress_ring, row, section, smooth};
use hub_words::playback_time;

use crate::{
    back,
    desk::{self, SECTIONS},
    idle::Idle,
};

/// If nobody does anything for this long, somebody else may sit there soon.
const LEAVES_AFTER: Duration = Duration::from_secs(15 * 60);
/// Says so this long before that.
const WARNS: Duration = Duration::from_secs(60);
/// The hub signs out browsers that say nothing for ten minutes.
const STILL_HERE: Duration = Duration::from_secs(3 * 60);
const LOOKS: Duration = Duration::from_secs(1);
/// How long the hub gets to hear that this browser is signed out. If it does not, it ends that itself soon.
const GOODBYE: Duration = Duration::from_secs(3);

pub struct Inside {
    session: Session,
    shows: Option<Known>,
    trouble: Option<SharedString>,
    is_leaving: bool,
    /// Until this browser is signed out, if nobody does anything.
    soon: Option<Duration>,
    _follows: [Task<()>; 2],
    _is_used: Subscription,
}

/// What the hub has said.
struct Known {
    me: Me,
    devices: Vec<Device>,
}

impl Known {
    async fn load(session: Session) -> Result<Self, Error> {
        let (me, devices) = futures::try_join!(session.me(), session.devices())?;
        Ok(Self { me, devices })
    }
}

impl Inside {
    pub fn new(session: Session, window: &mut Window, cx: &mut Context<Self>) -> Self {
        back::watch(window.window_handle(), cx);
        Self {
            _follows: [Self::follow(&session, cx), Self::watch(session.clone(), cx)],
            _is_used: follow_window(window, cx),
            session,
            shows: None,
            trouble: None,
            is_leaving: false,
            soon: None,
        }
    }

    /// Shows what the hub knows now, and whenever that changes.
    fn follow(session: &Session, cx: &mut Context<Self>) -> Task<()> {
        let news = session.news();
        cx.spawn(async move |this, cx| {
            let mut answers = pin!(news.follow(&["accounts", "devices"], Known::load));
            while let Some(answer) = answers.next().await {
                let shown = this.update(cx, |this, cx| {
                    match answer {
                        Ok(known) => {
                            if this.shows.is_none() {
                                Account { session: this.session.clone(), me: known.me.clone() }.enter(cx);
                                desk::come_in(cx);
                            }
                            (this.shows, this.trouble) = (Some(known), None);
                        }
                        Err(error) if error.is_signed_out() => start_again(),
                        Err(error) => this.trouble = Some(error.explain().into()),
                    }
                    cx.notify();
                });
                if shown.is_err() {
                    return;
                }
            }
        })
    }

    /// Says to the hub that this page is still open, and signs out when nobody uses it any more.
    fn watch(session: Session, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            let (idle, mut said) = (Idle::watch(), Instant::now());
            loop {
                sleep(LOOKS).await;
                if said.elapsed() > STILL_HERE {
                    said = Instant::now();
                    if session.me().await.is_err_and(|error| error.is_signed_out()) {
                        return start_again();
                    }
                }
                let left = LEAVES_AFTER.saturating_sub(idle.time());
                let soon = (left < WARNS).then_some(left);
                let told = this.update(cx, |this, cx| {
                    if this.soon != soon {
                        this.soon = soon;
                        cx.notify();
                    }
                    if left.is_zero() && !this.is_leaving {
                        this.sign_out(cx);
                    }
                });
                if told.is_err() {
                    return;
                }
            }
        })
    }

    fn sign_out(&mut self, cx: &mut Context<Self>) {
        self.is_leaving = true;
        let session = self.session.clone();
        cx.spawn(async move |_, _| {
            _ = timeout(GOODBYE, session.sign_out()).await;
            start_again();
        })
        .detach();
        cx.notify();
    }
}

/// Loads the page anew, which leaves nothing in its memory.
pub fn start_again() {
    if let Some(window) = web_sys::window() {
        _ = window.location().reload();
    }
}

impl Render for Inside {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let sign_out = Button::new("sign-out", "Sign out")
            .busy(self.is_leaving)
            .on_click(cx.listener(|this, _, _, cx| this.sign_out(cx)));
        let soon = self.soon.map(|soon| {
            let left = playback_time(soon.as_secs_f32());
            // Whatever somebody does counts, see `Idle`.
            let stay = div().flex().mt(px(6.)).child(Button::new("stay", "Stay signed in").on_click(|_, _, _| {}));
            Notice::new(Tone::Caution, format!("You'll be signed out in {left} due to inactivity.")).child(stay)
        });
        let trouble = self.trouble.clone().map(|words| Notice::new(Tone::Critical, words));
        let known = match &self.shows {
            None => div().flex().justify_center().child(progress_ring("loading", px(28.), cx)),
            Some(Known { me, devices }) => {
                let face = Avatar::new(me.person.name.clone()).of(me.person.id).size(px(40.));
                let me =
                    row(face, me.person.name.clone(), me.hub.name.clone(), vec![sign_out.into_any_element()], true, cx);
                let color = cx.style().colors.text_secondary;
                let devices = devices.iter().enumerate().map(|(at, device)| {
                    let icon = if device.platform == "browser" { Icon::Globe } else { Icon::Devices };
                    let words = if device.current { "This browser" } else { "Signed in" };
                    row(icon.size(px(24.)).text_color(color), device.name.clone(), words, vec![], at == 0, cx)
                });
                let pages = SECTIONS.iter().enumerate().map(|(at, section)| {
                    let open = Button::new(section.id, "Open").on_click(move |_, _, cx| desk::open(section, cx));
                    let (icon, open) = (section.icon.size(px(24.)), vec![open.into_any_element()]);
                    row(icon, section.name, section.about, open, at == 0, cx)
                });
                div()
                    .flex()
                    .flex_col()
                    .gap(px(16.))
                    .child(Card::new().flush().child(me))
                    .child(Card::new().flush().children(pages.collect::<Vec<_>>()))
                    .child(
                        section("Your devices", "Where you're signed in.", cx)
                            .child(Card::new().flush().children(devices.collect::<Vec<_>>())),
                    )
            }
        };
        let column = div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .w_full()
            .max_w(px(560.))
            .child(smooth("notices").children(soon).children(trouble))
            .child(known);
        let page = div().size_full().flex().justify_center().px(px(16.)).pt(px(48.)).child(column);
        frame(page, window, cx)
    }
}
