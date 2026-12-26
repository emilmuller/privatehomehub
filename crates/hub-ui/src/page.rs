use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Div, Pixels, SharedString, div, px};

use crate::{
    ActiveStyle, Icon, Scrolls, Style, StyledText,
    choose::dots_for_right_click,
    frame::{Toolbar, screen},
    scroll::place,
};

/// A page to read and set things in: its title in the title bar, what it is for, and `body` as wide as is good to read.
pub fn page(id: &'static str, title: &'static str, text: &'static str, body: impl IntoElement, cx: &App) -> Div {
    let style = cx.style();
    let content = div().id(id).size_full().scrolls().px(PAGE_EDGE).pt(px(18.)).pb(px(36.)).child(
        page_column().gap(px(16.)).child(div().text_note(&style).max_w(note_width(&style)).child(text)).child(body),
    );
    screen(Toolbar::new(title), content, cx)
}

/// Lines longer than this are hard to read, however wide the window is.
pub const PAGE_WIDTH: Pixels = px(860.);

/// The room at both sides of a page. The title in the toolbar above it begins there too.
pub const PAGE_EDGE: Pixels = px(20.);

/// What a page has below each other, no wider than is good to read and in the middle of a window with more room.
pub fn page_column() -> Div {
    div().flex().flex_col().w_full().max_w(PAGE_WIDTH).mx_auto()
}

/// How wide a sentence gets that explains something. A little wider than text for reading, because it is short.
pub fn note_width(style: &Style) -> Pixels {
    style.metrics.body.size * 42.
}

/// The heading of a part of a page, with quiet words under it that explain it.
pub fn heading(title: impl Into<SharedString>, words: impl Into<SharedString>, cx: &App) -> Div {
    let (style, title) = (cx.style(), title.into());
    div()
        .relative()
        .flex()
        .flex_col()
        .gap(px(2.))
        .child(place(title.clone()))
        .child(div().text_strong(&style).child(title))
        .child(div().text_note(&style).max_w(note_width(&style)).child(words.into()))
}

/// Asks at the top of a page whether to turn something on, with what comes of it and one or two buttons. In a narrow window
/// the buttons go under the words.
pub fn offer(
    icon: Icon,
    question: impl Into<SharedString>,
    text: impl Into<SharedString>,
    buttons: Vec<AnyElement>,
    cx: &App,
) -> Div {
    let style = cx.style();
    let c = &style.colors;
    let words = div()
        .flex_1()
        .min_w_0()
        .child(div().text_strong(&style).child(question.into()))
        .child(div().text_body(&style).text_color(c.text_secondary).max_w(note_width(&style)).child(text.into()));
    let icon = icon.size(px(24.)).flex_none().text_color(c.accent_text);
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_end()
        .gap_x(px(18.))
        .gap_y(px(12.))
        .p(px(16.))
        .rounded(style.metrics.card_radius)
        .bg(c.selected)
        .border_1()
        .border_color(c.selected_border)
        .child(
            div().flex_1().flex_basis(px(400.)).min_w_0().flex().items_center().gap(px(18.)).child(icon).child(words),
        )
        .child(div().flex().flex_none().gap(px(8.)).children(buttons))
}

/// A row in a card: something to recognise it by, a title, a text that may need several lines in a narrow window, and
/// what can be done with it. If that includes three dots, a right click on the row opens them too.
pub fn row(
    front: impl IntoElement,
    title: impl Into<SharedString>,
    text: impl Into<SharedString>,
    actions: Vec<AnyElement>,
    first: bool,
    cx: &App,
) -> Div {
    let (style, title) = (cx.style(), title.into());
    let words = div()
        .relative()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .child(place(title.clone()))
        .child(div().text_strong(&style).line_clamp(2).child(title))
        .child(div().text_note(&style).max_w(note_width(&style)).child(text.into()));
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_end()
        .gap_x(px(16.))
        .gap_y(px(8.))
        .min_h(px(56.))
        .px(px(16.))
        .py(px(9.))
        .when(!first, |this| this.border_t_1().border_color(style.colors.divider))
        // When there is no room for both, all that can be done goes under the words instead of squeezing them.
        .child(div().flex_1().min_w(px(230.)).flex().items_center().gap(px(16.)).child(front).child(words))
        .when(!actions.is_empty(), |this| {
            let actions = div().flex().flex_wrap().items_center().justify_end().gap(px(8.)).children(actions);
            this.child(actions.max_w_full())
        })
        .child(dots_for_right_click())
}
