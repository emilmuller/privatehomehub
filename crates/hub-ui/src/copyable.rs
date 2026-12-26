use std::time::Duration;

use gpui_kit::prelude::*;
use gpui_kit::{App, ClipboardItem, ElementId, SharedString, Window, div, px};

use crate::{ActiveStyle, Button, CARD_EDGE, Icon, StyledText};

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
            .pl(CARD_EDGE)
            .pr(px(6.))
            .py(px(8.))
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
