//! What stands between two days in a chat.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, FontWeight, SharedString, div, px};
use hub_ui::{ActiveStyle, StyledText};

/// The name of the day, or what else began there.
pub fn between(words: SharedString, cx: &App) -> AnyElement {
    let style = cx.style();
    let c = &style.colors;
    div()
        .w_full()
        .flex()
        .justify_center()
        .child(
            div()
                .px(px(12.))
                .py(px(4.))
                .rounded_full()
                .bg(c.subtle_hover)
                .text_caption(&style)
                .font_weight(FontWeight::MEDIUM)
                .child(words),
        )
        .into_any_element()
}
