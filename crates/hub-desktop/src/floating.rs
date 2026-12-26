//! Small windows that open over whatever somebody does, such as the search, and are gone again with the next click
//! elsewhere. Of each kind there is one at most.

use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    rc::Rc,
    time::{Duration, Instant},
};

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyWindowHandle, App, Bounds, Context, Div, Entity, Global, MouseButton, Pixels, PlatformDisplay, Size, Window,
    WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions, div, point, px, size,
};
use hub_ui::{
    ActiveStyle, FLOATING_SHADOW, StyledText, closes_by_itself, floating_sheet, glides, menu_layer,
    remove_system_shadow, screen_in_use, see_through, window_options,
};

/// Those that are open, by their kind.
#[derive(Default)]
struct Open {
    windows: HashMap<&'static str, AnyWindowHandle>,
    /// Those that a click elsewhere does not close.
    stay: HashSet<&'static str>,
    /// When a click elsewhere closed one.
    left: HashMap<&'static str, Instant>,
}

impl Global for Open {}

/// Where one opens.
#[derive(Clone, Copy)]
pub enum Stand {
    /// Over the window of the app that is in front, or else on the screen that somebody works on.
    Over,
    /// On the screen that this window is on, always in the same place.
    OnScreen,
    /// In place of the one of this kind, which goes as soon as the new one is there.
    InPlaceOf(&'static str),
    /// Right above or below something that somebody pressed at this moment, such as a place on the taskbar. It opens
    /// wherever there is more room.
    At { place: Bounds<Pixels>, pressed: Instant },
}

/// What is pressed may be of another program, which comes to the front with that. If this closes a small window, it does
/// so no longer before we hear of the click.
const BEFORE_CLICK: Duration = Duration::from_millis(250);

/// Between the card and what it belongs to, and to the edge of the screen, as far as the system keeps its own away.
const AWAY: Pixels = px(12.);

/// Opens it over the window of the app that is in front. If it is open already, it closes. `largest` is how large the
/// [`card`] in it can get, which is what `make` draws. It also gets the window that was in front.
pub fn toggle<V: Render + 'static>(
    kind: &'static str,
    largest: Size<Pixels>,
    make: impl FnOnce(Option<AnyWindowHandle>, &mut Window, &mut Context<V>) -> V + 'static,
    cx: &mut App,
) {
    toggle_at(kind, Stand::Over, largest, make, cx);
}

/// The same somewhere else.
pub fn toggle_at<V: Render + 'static>(
    kind: &'static str,
    stand: Stand,
    largest: Size<Pixels>,
    make: impl FnOnce(Option<AnyWindowHandle>, &mut Window, &mut Context<V>) -> V + 'static,
    cx: &mut App,
) {
    if is_open(kind, cx) {
        return close_kind(kind, cx);
    }
    // Whoever clicks what opened it wants to close it, also if the click has done that already.
    let left = cx.default_global::<Open>().left.remove(kind);
    if let (Stand::At { pressed, .. }, Some(left)) = (stand, left)
        && left + BEFORE_CLICK >= pressed
    {
        return;
    }
    let from = cx.active_window();
    // The window in front may be the one that asks.
    cx.defer(move |cx| {
        let whole = size(largest.width + FLOATING_SHADOW * 2., largest.height + FLOATING_SHADOW * 2.);
        let (bounds, display, is_above) = place(stand, whole, from, cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: None,
            // X11 gives no keys to windows that pop up.
            kind: if cfg!(target_os = "linux") { WindowKind::Floating } else { WindowKind::PopUp },
            is_movable: false,
            is_resizable: false,
            is_minimizable: false,
            display_id: display.map(|display| display.id()),
            window_background: WindowBackgroundAppearance::Transparent,
            ..window_options()
        };
        let opening = gpui_kit::open_window(options, cx, move |window, cx| {
            remove_system_shadow(window);
            see_through(window, cx);
            closes_by_itself(window, cx);
            cx.new(|cx| {
                let was_active = Cell::new(false);
                cx.observe_window_activation(window, move |_, window, cx| {
                    if window.is_window_active() {
                        was_active.set(true);
                    } else if was_active.get() {
                        let this = window.window_handle();
                        // It takes a moment until the next window is in front.
                        window.defer(cx, move |window, cx| {
                            let is_ours = cx.active_window().is_some_and(|active| active != this);
                            if is_ours || !stays(kind, cx) {
                                cx.default_global::<Open>().left.insert(kind, Instant::now());
                                close(kind, window, cx);
                            }
                        });
                    }
                })
                .detach();
                let inside = cx.new(|cx| make(from, window, cx));
                Around { kind, inside, is_above }
            })
        });
        cx.spawn(async move |cx| match opening.await {
            Ok((window, _)) => cx.update(|cx| {
                cx.default_global::<Open>().windows.insert(kind, window);
                let _ = window.update(cx, |_, window, _| window.activate_window());
                if let Stand::InPlaceOf(other) = stand {
                    close_kind(other, cx);
                }
            }),
            Err(error) => tracing::error!(%error, kind, "a small window could not be opened"),
        })
        .detach();
    });
}

