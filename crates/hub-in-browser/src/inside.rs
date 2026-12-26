//! What somebody sees who is signed in: Home, with everything else in windows above it.

use std::{pin::pin, time::Duration};

use futures::StreamExt;
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, Global, SharedString, Subscription, Task, WeakEntity, Window, div, px};
use hub_app::{Account, begin_to_use, follow_window, frame};
use hub_client::Session;
use hub_pages_ui::{behind::framed, home::Home, leads::start_sections, look};
use hub_tasks::{Instant, sleep, timeout};
use hub_ui::{Backdrop, Button, Notice, Tone, progress_ring, smooth};
use hub_words::playback_time;

use crate::{back, device::Page, idle::Idle};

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
    backdrop: Entity<Backdrop>,
    /// There as soon as the hub has said who this is.
    home: Option<Entity<Home>>,
    trouble: Option<SharedString>,
    is_leaving: bool,
    /// Until this browser is signed out, if nobody does anything.
    soon: Option<Duration>,
    _follows: [Task<()>; 2],
    _is_used: Subscription,
}

/// The one there is, for whatever wants to end it.
struct Now(WeakEntity<Inside>);

impl Global for Now {}

/// Signs this browser out, and forgets everything.
pub fn sign_out(cx: &mut App) {
    let inside = cx.global::<Now>().0.clone();
    _ = inside.update(cx, |inside, cx| inside.sign_out(cx));
}

impl Inside {
    pub fn new(session: Session, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.set_global(Now(cx.weak_entity()));
        cx.set_global(Page(window.window_handle()));
        back::watch(window.window_handle(), cx);
        let backdrop = cx.new(|cx| Backdrop::new(window, cx));
        if !look::is_scene_on_home(cx) {
            backdrop.update(cx, |backdrop, cx| backdrop.wait_for_photo(window, cx));
        }
        Self {
            _follows: [Self::follow(&session, window, cx), Self::watch(session.clone(), cx)],
            _is_used: follow_window(window, cx),
            session,
            backdrop,
            home: None,
            trouble: None,
            is_leaving: false,
            soon: None,
        }
    }

    /// Asks the hub who this is, now and whenever that changes. Home begins with the first answer.
    fn follow(session: &Session, window: &Window, cx: &mut Context<Self>) -> Task<()> {
        let news = session.news();
        cx.spawn_in(window, async move |this, cx| {
            let mut answers = pin!(news.follow(&["accounts"], |session| async move { session.me().await }));
            while let Some(answer) = answers.next().await {
                let shown = this.update_in(cx, |this, window, cx| {
                    this.trouble = None;
                    match answer {
                        Ok(me) if this.home.is_none() => {
                            Account { session: this.session.clone(), me }.enter(cx);
                            this.come_in(window, cx);
                        }
                        // From here on, everybody hears from the account itself.
                        Ok(_) => {}
                        Err(error) if error.is_signed_out() => start_again(),
                        Err(error) => this.trouble = Some(error.explain().into()),
                    }
                    cx.notify();
                    this.home.is_none()
                });
                if !shown.unwrap_or_default() {
                    return;
                }
            }
        })
    }

    fn come_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        begin_to_use(cx);
        start_sections(cx);
        self.backdrop.update(cx, |backdrop, cx| backdrop.come_down(cx));
        let backdrop = self.backdrop.clone();
        self.home = Some(cx.new(|cx| Home::new(backdrop, window, cx)));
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
        let soon = self.soon.map(|soon| {
            let left = playback_time(soon.as_secs_f32());
            // Whatever somebody does counts, see `Idle`.
            let stay = div().flex().mt(px(6.)).child(Button::new("stay", "Stay signed in").on_click(|_, _, _| {}));
            Notice::new(Tone::Caution, format!("You'll be signed out in {left} due to inactivity.")).child(stay)
        });
        let trouble = self.trouble.clone().map(|words| Notice::new(Tone::Critical, words));
        let notices = smooth("notices").children(soon).children(trouble);
        let notices = div().w_full().max_w(px(560.)).px(px(16.)).pt(px(48.)).child(notices);
        let notices = div().absolute().top_0().left_0().right_0().flex().justify_center().child(notices);
        let whole = div().relative().size_full();
        match &self.home {
            None => {
                let waits = div().size_full().flex().items_center().justify_center();
                frame(whole.child(waits.child(progress_ring("loading", px(28.), cx))).child(notices), window, cx)
            }
            Some(home) => {
                let is_on_picture = home.read(cx).is_on_picture(cx);
                let home = div().absolute().inset_0().child(home.clone());
                framed(is_on_picture, whole.child(self.backdrop.clone()).child(home).child(notices), window, cx)
            }
        }
    }
}
