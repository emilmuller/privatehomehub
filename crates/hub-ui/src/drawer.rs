//! A page with a list beside it. In a narrow window, such as one of several side by side, the list goes away behind a
//! button in the [`Toolbar`](crate::Toolbar) and comes in front of the page when somebody asks for it.

use std::collections::HashSet;

use gpui_kit::prelude::*;
use gpui_kit::{Animation, AnimationExt, AnyElement, App, Div, Global, Window, WindowId, black, div, px};

use crate::{
    ActiveStyle, Button, Icon,
    motion::{PAGE, settle},
    page_width, side_width,
};

/// Narrower than this, a page needs all there is.
const ROOM: f32 = 700.;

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
    let ground = cx.style().colors.window;
    let away = |_: &gpui_kit::ClickEvent, window: &mut Window, cx: &mut App| set_open(false, window, cx);
    let settling = || Animation::new(PAGE).with_easing(settle);
    let shade = div()
        .id("behind-the-list")
        .absolute()
        .inset_0()
        .occlude()
        .bg(black().opacity(0.28))
        .on_click(away)
        .with_animation("shade", settling(), |this, t| this.opacity(t));
    let list = div()
        .id("list-in-front")
        .absolute()
        .top_0()
        .bottom_0()
        .occlude()
        .bg(ground)
        .shadow_lg()
        .when(after == AfterClick::Goes, |this| this.on_click(away))
        .child(list)
        .with_animation("list", settling(), |this, t| this.left(px(-60. * (1. - t))).opacity(t));
    whole.child(page).child(shade).child(list)
}
