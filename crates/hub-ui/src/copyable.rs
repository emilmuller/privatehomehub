use std::time::Duration;

use gpui_kit::prelude::*;
use gpui_kit::{App, ClipboardItem, ElementId, SharedString, Window, div, px};

use crate::{ActiveStyle, Button, CARD_EDGE, Icon, StyledText};

/// How long the button says that it has copied.
const COPIED: Duration = Duration::from_secs(2);

/// Copies this text, and says so with a check mark.
#[derive(IntoElement)]
pub struct CopyButton {
    id: ElementId,
    hint: SharedString,
    value: SharedString,
    is_small: bool,
}

impl CopyButton {
    /// `hint` is for the pointer, such as “Copy password”.
    pub fn new(id: impl Into<ElementId>, hint: impl Into<SharedString>, value: impl Into<SharedString>) -> Self {
        Self { id: id.into(), hint: hint.into(), value: value.into(), is_small: false }
    }

    pub fn small(self) -> Self {
        Self { is_small: true, ..self }
    }
}

impl RenderOnce for CopyButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let copied = window.use_keyed_state((self.id.clone(), "copied"), cx, |_, _| false);
        let icon = if *copied.read(cx) { Icon::Check } else { Icon::Copy };
        let button = Button::icon_only((self.id, "copy"), icon, self.hint);
        let button = if self.is_small { button.small() } else { button };
        button.on_click(move |_, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(self.value.to_string()));
            copied.update(cx, |copied, cx| {
                *copied = true;
                cx.notify();
                cx.spawn(async move |copied, cx| {
                    cx.background_executor().timer(COPIED).await;
                    copied.update(cx, |copied, cx| {
                        *copied = false;
                        cx.notify();
                    })
                })
                .detach();
            });
        })
    }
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
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let style = cx.style();
        let copy = CopyButton::new(self.id, format!("Copy {}", self.label.to_lowercase()), self.value.clone());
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
            .child(copy)
    }
}
