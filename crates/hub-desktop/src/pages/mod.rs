mod devices;
mod home;
mod people;
mod restore_points;

pub use devices::DEVICES;
pub use home::HOME;
pub use people::PEOPLE;
pub use restore_points::RESTORE_POINTS;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, SharedString, div, px};
use hub_ui::{ActiveStyle, StyledText};

/// The usual way to tell one thing on Home: large words, and small ones under them.
fn glance(title: impl Into<SharedString>, text: impl Into<SharedString>, cx: &App) -> AnyElement {
    let style = cx.style();
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(div().text_subtitle(&style).truncate().child(title.into()))
        .child(div().text_caption(&style).child(text.into()))
        .into_any_element()
}
