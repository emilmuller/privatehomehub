//! How whoever is signed in gets into the app on this computer, and when it locks.

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, Focusable, SharedString, Window, div, px};
use hub_app::{Account, failure, passkeys};
use hub_pages_ui::confirm_first;
use hub_ui::{ActiveStyle, Button, Card, Choice, Icon, Notice, Picked, Tone, row, row_icon, smooth};

use crate::{
    code::ChooseCode,
    drives,
    remember::{self, LocksAfter, WayIn, about_way_in, choose_way_in},
};

pub(super) struct Here {
    /// How the user gets in on this computer.
    way_in: WayIn,
    locks_after: LocksAfter,
    /// Asks for a new code.
    choose: Option<Entity<ChooseCode>>,
    /// The system asks for a new passkey.
    is_asked: bool,
    trouble: Option<SharedString>,
}

const WRONG_PIN: &str = "After five wrong attempts, you'll need your password.";

impl Here {
    pub(super) fn new(cx: &mut Context<Self>) -> Self {
        let known = remember::known(&Account::session(cx));
        Self {
            way_in: known.as_ref().map(|known| known.way_in).unwrap_or_default(),
            locks_after: known.map(|known| known.locks_after).unwrap_or_default(),
            choose: None,
            is_asked: false,
            trouble: None,
        }
    }

    fn pick_way_in(&mut self, way_in: WayIn, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_asked {
            return;
        }
        self.choose = None;
        self.trouble = None;
        let session = Account::session(cx);
        if way_in == WayIn::Passkey && !way_in.is_ready(&session) {
            let this = cx.weak_entity();
            let create = move |window: &mut Window, cx: &mut App| {
                let _ = this.update(cx, |this, cx| this.create_passkey(window, cx));
            };
            return confirm_first("create a passkey", create, window, cx);
        }
        self.way_in = way_in;
        if way_in == WayIn::Code && !session.has_code() {
            return self.choose_code(window, cx);
        }
        self.use_way_in(cx);
    }

    fn use_way_in(&mut self, cx: &mut Context<Self>) {
        let (session, way_in) = (Account::session(cx), self.way_in);
        remember::set_way_in(&session, way_in, cx).detach();
        drives::settle(&session, cx);
        cx.notify();
    }

    /// Nothing changes before there is a passkey.
    fn create_passkey(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_asked {
            return;
        }
        self.is_asked = true;
        let before = std::mem::replace(&mut self.way_in, WayIn::Passkey);
        let call = passkeys::have_one(&Account::session(cx), window, cx);
        cx.spawn(async move |this, cx| {
            let answer = call.await;
            this.update(cx, |this, cx| {
                this.is_asked = false;
                match answer {
                    Ok(()) => this.use_way_in(cx),
                    Err(error) => {
                        this.way_in = before;
                        this.trouble = (!passkeys::is_cancelled(&error)).then(|| failure(&error, cx));
                    }
                }
                cx.notify();
            })
        })
        .detach();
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
        let front = |icon: Icon| row_icon(icon, cx).text_color(color);
        let pick = cx.listener(|this, way_in: &WayIn, window, cx| this.pick_way_in(*way_in, window, cx));
        let ways = choose_way_in(self.way_in, move |way_in, window, cx| pick(&way_in, window, cx));
        let ways = vec![ways.into_any_element()];
        let choose = self.choose.clone().map(|choose| div().pl(px(56.)).pr(px(16.)).pb(px(8.)).child(choose));
        let choose = smooth("choose").children(choose);
        let words = about_way_in(self.way_in);
        let card = Card::new().flush().child(row(front(Icon::Lock), "Sign-in on this computer", words, ways, true, cx));
        if self.is_asked || !self.way_in.locks() || !self.way_in.is_ready(&Account::session(cx)) {
            return card.child(choose);
        }
        let (name, about, change) = if self.way_in == WayIn::Passkey {
            ("Passkey", "If it doesn't work, you can use your password.", None)
        } else if self.choose.is_some() {
            let cancel = Button::cancel("no-new-code").on_click(cx.listener(|this, _, _, cx| {
                this.choose = None;
                cx.notify();
            }));
            ("PIN", WRONG_PIN, Some(cancel))
        } else {
            let change = Button::new("new-code", "Change PIN")
                .on_click(cx.listener(|this, _, window, cx| this.choose_code(window, cx)));
            ("PIN", WRONG_PIN, Some(change))
        };
        let change = change.into_iter().map(IntoElement::into_any_element).collect();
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
        let locks = if cfg!(windows) {
            "When the app is idle or Windows locks. Never during a video or call."
        } else {
            "When the app is idle. Never during a video or call."
        };
        card.child(row(front(Icon::Key), name, about, change, false, cx)).child(choose).child(row(
            front(Icon::Clock),
            "Auto-lock",
            locks,
            vec![times.into_any_element()],
            false,
            cx,
        ))
    }
}

impl Render for Here {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(
                smooth("trouble")
                    .in_gap(px(10.))
                    .children(self.trouble.clone().map(|words| Notice::new(Tone::Critical, words))),
            )
            .child(self.way_in(cx))
    }
}
