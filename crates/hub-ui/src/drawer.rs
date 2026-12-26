//! A page with a list beside it. In a narrow window, such as one of several side by side, there is no room for the list.
//! The name of where somebody is becomes a button there, in the [`Toolbar`](crate::Toolbar), and the list opens under
//! it, the way a menu does. A list that people seldom need is always there: [`Side::under_title`]. In a window with room
//! for the list, people can hide it, see [`toggle_list`].

use std::collections::HashMap;

use gpui_kit::base::motion::{Transition, transition};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Bounds, ClickEvent, Context, Div, Global, Pixels, Role, SharedString, Subscription, Window,
    WindowId, anchored, canvas, deferred, div, point, px,
};

use crate::{
    ActiveStyle, Button, Icon, Side, StyledText,
    choose::{floats, is_menu_open},
    focus::KeyboardFocus,
    motion::{Glide, Leaving, Opens, PAGE},
    page_bounds, page_width, side_width,
    style::wide,
};

/// Narrower than this, a page needs all there is.
const ROOM: f32 = 700.;

/// What a list that hangs under its name leaves free around it.
const AROUND: f32 = 8.;

/// The windows whose list is open, and where the name is that it hangs under.
#[derive(Default)]
struct Open(HashMap<WindowId, Bounds<Pixels>>);

impl Global for Open {}

/// The same for a list that was just closed.
#[derive(Default)]
struct Closed(HashMap<WindowId, (Bounds<Pixels>, Leaving)>);

impl Global for Closed {}

/// Where the name is in every window that has one.
#[derive(Default)]
struct Names(HashMap<WindowId, Bounds<Pixels>>);

impl Global for Names {}

/// The windows whose list somebody has hidden or shown again, and how much of it is there, from 0 to 1.
#[derive(Default)]
struct Shown(HashMap<WindowId, Glide>);

impl Global for Shown {}

/// In milliseconds. Slower than most of what moves, because the whole page does.
const SLIDE: u64 = 280;

/// What happens to the list after a click in it, while it hangs under its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AfterClick {
    /// It leads somewhere, so it goes away like a menu.
    Goes,
    /// There is more to do in it.
    Stays,
}

/// Whether there is no room for a list beside the page.
pub fn list_folds(window: &Window, cx: &App) -> bool {
    page_width(window, cx) < wide(ROOM)
}

/// How much of the list beside the page is there, from 0 to 1. It slides out of the window when somebody hides it.
pub(crate) fn list_shown(window: &Window, cx: &App) -> f32 {
    let shown = cx.try_global::<Shown>().and_then(|shown| shown.0.get(&window.window_handle().window_id()));
    shown.map_or(1., |shown| shown.at(window, cx))
}

fn show(is_shown: bool, window: &mut Window, cx: &mut App) {
    let id = window.window_handle().window_id();
    let mut shown = cx.default_global::<Shown>().0.get(&id).copied().unwrap_or(Glide::still(1.));
    shown.send(if is_shown { 1. } else { 0. }, SLIDE, cx);
    cx.default_global::<Shown>().0.insert(id, shown);
    window.refresh();
}

pub(crate) fn hide_list(window: &mut Window, cx: &mut App) {
    show(false, window, cx);
}

/// Whether somebody has hidden the list beside the page.
pub fn hides_list(window: &Window, cx: &App) -> bool {
    let shown = cx.try_global::<Shown>().and_then(|shown| shown.0.get(&window.window_handle().window_id()));
    shown.is_some_and(|shown| shown.target() == 0.)
}

/// Opens a window without its list, for whoever has hidden that in the last window of its kind.
pub fn start_without_list(window: &Window, cx: &mut App) {
    cx.default_global::<Shown>().0.insert(window.window_handle().window_id(), Glide::still(0.));
}

/// Tells whenever somebody hides a list or shows it again, in any window. See [`hides_list`].
pub fn observe_lists<T: 'static>(
    window: &Window,
    cx: &mut Context<T>,
    heard: impl FnMut(&mut T, &mut Window, &mut Context<T>) + 'static,
) -> Subscription {
    cx.observe_global_in::<Shown>(window, heard)
}

/// Hides the list beside the page, or shows it again. In a narrow window it opens and closes the list under its name.
pub fn toggle_list(window: &mut Window, cx: &mut App) {
    let id = window.window_handle().window_id();
    if cx.try_global::<Names>().is_none_or(|names| !names.0.contains_key(&id)) {
        show(hides_list(window, cx), window, cx);
    } else if open_under(window, cx).is_some() {
        close_list(window, cx);
    } else {
        open_list(window, cx);
    }
}

