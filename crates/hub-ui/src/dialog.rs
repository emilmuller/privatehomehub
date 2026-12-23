use std::{cell::Cell, rc::Rc};

use gpui_kit::component::WindowExt;
use gpui_kit::prelude::*;
use gpui_kit::{AnyView, App, Context, FocusHandle, Pixels, SharedString, Window, px};

use crate::{ActiveStyle, Button, Kind, StyledText};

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

/// What a dialog asks. Scrolls if the window is too small for it, so that the buttons under it always stay in view.
pub fn dialog_content(content: impl IntoElement, window: &Window) -> impl IntoElement {
    // The title, the buttons, a line that says what went wrong, and some air around the dialog.
    let most = window.viewport_size().height - px(280.);
    // Rings around whatever has the focus need a little room at the sides.
    gpui_kit::div().id("dialog-content").max_h(most).mx(px(-6.)).px(px(6.)).overflow_y_scroll().child(content)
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
        // The main button has a glow, which the dialog would cut off.
        .pb(px(4.))
        .children(aside)
        .child(gpui_kit::div().flex_1())
        .children(pair)
}

/// Asks before something that others notice or that cannot be undone.
pub struct Sure {
    words: SharedString,
    yes: SharedString,
    no: SharedString,
    act: Rc<dyn Fn(&mut App)>,
}

impl Sure {
    /// `yes` says what happens, such as “Leave”, and not only yes.
    pub fn ask(
        title: impl Into<SharedString>,
        words: impl Into<SharedString>,
        yes: &'static str,
        no: &'static str,
        act: impl Fn(&mut App) + 'static,
        window: &mut Window,
        cx: &mut App,
    ) {
        let sure = Self { words: words.into(), yes: yes.into(), no: no.into(), act: Rc::new(act) };
        let sure = cx.new(|_| sure);
        open_dialog(title, px(440.), sure, None, window, cx);
    }
}

impl Render for Sure {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let act = self.act.clone();
        gpui_kit::div()
            .flex()
            .flex_col()
            .gap(px(18.))
            .child(gpui_kit::div().text_body(&cx.style()).child(self.words.clone()))
            .child(dialog_buttons(
                Button::new("yes", self.yes.clone()).kind(Kind::Primary).on_click(move |_, window, cx| {
                    close_dialog(window, cx);
                    act(cx);
                }),
                Button::new("no", self.no.clone()).on_click(|_, window, cx| close_dialog(window, cx)),
                None,
                cx,
            ))
    }
}
