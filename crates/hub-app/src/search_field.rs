//! The one field for everything: what somebody types there is found, added, or asked. It opens as a small window over
//! whatever they do, and pages only show the way to it, so nobody has to learn what a field of its own understands.

use gpui_kit::prelude::*;
use gpui_kit::{App, Global, Role, div, px};
use hub_ui::{ActiveStyle, Icon, OnGlass, Reachable, StyledText, capsule, shortcut};

/// Opens it. The app sets this.
pub struct OpenSearch(pub fn(&mut App));

impl Global for OpenSearch {}

/// What stands in it while it's empty.
pub const SEARCH_ADD_ASK: &str = "Search, add or ask";

/// Looks like the field, for a toolbar or the top of a list, and opens it.
pub fn search_field(cx: &App) -> impl IntoElement + use<> {
    let style = cx.style();
    let c = &style.colors;
    let height = style.metrics.tool_height;
    div()
        .id("search-add-ask")
        .role(Role::Button)
        .aria_label(SEARCH_ADD_ASK)
        .flex()
        .items_center()
        .gap(px(8.))
        .min_w_0()
        .h(height)
        .px(px(12.))
        .rounded(height / 2.)
        .on_glass(capsule(height / 2.))
        .text_body(&style)
        .text_color(c.text_secondary)
        .hover(|this| this.bg(c.subtle_hover))
        .active(|this| this.bg(c.subtle_pressed))
        .reachable(cx)
        .on_click(|_, _, cx| {
            if let Some(OpenSearch(open)) = cx.try_global::<OpenSearch>() {
                open(cx);
            }
        })
        .child(Icon::Search.size(px(14.)).flex_none())
        .child(div().flex_1().min_w_0().truncate().child(SEARCH_ADD_ASK))
        .child(div().flex_none().text_caption(&style).text_color(c.text_tertiary).child(shortcut("Ctrl+K")))
}
