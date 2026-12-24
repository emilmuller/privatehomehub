//! How the app starts on this computer, and how whoever is signed in gets into it.

use gpui_kit::prelude::*;
use gpui_kit::{Context, Entity, Focusable, SharedString, Window, div, px};
use hub_app::{Account, Loaded, Section, failure, online};
use hub_client::protocol::{Role, StartByItself};
use hub_ui::{ActiveStyle, Button, Card, Choice, Icon, Notice, Picked, Segmented, Tone, on_off, page, row, smooth};

use crate::{
    code::ChooseCode,
    drives,
    remember::{self, LocksAfter, WayIn},
    start_by_itself,
};

pub const START_AND_LOCK: Section =
    Section::new("start-and-lock", "Startup and lock", Icon::Lock, |_, cx| cx.new(StartAndLock::new).into()).setting();

struct StartAndLock {
    /// Whether the app starts with the computer. Nothing if it cannot do that here.
    starts: Option<bool>,
    /// Whether the hub does, which matters if it is on the same computer. Only its owner can ask.
    hub_starts: Loaded<Option<StartByItself>>,
    trouble: Option<SharedString>,
    /// How the user gets in on this computer.
    way_in: WayIn,
    locks_after: LocksAfter,
    /// Asks for a new code.
    choose: Option<Entity<ChooseCode>>,
}

const SYSTEM: &str = if cfg!(windows) { "Windows" } else { "the computer" };

impl StartAndLock {
    fn new(cx: &mut Context<Self>) -> Self {
        let Account { session, me } = cx.global::<Account>().clone();
        if me.role == Role::Owner && session.hub().is_here() {
            Loaded::follow(
                cx,
                &["start-by-itself"],
                |this: &mut Self| &mut this.hub_starts,
                |session| async move { session.starts_by_itself().await },
            );
        }
        let known = remember::known(&session);
        Self {
            starts: start_by_itself::is_possible().then(start_by_itself::is_on),
            hub_starts: Loaded::Loading,
            trouble: None,
            way_in: known.as_ref().map(|known| known.way_in).unwrap_or_default(),
            locks_after: known.map(|known| known.locks_after).unwrap_or_default(),
            choose: None,
        }
    }

    fn start(&mut self, on: bool, cx: &mut Context<Self>) {
        self.trouble = None;
        match start_by_itself::set(on) {
            Ok(()) => self.starts = Some(on),
            Err(error) => {
                tracing::warn!(%error, "the app cannot start by itself");
                self.trouble = Some(format!("Couldn't change this. Check the startup settings of {SYSTEM}.").into());
            }
        }
        cx.notify();
    }

