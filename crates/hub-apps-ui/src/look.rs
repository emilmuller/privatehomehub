//! How apps and what they may do look, wherever they appear.

use gpui_kit::prelude::*;
use gpui_kit::{App, div, px};
use hub_client::protocol::apps::{Access, Allowed, AreaInfo};
use hub_ui::{ActiveStyle, Icon, StyledText};

pub fn icon_of(area: &str) -> Icon {
    match area {
        "calendar" => Icon::Calendar,
        "files" => Icon::Photos,
        "ai" => Icon::Assistant,
        "people" => Icon::People,
        _ => Icon::Link,
    }
}

/// What an app may do, as a line of small labels.
pub fn permissions(allowed: &Allowed, areas: &[AreaInfo], cx: &App) -> impl IntoElement + use<> {
    let known = areas.iter().filter_map(|area| Some((area, allowed.areas.get(&area.id)?)));
    let labels = known.map(|(area, access)| {
        let words = match (access, area.can_write) {
            (Access::Write, _) => format!("{}: can edit", area.name),
            (Access::Read, true) => format!("{}: read-only", area.name),
            (Access::Read, false) => area.name.clone(),
        };
        label(icon_of(&area.id), words, cx).into_any_element()
    });
    let private = allowed.private.then(|| label(Icon::Lock, "Private items".into(), cx).into_any_element());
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
