//! Small windows that open over whatever somebody does, such as the search, and are gone again with the next click
//! elsewhere. Of each kind there is one at most.

use std::{cell::Cell, collections::HashMap};

use gpui_kit::prelude::*;
use gpui_kit::{
    Animation, AnimationExt, AnyWindowHandle, App, Bounds, Context, Div, Global, MouseButton, Pixels, Size, Window,
    WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions, div, point, px, size,
};
use hub_ui::{
    ActiveStyle, FLOATING_SHADOW, StyledText, floating_sheet, glides,
    motion::{PAGE, settle},
    remove_system_shadow, screen_in_use, see_through, window_options,
};

/// Those that are open, by their kind.
#[derive(Default)]
struct Open(HashMap<&'static str, AnyWindowHandle>);

impl Global for Open {}

/// Opens it over the window of the app that is in front, or else on the screen that somebody works on. If it is open
/// already, it closes. `largest` is how large the [`card`] in it can get. `make` also gets the window that was in front.
pub fn toggle<V: Render + 'static>(
    kind: &'static str,
    largest: Size<Pixels>,
    make: impl FnOnce(Option<AnyWindowHandle>, &mut Window, &mut Context<V>) -> V + 'static,
    cx: &mut App,
) {
    if let Some(open) = cx.default_global::<Open>().0.remove(kind) {
        return cx.defer(move |cx| drop(open.update(cx, |_, window, _| window.remove_window())));
    }
    let from = cx.active_window();
    // The window in front may be the one that asks.
    cx.defer(move |cx| {
        let over = from.and_then(|from| from.update(cx, |_, window, cx| (window.bounds(), window.display(cx))).ok());
        let (over, display) = match over {
            Some((bounds, display)) => (Some(bounds), display),
            None => (None, screen_in_use(cx)),
        };
        let screen = display.as_ref().map_or_else(Bounds::default, |display| display.visible_bounds());
        let over = over.unwrap_or(screen);
        let whole = size(largest.width + FLOATING_SHADOW * 2., largest.height + FLOATING_SHADOW * 2.);
        let mut origin = point(over.center().x - whole.width / 2., over.top() + over.size.height * 0.14);
        origin.x = origin.x.min(screen.right() - whole.width).max(screen.left());
        origin.y = origin.y.min(screen.bottom() - whole.height).max(screen.top());
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds { origin, size: whole })),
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
            cx.new(|cx| {
                let was_active = Cell::new(false);
                cx.observe_window_activation(window, move |_, window, cx| {
                    if window.is_window_active() {
                        was_active.set(true);
                    } else if was_active.get() {
                        close(kind, window, cx);
                    }
                })
                .detach();
                make(from, window, cx)
            })
        });
        cx.spawn(async move |cx| match opening.await {
            Ok((window, _)) => cx.update(|cx| {
                cx.default_global::<Open>().0.insert(kind, window);
                let _ = window.update(cx, |_, window, _| window.activate_window());
            }),
            Err(error) => tracing::error!(%error, kind, "a small window could not be opened"),
        })
        .detach();
    });
}

/// Closes the one of this kind, if there is one, to open it for something else.
pub fn close_kind(kind: &'static str, cx: &mut App) {
    if let Some(open) = cx.default_global::<Open>().0.remove(kind) {
        cx.defer(move |cx| drop(open.update(cx, |_, window, _| window.remove_window())));
    }
}

/// Closes the one that this window is.
pub fn close(kind: &'static str, window: &mut Window, cx: &mut App) {
    cx.default_global::<Open>().0.remove(kind);
    window.remove_window();
}

/// Closes all of them, because whoever they are for has left.
pub fn close_all(cx: &mut App) {
    for (_, open) in std::mem::take(&mut cx.default_global::<Open>().0) {
        cx.defer(move |cx| drop(open.update(cx, |_, window, _| window.remove_window())));
    }
}

/// What somebody sees of such a window. It is as high as what is in it.
pub fn card(largest: Size<Pixels>, cx: &App) -> Div {
    let style = cx.style();
    let radius = style.metrics.card_radius;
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

/// Puts the [`card`] into its window. A click beside it closes the window.
pub fn around(kind: &'static str, card: Div, cx: &App) -> impl IntoElement + use<> {
    let style = cx.style();
    div()
        .size_full()
        .p(FLOATING_SHADOW)
        .font_family(style.text_font.clone())
        .text_body(&style)
        .text_color(style.colors.text)
        .on_mouse_down(MouseButton::Left, move |_, window, cx| close(kind, window, cx))
        .child(card)
        .child(glides())
        .with_animation("comes-in", Animation::new(PAGE).with_easing(settle), |this, t| {
            this.opacity(t).relative().top(px(-8. * (1. - t)))
        })
}
