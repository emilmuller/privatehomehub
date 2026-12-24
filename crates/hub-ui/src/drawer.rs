//! A page with something beside it. In a narrow window, such as one of several side by side, its list goes away behind a
//! button in the [`Toolbar`](crate::Toolbar) and comes in front of the page when somebody asks for it. So does what there
//! is to know about it, on its right.

use std::collections::HashSet;

use gpui_kit::base::motion::{Transition, transition};
use gpui_kit::prelude::*;
use gpui_kit::{
    Animation, AnimationExt, AnyElement, App, ClickEvent, Div, Global, Hsla, Pixels, SharedString, Window, WindowId,
    div, px,
};

use crate::{
    ActiveStyle, Button, Icon,
    motion::{PAGE, settle},
    page_width, side_width,
};

/// Narrower than this, a page needs all there is.
const ROOM: f32 = 700.;

/// What lies over a page while something is in front of it.
const SHADE: Hsla = Hsla { h: 0., s: 0., l: 0., a: 0.28 };

/// For what lies over the page. The colours of what stands beside it let the desktop shine through on Windows, and here
/// that would be the page.
fn in_front<E: InteractiveElement + Styled>(this: E, cx: &App) -> E {
    this.occlude().bg(cx.style().colors.window).shadow_lg()
}

/// The windows that show their list in front of the page.
#[derive(Default)]
struct Open(HashSet<WindowId>);

impl Global for Open {}

/// What happens to the list after a click in it, while it is in front of the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AfterClick {
    /// It leads somewhere, so it makes way.
    Goes,
    /// There is more to do in it.
    Stays,
}

/// Whether there is no room for a list beside the page.
pub fn list_folds(window: &Window, cx: &App) -> bool {
    page_width(window, cx) < px(ROOM)
}

/// What the list with this name takes from the page, see [`side`](crate::side).
pub fn list_room(name: &'static str, usual: f32, window: &Window, cx: &App) -> f32 {
    if list_folds(window, cx) { 0. } else { side_width(name, usual, cx) }
}

fn is_open(window: &Window, cx: &App) -> bool {
    cx.try_global::<Open>().is_some_and(|open| open.0.contains(&window.window_handle().window_id()))
}

fn set_open(open: bool, window: &mut Window, cx: &mut App) {
    let (id, windows) = (window.window_handle().window_id(), &mut cx.default_global::<Open>().0);
    let changed = if open { windows.insert(id) } else { windows.remove(&id) };
    if changed {
        window.refresh();
    }
}

/// Brings the list in front of the page.
pub(crate) fn button() -> AnyElement {
    let button = Button::icon_only("list-of-page", Icon::Panel, "Show the list");
    div().flex_none().occlude().child(button.on_click(|_, window, cx| set_open(true, window, cx))).into_any_element()
}

/// Puts `list`, which is a [`side`](crate::side), beside `page`, or in front of it when somebody asks for it.
pub fn with_list(
    list: impl IntoElement,
    page: impl IntoElement,
    after: AfterClick,
    window: &mut Window,
    cx: &mut App,
) -> Div {
    let whole = div().relative().size_full().flex();
    let page = div().flex_1().min_w_0().h_full().child(page);
    if !list_folds(window, cx) {
        set_open(false, window, cx);
        return whole.child(list).child(page);
    }
    if !is_open(window, cx) {
        return whole.child(page);
    }
    let away = |_: &ClickEvent, window: &mut Window, cx: &mut App| set_open(false, window, cx);
    // A click anywhere else lets it go. The page does not get dark for it: programs do not do that, only websites do.
    let elsewhere = div().id("behind-the-list").absolute().inset_0().occlude().on_click(away);
    let list = div()
        .id("list-in-front")
        .absolute()
        .top_0()
        .bottom_0()
        .map(|this| in_front(this, cx))
        .when(after == AfterClick::Goes, |this| this.on_click(away))
        .child(list)
        .with_animation("list", Animation::new(PAGE).with_easing(settle), |this, t| {
            this.left(px(-60. * (1. - t))).opacity(t)
        });
    whole.child(page).child(elsewhere).child(list)
}

/// Something more about a page, on its right: beside it when both have room, and in front of it otherwise.
pub struct Beside {
    usual: f32,
    now: f32,
    strength: f32,
    is_over: bool,
}

impl Beside {
    /// `room` is for both of them together, and the page needs at least `least` of it. `usual` is how wide this is.
    pub fn new(
        name: &'static str,
        shows: bool,
        usual: f32,
        least: f32,
        room: Pixels,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        let strength = SharedString::from(format!("{name}-strength"));
        Self {
            usual,
            now: transition(name, if shows { usual } else { 0. }, Transition::new(PAGE), window, cx),
            strength: transition(strength, if shows { 1. } else { 0. }, Transition::new(PAGE), window, cx),
            is_over: room < px(usual + least),
        }
    }

    /// Whether there is anything of it to see, and so to make.
    pub fn is_there(&self) -> bool {
        self.now > 0.
    }

    pub fn is_over(&self) -> bool {
        self.is_over
    }

    /// What it takes from the page right now.
    pub fn takes(&self) -> f32 {
        if self.is_over { 0. } else { self.now }
    }

    /// Puts both where they belong. `more` paints the ground that it has beside the page itself, and `away` lets it go
    /// again when somebody clicks on the page behind it.
    pub fn lay(
        self,
        page: impl IntoElement,
        more: Option<impl IntoElement>,
        away: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
        cx: &App,
    ) -> Div {
        let whole = div().relative().size_full().flex().child(div().flex_1().min_w_0().h_full().child(page));
        let Some(more) = more else { return whole };
        let more = div().w(px(self.usual)).h_full().child(more);
        if !self.is_over {
            let more = div().flex_none().w(px(self.now)).h_full().overflow_hidden().opacity(self.strength).child(more);
            return whole.child(more);
        }
        let shade = div().id("behind").absolute().inset_0().occlude().bg(SHADE).opacity(self.strength).on_click(away);
        let more = in_front(div().absolute().top_0().bottom_0().right(px(self.now - self.usual)), cx).child(more);
        whole.overflow_hidden().child(shade).child(more)
    }
}
