//! How apps and what they may do look, wherever they appear.

use gpui_kit::prelude::*;
use gpui_kit::{
    App, BoxShadow, FontWeight, Pixels, div, linear_color_stop, linear_gradient, px, white,
};
use hub_client::protocol::apps::{Access, Allowed, AreaInfo};
use hub_ui::{ActiveStyle, Icon, StyledText, colors_of};

/// An app as a rounded tile with its first letter. The same name always gets the same colour.
pub fn tile(name: &str, size: Pixels, cx: &App) -> impl IntoElement + use<> {
    let (light, deep) = colors_of(name);
    let letter: String = name.chars().find(|c| c.is_alphanumeric()).into_iter().flat_map(char::to_uppercase).collect();
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(size)
        .rounded(size * 0.26)
        .bg(linear_gradient(150., linear_color_stop(light, 0.), linear_color_stop(deep, 1.)))
        .shadow(vec![BoxShadow::new(px(0.), px(1.), white().opacity(0.35)).inset()])
        .font_family(cx.style().text_font.clone())
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(size * 0.48)
        .line_height(size)
        .text_color(white())
        .child(letter)
}

pub fn icon_of(area: &str) -> Icon {
    match area {
        "calendar" => Icon::Calendar,
        "files" => Icon::Photos,
        "ai" => Icon::Sparkle,
        "people" => Icon::People,
        _ => Icon::Link,
    }
}

/// What an app may do, as a line of small labels.
pub fn permissions(allowed: &Allowed, areas: &[AreaInfo], cx: &App) -> impl IntoElement + use<> {
    let known = areas.iter().filter_map(|area| Some((area, allowed.areas.get(&area.id)?)));
    let labels = known.map(|(area, access)| {
        let words = match (access, area.can_write) {
            (Access::Write, _) => format!("{}, can change", area.name),
            (Access::Read, true) => format!("{}, only looks", area.name),
            (Access::Read, false) => area.name.clone(),
        };
        label(icon_of(&area.id), words, cx).into_any_element()
    });
    let private = allowed.private.then(|| label(Icon::Lock, "Also what only you see".into(), cx).into_any_element());
    div().flex().flex_wrap().gap(px(6.)).children(labels.chain(private).collect::<Vec<_>>())
}

fn label(icon: Icon, words: String, cx: &App) -> impl IntoElement + use<> {
    let style = cx.style();
    div()
        .flex()
        .items_center()
        .gap(px(6.))
        .h(px(24.))
        .px(px(9.))
        .rounded_full()
        .bg(style.colors.subtle_hover)
        .text_caption(&style)
        .child(icon.size(px(12.)))
        .child(words)
}
