//! How apps and what they may do look, wherever they appear.

use std::time::Duration;

use gpui_kit::prelude::*;
use gpui_kit::{
    App, ClipboardItem, ElementId, FontWeight, Hsla, Pixels, SharedString, Window, div, linear_color_stop,
    linear_gradient, px, white,
};
use hub_client::protocol::apps::{Access, Allowed, AreaInfo};
use hub_ui::{ActiveStyle, Button, Icon, StyledText};

/// An app as a rounded tile with its first letter. The same name always gets the same colour.
pub fn tile(name: &str, size: Pixels, cx: &App) -> impl IntoElement + use<> {
    let number = name.to_lowercase().chars().fold(11_u32, |hash, c| hash.wrapping_mul(33).wrapping_add(c as u32));
    let hue = (number % 360) as f32 / 360.0;
    let shade = |turn: f32, lightness| Hsla { h: (hue + turn).fract(), s: 0.58, l: lightness, a: 1.0 };
    let letter: String = name.chars().find(|c| c.is_alphanumeric()).into_iter().flat_map(char::to_uppercase).collect();
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(size)
        .rounded(size * 0.26)
        .bg(linear_gradient(160., linear_color_stop(shade(0., 0.6), 0.), linear_color_stop(shade(0.08, 0.44), 1.)))
        .font_family(cx.style().display_font.clone())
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
        "assistant" => Icon::Sparkle,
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

/// Something to type or paste into another program, with a button to copy it.
#[derive(IntoElement)]
pub struct Copyable {
    id: ElementId,
    label: SharedString,
    value: SharedString,
}

impl Copyable {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>, value: impl Into<SharedString>) -> Self {
        Self { id: id.into(), label: label.into(), value: value.into() }
    }
}

impl RenderOnce for Copyable {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let style = cx.style();
        let copied = window.use_keyed_state((self.id.clone(), "copied"), cx, |_, _| false);
        let is_copied = *copied.read(cx);
        let value = self.value.clone();
        let button = Button::icon_only(
            (self.id, "copy"),
            if is_copied { Icon::Check } else { Icon::Copy },
            format!("Copy {}", self.label.to_lowercase()),
        );
        let copy = move |_: &gpui_kit::ClickEvent, _: &mut Window, cx: &mut App| {
            cx.write_to_clipboard(ClipboardItem::new_string(value.to_string()));
            copied.update(cx, |copied, cx| {
                *copied = true;
                cx.notify();
                cx.spawn(async move |copied, cx| {
                    cx.background_executor().timer(Duration::from_secs(2)).await;
                    copied.update(cx, |copied, cx| {
                        *copied = false;
                        cx.notify();
                    })
                })
                .detach();
            });
        };
        div()
            .flex()
            .items_center()
            .gap(px(12.))
            .pl(px(14.))
            .pr(px(6.))
            .min_h(px(52.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(div().text_caption(&style).child(self.label))
                    .child(div().text_body(&style).truncate().font_family(style.mono_font.clone()).child(self.value)),
            )
            .child(button.on_click(copy))
    }
}
