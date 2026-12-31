use gpui_kit::prelude::*;
use gpui_kit::{App, SharedString, div, px};

use crate::{ActiveStyle, StyledText};

/// What people do one after the other, numbered.
pub fn steps(steps: &[&'static str], cx: &App) -> impl IntoElement {
    let style = cx.style();
    let c = &style.colors;
    let rows = steps.iter().enumerate().map(|(index, step)| {
        let number = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(26.))
            .rounded_full()
            .bg(c.selected)
            .text_strong(&style)
            .text_color(c.accent_text)
            .child(SharedString::from((index + 1).to_string()));
        div()
            .flex()
            .gap(px(14.))
            .child(number)
            .child(div().flex_1().min_w_0().pt(px(3.)).text_body(&style).child(*step))
    });
    div().flex().flex_col().gap(px(12.)).children(rows.collect::<Vec<_>>())
}
