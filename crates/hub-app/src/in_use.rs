//! Whether somebody uses the app, for what happens when nobody does.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::{Duration, SystemTime},
};

use gpui_kit::{
    App, DispatchPhase, Global, IntoElement, MouseDownEvent, MouseMoveEvent, ScrollEvent, Styled, Window, canvas,
};
use keepawake::KeepAwake;

use crate::is_screen_locked;

/// Times are those of the clock on the wall, because the others stand still on some systems while the computer sleeps.
struct Use {
    last: Cell<SystemTime>,
    /// The longest time without anybody since somebody asked for it.
    pause: Cell<Duration>,
    /// What goes on without anybody touching anything.
    going: RefCell<Vec<Going>>,
    /// One for all of them, because the system only knows one for the whole app.
    awake: RefCell<Option<KeepAwake>>,
}

#[derive(Clone, Copy, PartialEq)]
struct Going {
    why: &'static str,
    /// Whether it needs the screen.
    screen: bool,
    /// Whether somebody is there for it, so that the app does not lock.
    is_use: bool,
}

struct InUse(Rc<Use>);

impl Global for InUse {}

impl Use {
    fn now(&self) {
        let pause = self.last.replace(SystemTime::now()).elapsed().unwrap_or_default();
        self.pause.set(self.pause.get().max(pause));
    }

    fn stay_awake(&self) {
        let mut awake = self.awake.borrow_mut();
        *awake = None;
        let going = self.going.borrow();
        let screen = going.iter().any(|one| one.screen);
        let Some(Going { why, .. }) = going.iter().rfind(|one| one.screen == screen) else { return };
        let built = keepawake::Builder::default()
            .display(screen)
            .idle(true)
            .reason(*why)
            .app_name("Home Hub")
            .app_reverse_domain("com.privatehomehub.desktop")
            .create();
        *awake = built.inspect_err(|error| tracing::warn!(%error, "the computer may go to sleep meanwhile")).ok();
    }
}

pub(crate) fn init(cx: &mut App) {
    cx.set_global(InUse(Rc::new(Use {
        last: Cell::new(SystemTime::now()),
        pause: Cell::default(),
        going: RefCell::default(),
        awake: RefCell::default(),
    })));
    cx.intercept_keystrokes(|_, _, cx| cx.global::<InUse>().0.now()).detach();
}

/// The longest time that nobody used the app since the last time this was asked.
pub fn longest_pause(cx: &App) -> Duration {
    let used = &cx.global::<InUse>().0;
    if used.going.borrow().iter().any(|one| one.is_use) {
        used.now();
        used.pause.take();
        return Duration::ZERO;
    }
    used.pause.take().max(used.last.get().elapsed().unwrap_or_default())
}

/// Whether somebody is likely to look at the window in front, and not only left it open.
pub fn is_somebody_here(cx: &App) -> bool {
    const AWAY: Duration = Duration::from_secs(3 * 60);
    let used = &cx.global::<InUse>().0;
    let is_used = || used.last.get().elapsed().is_ok_and(|pause| pause < AWAY);
    !is_screen_locked() && (used.going.borrow().iter().any(|one| one.is_use) || is_used())
}

/// Somebody has only just come.
pub fn begin_to_use(cx: &App) {
    let used = &cx.global::<InUse>().0;
    used.now();
    used.pause.take();
}

/// Notices the pointer in a window. A key is noticed in any case.
pub(crate) fn notice_use() -> impl IntoElement {
    fn noticed<E>(_: &E, phase: DispatchPhase, _: &mut Window, cx: &mut App) {
        if phase == DispatchPhase::Capture {
            cx.global::<InUse>().0.now();
        }
    }
    canvas(
        |_, _, _| {},
        |_, (), window, _| {
            window.on_mouse_event(noticed::<MouseDownEvent>);
            window.on_mouse_event(noticed::<MouseMoveEvent>);
            window.on_mouse_event(noticed::<ScrollEvent>);
        },
    )
    .absolute()
}

/// See [`stay_on`].
pub struct StaysOn {
    used: Rc<Use>,
    what: Going,
}

impl Drop for StaysOn {
    fn drop(&mut self) {
        if self.what.is_use {
            self.used.now();
        }
        let mut going = self.used.going.borrow_mut();
        if let Some(at) = going.iter().position(|what| *what == self.what) {
            going.remove(at);
        }
        drop(going);
        self.used.stay_awake();
    }
}

/// For what goes on without anybody touching anything, such as a film or a call. As long as somebody holds this, the
/// computer stays awake, with its `screen` if there is something to see, and the app does not lock. `why` is for people
/// who ask their system about it.
pub fn stay_on(why: &'static str, screen: bool, cx: &App) -> StaysOn {
    begin(Going { why, screen, is_use: true }, cx)
}

/// For what hangs on a wall, with or without anybody in the room. The screen stays on, and the app still locks when
/// somebody has told it to.
pub fn keep_screen_on(why: &'static str, cx: &App) -> StaysOn {
    begin(Going { why, screen: true, is_use: false }, cx)
}

/// For work that goes on without anybody. The computer does not go to sleep, but its screen may turn off and the app may
/// lock.
pub fn stay_awake(why: &'static str, cx: &App) -> StaysOn {
    begin(Going { why, screen: false, is_use: false }, cx)
}

fn begin(what: Going, cx: &App) -> StaysOn {
    let used = cx.global::<InUse>().0.clone();
    used.going.borrow_mut().push(what);
    used.stay_awake();
    StaysOn { used, what }
}
