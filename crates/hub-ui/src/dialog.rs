use std::cell::Cell;

use gpui_kit::component::WindowExt;
use gpui_kit::prelude::*;
use gpui_kit::{AnyView, App, FocusHandle, Pixels, SharedString, Window, px};

use crate::{ActiveStyle, StyledText};

/// Opens a window inside the window, for something to finish before going on. `focus` is where typing should start.
///
/// The view draws everything under the title, its buttons included. [`dialog_buttons`] puts those in the order of the
/// platform.
pub fn open_dialog(
    title: impl Into<SharedString>,
    width: Pixels,
    view: impl Into<AnyView>,
    focus: Option<FocusHandle>,
    window: &mut Window,
    cx: &mut App,
) {
    let (title, view) = (title.into(), view.into());
    let focus = Cell::new(focus);
    window.open_dialog(cx, move |dialog, window, cx| {
        if let Some(focus) = focus.take() {
            window.focus(&focus, cx);
        }
        let style = cx.style();
        dialog
            .w(width)
            .bg(style.colors.flyout)
            .rounded(style.metrics.card_radius)
            .p(px(26.))
            // Enter belongs to the view, which knows what is filled in and what comes next. It would close this otherwise.
            .on_ok(|_, _, _| false)
            .title(gpui_kit::div().pb(px(10.)).text_subtitle(&style).child(title.clone()))
            .child(view.clone())
    });
}

/// Closes the dialog on top.
pub fn close_dialog(window: &mut Window, cx: &mut App) {
    window.close_dialog(cx);
}

/// The buttons at the end of a dialog: `main` does it, `other` leaves it. Windows has the main one first, macOS and
/// GNOME last. `aside` stands on the opposite side.
pub fn dialog_buttons(
    main: impl IntoElement,
    other: impl IntoElement,
    aside: Option<gpui_kit::AnyElement>,
    cx: &App,
) -> impl IntoElement {
    let (main, other) = (main.into_any_element(), other.into_any_element());
    let main_first = cx.style().platform == crate::Platform::Windows;
    let pair = if main_first { [main, other] } else { [other, main] };
    gpui_kit::div()
        .flex()
        .items_center()
        .gap(px(8.))
        .pt(px(8.))
        .children(aside)
        .child(gpui_kit::div().flex_1())
        .children(pair)
}
