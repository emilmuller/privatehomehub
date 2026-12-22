mod devices;
mod home;
mod people;
mod restore_points;

pub use devices::Devices;
pub use home::Home;
pub use people::People;
pub use restore_points::RestorePoints;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Div, SharedString, Stateful, div, px};
use hub_ui::{ActiveStyle, StyledText};

/// A page with a title that scrolls when it does not fit.
fn page(id: &'static str, title: &'static str, text: &'static str, cx: &App) -> Stateful<Div> {
    let style = cx.style();
    div().id(id).size_full().overflow_y_scroll().px(px(40.)).pt(px(28.)).pb(px(40.)).child(
        div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .max_w(PAGE_WIDTH)
            .pb(px(20.))
            .child(div().text_title(&style).child(title))
            .child(div().text_body(&style).text_color(style.colors.text_secondary).child(text)),
    )
}

/// Lines longer than this are hard to read, however wide the window is.
const PAGE_WIDTH: gpui_kit::Pixels = px(920.);

/// A row in a card: something to recognise it by, two lines of text and what can be done with it.
fn row(
    front: impl IntoElement,
    title: impl Into<SharedString>,
    text: impl Into<SharedString>,
    actions: Vec<AnyElement>,
    first: bool,
    cx: &App,
) -> Div {
    let style = cx.style();
    div()
        .flex()
        .items_center()
        .gap(px(16.))
        .min_h(px(64.))
        .px(px(16.))
        .py(px(10.))
        .when(!first, |this| this.border_t_1().border_color(style.colors.divider))
        .child(front)
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .child(div().text_body(&style).truncate().child(title.into()))
                .child(div().text_caption(&style).truncate().child(text.into())),
        )
        .children(actions)
}