/// Where a window is, never higher than its screen, which one that is, and whether what is in it grows upwards.
fn place(
    stand: Stand,
    mut whole: Size<Pixels>,
    from: Option<AnyWindowHandle>,
    cx: &mut App,
) -> (Bounds<Pixels>, Option<Rc<dyn PlatformDisplay>>, bool) {
    let on = |at: Bounds<Pixels>, cx: &App| {
        cx.displays().into_iter().find(|display| display.bounds().contains(&at.center())).or_else(|| screen_in_use(cx))
    };
    let free = |display: &Option<Rc<dyn PlatformDisplay>>| {
        display.as_ref().map_or_else(Bounds::default, |display| display.visible_bounds())
    };
    let (mut origin, display, is_above) = match stand {
        Stand::Over | Stand::OnScreen => {
            // Windows keeps a minimized window far away from all screens.
            let is_seen = |at: &Bounds<Pixels>, cx: &App| {
                cx.displays().iter().any(|display| display.bounds().contains(&at.center()))
            };
            let over = bounds_of(from, cx).filter(|(at, _)| is_seen(at, cx));
            let (over, display) = match (stand, over) {
                (Stand::Over, Some(over)) => over,
                (_, over) => {
                    let display = over.and_then(|(_, display)| display).or_else(|| screen_in_use(cx));
                    (free(&display), display)
                }
            };
            let origin = point(over.center().x - whole.width / 2., over.top() + over.size.height * 0.14);
            (origin, display, false)
        }
        Stand::InPlaceOf(other) => {
            let other = cx.default_global::<Open>().windows.get(other).copied();
            let Some((other, display)) = bounds_of(other, cx) else { return place(Stand::Over, whole, from, cx) };
            (point(other.center().x - whole.width / 2., other.top()), display, false)
        }
        Stand::At { place, .. } => {
            let display = on(place, cx);
            // The shadow is part of the window, and may reach over the taskbar.
            let screen = free(&display).dilate(FLOATING_SHADOW - AWAY);
            whole.height = whole.height.min(screen.size.height);
            let is_above = place.center().y > screen.center().y;
            let top = if is_above { screen.bottom().min(place.top()) - whole.height } else { place.bottom() };
            let left = place.center().x - whole.width / 2.;
            let origin = point(left.min(screen.right() - whole.width).max(screen.left()), top.max(screen.top()));
            return (Bounds { origin, size: whole }, display, is_above);
        }
    };
    let screen = free(&display);
    whole.height = whole.height.min(screen.size.height);
    origin.x = origin.x.min(screen.right() - whole.width).max(screen.left());
    origin.y = origin.y.min(screen.bottom() - whole.height).max(screen.top());
    (Bounds { origin, size: whole }, display, is_above)
}

/// Where a window is, and on which screen.
fn bounds_of(
    window: Option<AnyWindowHandle>,
    cx: &mut App,
) -> Option<(Bounds<Pixels>, Option<Rc<dyn PlatformDisplay>>)> {
    window?.update(cx, |_, window, cx| (window.bounds(), window.display(cx))).ok()
}

/// Whether there is one of this kind. Its window may have been closed by what is in it.
fn is_open(kind: &'static str, cx: &mut App) -> bool {
    let open = cx.default_global::<Open>().windows.get(kind).copied();
    open.is_some_and(|open| cx.windows().contains(&open))
}

/// Leaves the one of this kind open when somebody goes to another program. It needs a button to close it then. Another
/// window of the app takes its place as always.
pub fn stay(kind: &'static str, cx: &mut App) {
    cx.default_global::<Open>().stay.insert(kind);
}

pub fn stays(kind: &'static str, cx: &App) -> bool {
    cx.try_global::<Open>().is_some_and(|open| open.stay.contains(kind))
}

/// Brings the one of this kind to the front. Says whether there is one.
pub fn show_again(kind: &'static str, cx: &mut App) -> bool {
    let open = cx.default_global::<Open>().windows.get(kind).copied();
    let shown = open.map(|open| open.update(cx, |_, window, _| window.activate_window()));
    shown.is_some_and(|shown| shown.is_ok())
}

/// Closes the one of this kind, if there is one, to open it for something else.
pub fn close_kind(kind: &'static str, cx: &mut App) {
    if let Some(open) = forget(kind, cx) {
        cx.defer(move |cx| drop(open.update(cx, |_, window, _| window.remove_window())));
    }
}

fn forget(kind: &'static str, cx: &mut App) -> Option<AnyWindowHandle> {
    let open = cx.default_global::<Open>();
    open.stay.remove(kind);
    open.windows.remove(kind)
}

/// Closes the one that this window is.
pub fn close(kind: &'static str, window: &mut Window, cx: &mut App) {
    forget(kind, cx);
    window.remove_window();
}

/// Closes all of them, because whoever they are for has left.
pub fn close_all(cx: &mut App) {
    for (_, open) in std::mem::take(cx.default_global::<Open>()).windows {
        cx.defer(move |cx| drop(open.update(cx, |_, window, _| window.remove_window())));
    }
}

/// What somebody sees of such a window. It is as high as what is in it.
pub fn card(largest: Size<Pixels>, cx: &App) -> Div {
    card_with(cx.style().metrics.card_radius, largest, cx)
}

/// The same with other corners, for one with something round in it.
pub fn card_with(radius: Pixels, largest: Size<Pixels>, cx: &App) -> Div {
    let style = cx.style();
    div()
        .relative()
        .flex()
        .flex_col()
        .w(largest.width)
        .max_h(largest.height)
        .rounded(radius)
        // What is next to the card is nothing, but a click in it is not for nothing.
        .occlude()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(floating_sheet(radius, &style))
}

/// What a window has around its [`card`]: room for the shadow. A click there closes the window.
struct Around<V> {
    kind: &'static str,
    inside: Entity<V>,
    /// Its lower edge stays where it is.
    is_above: bool,
}

impl<V: Render> Render for Around<V> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let kind = self.kind;
        div()
            .size_full()
            .flex()
            .flex_col()
            .when(self.is_above, |this| this.justify_end())
            .p(FLOATING_SHADOW)
            .font_family(style.text_font.clone())
            .text_body(&style)
            .text_color(style.colors.text)
            .on_mouse_down(MouseButton::Left, move |_, window, cx| close(kind, window, cx))
            .child(self.inside.clone())
            .children(menu_layer(window, cx))
            .child(glides())
    }
}
