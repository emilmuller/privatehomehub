use gpui_kit::prelude::*;
use gpui_kit::{App, Div, SharedString, div, px};

use crate::{ActiveStyle, StyledText, pt, wide};

/// A key or code that somebody copies by hand, such as `ABCD-EFGH`. Every group has a place of its own, as it does on
/// paper, so nobody loses track. A short one has larger letters, and lines that are easy to take in.
pub fn secret_groups(secret: &str, cx: &App) -> Div {
    let style = cx.style();
    let c = &style.colors;
    let groups: Vec<&str> =
        secret.split(|c: char| c == '-' || c.is_whitespace()).filter(|group| !group.is_empty()).collect();
    let (beside, width, size) = if groups.len() > 6 { (7., 68., 16.) } else { (3., 110., 18.) };
    let (width, gap) = (wide(width), px(8.));
    let groups = groups.into_iter().map(|group| {
        div()
            .w(width)
            .py(px(7.))
            .flex()
            .justify_center()
            .rounded(px(9.))
            .bg(c.control)
            .border_1()
            .border_color(c.control_border)
            .font_family(style.mono_font.clone())
            .text_as_large_as(pt(size))
            .child(SharedString::from(group.to_owned()))
    });
    div().flex().flex_wrap().max_w(width * beside + gap * (beside - 1.)).gap(gap).children(groups)
}