/// The button that hides the list and the one that shows it again.
pub(crate) fn toggle_button(is_shown: bool) -> Button {
    let (id, name) = if is_shown { ("hide-list", "Hide sidebar") } else { ("show-list", "Show sidebar") };
    Button::icon_only(id, Icon::Panel, name).on_click(|_, window, cx| toggle_list(window, cx))
}

/// What the list with this name takes from the page, see [`side`](crate::side).
pub fn list_room(name: &'static str, usual: f32, window: &Window, cx: &App) -> f32 {
    if list_folds(window, cx) { 0. } else { side_width(name, usual, cx) * list_shown(window, cx) }
}

/// Puts the list of a window beside `page`, or as much of it as there is while somebody hides it. [`with_list`] does this
/// as well, for a page that does without its list in a narrow window.
pub fn beside_list(content: Side, page: impl IntoElement, window: &Window, cx: &App) -> Div {
    match list_shown(window, cx) {
        0. => div().size_full().child(page),
        shown => content.lay_shown(page, Some(shown), cx),
    }
}

fn open_under(window: &Window, cx: &App) -> Option<Bounds<Pixels>> {
    cx.try_global::<Open>()?.0.get(&window.window_handle().window_id()).copied()
}

fn open(under: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
    cx.default_global::<Open>().0.insert(window.window_handle().window_id(), under);
    window.refresh();
}

/// Opens the list under its name, for what somebody chose on the page and the list tells more about. Where the list is
/// beside the page, it is there already, and no name is a button.
pub fn open_list(window: &mut Window, cx: &mut App) {
    let name = cx.try_global::<Names>().and_then(|names| names.0.get(&window.window_handle().window_id()).copied());
    match name {
        Some(name) => open(name, window, cx),
        None => show(true, window, cx),
    }
}

/// Closes the list that hangs under its name, for a choice in it that is not a click.
pub fn close_list(window: &mut Window, cx: &mut App) {
    let id = window.window_handle().window_id();
    if let Some(under) = open_under(window, cx) {
        cx.default_global::<Open>().0.remove(&id);
        cx.default_global::<Closed>().0.insert(id, (under, Leaving::now()));
        window.refresh();
    }
}

/// Forgets a window that is closed.
pub(crate) fn forget(window: WindowId, cx: &mut App) {
    cx.default_global::<Open>().0.remove(&window);
    cx.default_global::<Closed>().0.remove(&window);
    cx.default_global::<Names>().0.remove(&window);
    cx.default_global::<Shown>().0.remove(&window);
}

/// Lets Escape close a list that hangs under its name.
pub(crate) fn init(cx: &mut App) {
    cx.intercept_keystrokes(|event, window, cx| {
        // A menu that was opened from the list goes first.
        let is_for_it = event.keystroke.key == "escape" && !is_menu_open(window, cx);
        if is_for_it && open_under(window, cx).is_some() {
            close_list(window, cx);
            cx.stop_propagation();
        }
    })
    .detach();
}

/// Where somebody is, as a button that opens the list of all the other places.
#[derive(IntoElement)]
pub(crate) struct WhereButton(pub SharedString);

impl RenderOnce for WhereButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        const ID: &str = "list-of-page";
        let style = cx.style();
        let c = &style.colors;
        let is_open = open_under(window, cx).is_some();
        let is_active = window.is_window_active();
        let focus = KeyboardFocus::of(&ID.into(), window, cx);
        let measure = |bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App| {
            let id = window.window_handle().window_id();
            if cx.try_global::<Names>().and_then(|names| names.0.get(&id)) != Some(&bounds) {
                cx.default_global::<Names>().0.insert(id, bounds);
            }
        };
        div()
            .id(ID)
            .role(Role::ComboBox)
            .aria_label(self.0.clone())
            .relative()
            .flex()
            .min_w_0()
            .items_center()
            .gap(px(6.))
            .h(style.metrics.control_height)
            .ml(px(-8.))
            .px(px(8.))
            .rounded(style.metrics.control_radius)
            .occlude()
            .when(is_open, |this| this.bg(c.subtle_pressed))
            .when(!is_open, |this| this.hover(|this| this.bg(c.subtle_hover)))
            .active(|this| this.bg(c.subtle_pressed))
            .track_focus(&focus.handle)
            .on_click(move |_, window, cx| match open_under(window, cx) {
                Some(_) => close_list(window, cx),
                None => open_list(window, cx),
            })
            .child(canvas(measure, |_, (), _, _| {}).absolute().inset_0())
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_subtitle(&style)
                    .when(!is_active, |this| this.text_color(c.text_secondary))
                    .child(self.0),
            )
            .child(Icon::ChevronDown.size(px(12.)).flex_none().plain().text_color(c.text_tertiary))
            .children(focus.ring(style.metrics.control_radius, &style))
    }
}

