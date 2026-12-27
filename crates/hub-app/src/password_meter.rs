use gpui_kit::prelude::*;
use gpui_kit::{App, div, px};
use hub_client::Strength;
use hub_ui::{ActiveStyle, StyledText};

/// Four bars that fill up as the password gets better.
pub fn password_meter(strength: Strength, cx: &App) -> impl IntoElement {
    let style = cx.style();
    let c = &style.colors;
    let color = match strength {
        Strength::Weak => c.critical,
        Strength::Fair => c.waiting_text,
        Strength::Good | Strength::Strong => c.text_secondary,
    };
    let filled = strength as usize + 1;
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(div().flex().gap(px(4.)).children(
            (0..4).map(|i| div().flex_1().h(px(3.)).rounded_full().bg(if i < filled { color } else { c.divider })),
        ))
        .child(div().text_caption(&style).child(strength.words()))
}