    fn start_hub(&mut self, cx: &mut Context<Self>) {
        self.trouble = None;
        let session = Account::session(cx);
        let call = online(cx, async move { session.start_by_itself(true).await });
        cx.spawn(async move |this, cx| {
            let answer = call.await;
            this.update(cx, |this, cx| {
                this.trouble = answer.err().map(|error| failure(&error, cx));
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    fn starting(&self, on: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let turn = cx.listener(|this, on: &bool, _, cx| this.start(*on, cx));
        let pick =
            on_off("starts", format!("Start with {SYSTEM}"), on, cx, move |on, window, cx| turn(&on, window, cx));
        let place = if cfg!(windows) { "It runs in the system tray" } else { "It runs in the Dock" };
        let line = row(
            Icon::Power.size(px(24.)).text_color(cx.style().colors.text_secondary),
            format!("Start with {SYSTEM}"),
            format!("Get notifications without opening the app. {place}."),
            vec![pick.into_any_element()],
            true,
            cx,
        );
        // Without its hub the app can wait as long as it likes.
        let is_alone = on && self.hub_starts.ready().copied().flatten().is_some_and(|hub| !hub.on);
        let hub = is_alone.then(|| {
            div().px(px(16.)).pb(px(16.)).child(
                Notice::new(Tone::Info, "Your hub is on this computer")
                    .text(format!(
                        "It doesn't start with {SYSTEM} yet, so you won't get notifications until you start it."
                    ))
                    .child(div().pt(px(10.)).flex().child(Button::new("hub", "Start the hub automatically").on_click(
                        cx.listener(|this, _, _, cx| {
                            this.start_hub(cx);
                        }),
                    ))),
            )
        });
        Card::new().flush().child(line).children(hub)
    }
    fn pick_way_in(&mut self, way_in: WayIn, window: &mut Window, cx: &mut Context<Self>) {
        self.choose = None;
        self.way_in = way_in;
        let session = Account::session(cx);
        if way_in == WayIn::Code && !session.has_code() {
            return self.choose_code(window, cx);
        }
        remember::set_way_in(&session, way_in, cx).detach();
        drives::settle(&session, cx);
        cx.notify();
    }

    /// Nothing changes before there is a code.
    fn choose_code(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let choose = cx.new(|cx| ChooseCode::new(Account::session(cx), window, cx));
        cx.subscribe_in(&choose, window, |this, _, _, window, cx| this.pick_way_in(WayIn::Code, window, cx)).detach();
        choose.focus_handle(cx).focus(window, cx);
        self.choose = Some(choose);
        cx.notify();
    }

    /// How the user comes in on this very computer.
    fn way_in(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let color = cx.style().colors.text_secondary;
        let front = |icon: Icon| icon.size(px(24.)).text_color(color);
        let pick = cx.listener(|this, index: &usize, window, cx| this.pick_way_in(WayIn::ALL[*index], window, cx));
        let ways = Segmented::new("way-in", WayIn::NAMES, self.way_in.position(), move |index, window, cx| {
            pick(&index, window, cx);
        });
        let ways = vec![ways.into_any_element()];
        let choose = self.choose.clone().map(|choose| div().pl(px(56.)).pr(px(16.)).pb(px(8.)).child(choose));
        let choose = smooth("choose").children(choose);
        let words = self.way_in.words();
        let card = Card::new().flush().child(row(front(Icon::Lock), "Sign-in on this computer", words, ways, true, cx));
        if self.way_in != WayIn::Code || !Account::session(cx).has_code() {
            return card.child(choose);
        }
        let new = if self.choose.is_some() {
            Button::new("no-new-code", "Cancel").on_click(cx.listener(|this, _, _, cx| {
                this.choose = None;
                cx.notify();
            }))
        } else {
            Button::new("new-code", "Change PIN")
                .on_click(cx.listener(|this, _, window, cx| this.choose_code(window, cx)))
        };
        let new = vec![new.into_any_element()];
        let pick = cx.listener(|this, index: &usize, _, cx| {
            this.locks_after = LocksAfter::ALL[*index];
            remember::set_locks_after(&Account::session(cx), this.locks_after);
            cx.notify();
        });
        let times = LocksAfter::ALL.map(|time| Picked::from(time.name())).into();
        let now = LocksAfter::ALL.iter().position(|time| *time == self.locks_after);
        let times = Choice::new("locks-after", times, now)
            .width(px(200.))
            .on_pick(move |index, window, cx| pick(&index, window, cx));
        let locks = "When the app is idle. Never during a video or call.";
        card.child(row(
            front(Icon::Key),
            "PIN",
            "After five wrong attempts, you'll need your password.",
            new,
            false,
            cx,
        ))
        .child(choose)
        .child(row(front(Icon::Clock), "Auto-lock", locks, vec![times.into_any_element()], false, cx))
    }
}

impl Render for StartAndLock {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(
                smooth("trouble")
                    .in_gap(px(16.))
                    .children(self.trouble.clone().map(|words| Notice::new(Tone::Critical, words))),
            )
            .child(self.way_in(cx))
            .children(self.starts.map(|on| self.starting(on, cx)));
        page("start-and-lock", "Startup and lock", "How the app starts and how you sign in on this computer.", body, cx)
    }
}