/// Puts `list` beside `page`. Where there is no room for that, or it asks for it, it opens under the name in the toolbar
/// of the page.
pub fn with_list(content: Side, page: impl IntoElement, after: AfterClick, window: &mut Window, cx: &mut App) -> Div {
    if !content.is_under_title(window, cx) {
        close_list(window, cx);
        cx.default_global::<Names>().0.remove(&window.window_handle().window_id());
        return beside_list(content, page, window, cx);
    }
    let whole = div().relative().size_full().flex();
    let page = div().flex_1().min_w_0().h_full().child(page);
    let closed = cx.try_global::<Closed>().and_then(|closed| closed.0.get(&window.window_handle().window_id()));
    let closed = closed.and_then(|(under, leaving)| Some((*under, leaving.left(window, cx)?)));
    let is_open = open_under(window, cx).is_some();
    let Some((under, left)) = open_under(window, cx).map(|under| (under, 1.)).or(closed) else {
        return whole.child(page);
    };
    let away = |_: &ClickEvent, window: &mut Window, cx: &mut App| close_list(window, cx);
    let (all, rail) = (window.viewport_size(), page_bounds(window, cx).left());
    let top = under.bottom() + px(4.);
    let rest = all.height - top;
    // A click beside it only closes it, as with every menu. The title bar goes on working.
    let behind = div().id("behind-the-list").occlude().w(all.width - rail).h(rest);
    let list = floats()
        .id("list-under-its-name")
        .overflow_hidden()
        .flex()
        .flex_col()
        .max_h(rest - px(AROUND))
        .max_w(all.width - rail - px(2. * AROUND));
    let at = |left: Pixels, what: AnyElement| anchored().position(point(left, top)).child(what);
    let beside = under.left().max(rail + px(AROUND));
    if !is_open {
        // Nothing in it takes a click any more.
        let list = list.relative().child(content).child(div().absolute().inset_0().occlude()).opacity(left);
        let list = at(beside, list.into_any_element()).snap_to_window_with_margin(px(AROUND));
        return whole.child(page).child(deferred(list).with_priority(1));
    }
    let list = list
        .occlude()
        .when(after == AfterClick::Goes, |this| this.on_click(away))
        .on_mouse_down_out(move |event, window, cx| {
            // The name itself closes it with the click that this is the beginning of.
            if !under.contains(&event.position) {
                close_list(window, cx);
            }
        })
        .child(content)
        .opens(false);
    let list = at(beside, list.into_any_element()).snap_to_window_with_margin(px(AROUND));
    let both = div().child(at(rail, behind.into_any_element())).child(list);
    whole.child(page).child(deferred(both).with_priority(1))
}

/// Something that belongs to a page, on its right, such as what is being made in a conversation. Where both have no room
/// it takes the place of the page, and needs a button of its own that leads back.
pub struct Beside {
    usual: f32,
    now: f32,
    strength: f32,
    is_alone: bool,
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
            is_alone: room < px(usual + least),
        }
    }

    /// Whether there is anything of it to see, and so to make.
    pub fn is_there(&self) -> bool {
        self.now > 0.
    }

    /// Whether there is no room for the page next to it.
    pub fn is_alone(&self) -> bool {
        self.is_alone
    }

    /// What it takes from the page right now.
    pub fn takes(&self) -> f32 {
        if self.is_alone { 0. } else { self.now }
    }

    /// Puts both where they belong.
    pub fn lay(self, page: impl IntoElement, more: Option<impl IntoElement>) -> Div {
        // It hides nothing that is outside of it, because a page can go on behind its tools.
        let whole = div().relative().size_full().flex();
        let page = div().flex_1().min_w_0().h_full().child(page);
        let Some(more) = more else { return whole.child(page) };
        if self.is_alone {
            // One goes while the other one comes, because nothing would hide the page.
            let more = div().absolute().inset_0().occlude().child(more).opacity(self.strength);
            return whole.when(self.strength < 1., |this| this.child(page.opacity(1. - self.strength))).child(more);
        }
        let more = div().w(px(self.usual)).h_full().child(more);
        let more = div().flex_none().w(px(self.now)).h_full().overflow_hidden().opacity(self.strength).child(more);
        whole.child(page).child(more)
    }
}
