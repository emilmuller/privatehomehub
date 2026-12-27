use gpui_kit::prelude::*;
use gpui_kit::{App, Div, SharedString, div, px};

use crate::{ActiveStyle, StyledText, pt, wide};

/// A key or code that somebody copies by hand, such as `ABCD-EFGH`. Every group has a place of its own, as it does on
/// paper, so nobody loses track. At most seven of them are beside each other.
pub fn secret_groups(secret: &str, cx: &App) -> Div {
    let style = cx.style();
    let c = &style.colors;
    let (width, gap) = (wide(68.), px(8.));
    let groups = secret.split(|c: char| c == '-' || c.is_whitespace()).filter(|group| !group.is_empty());
    let groups = groups.map(|group| {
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
            .text_as_large_as(pt(16.))
            .child(SharedString::from(group.to_owned()))
    });
    div().flex().flex_wrap().max_w(width * 7. + gap * 6.).gap(gap).children(groups)
}
