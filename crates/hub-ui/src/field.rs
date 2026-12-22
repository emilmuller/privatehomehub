use gpui_kit::component::input::{Input, InputContentType, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{App, Entity, Focusable, SharedString, Window, div, px};

use crate::{ActiveStyle, Icon, Platform, StyledText, focus::ring};

/// A text field with its label, and a hint or an error under it.
#[derive(IntoElement)]
pub struct Field {
    state: Entity<InputState>,
    label: SharedString,
    hint: Option<SharedString>,
    error: Option<SharedString>,
    icon: Option<Icon>,
    content_type: Option<InputContentType>,
    password: bool,
    disabled: bool,
}

impl Field {
    pub fn new(state: &Entity<InputState>, label: impl Into<SharedString>) -> Self {
        Self {
            state: state.clone(),
            label: label.into(),
            hint: None,
            error: None,
            icon: None,
            content_type: None,
            password: false,
            disabled: false,
        }
    }

    pub fn hint(mut self, hint: impl Into<SharedString>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    /// Shown instead of the hint.
    pub fn error(mut self, error: Option<impl Into<SharedString>>) -> Self {
        self.error = error.map(Into::into);
        self
    }

    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn content_type(mut self, content_type: InputContentType) -> Self {
        self.content_type = Some(content_type);
        self
    }

    /// Adds the button that shows what was typed. The state must be made with `masked(true)`.
    pub fn password(mut self) -> Self {
        self.password = true;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl RenderOnce for Field {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        let focused = self.state.focus_handle(cx).is_focused(window) && !self.disabled;
        let failed = self.error.is_some();
        let fluent = style.platform == Platform::Windows;
        let height = style.metrics.control_height + px(4.);
        let state = self.state.clone();

        // On Windows a line under the text says where you are typing. Elsewhere it is a ring around the field.
        let line = match (failed, focused) {
            (true, _) => c.critical,
            (false, true) => c.accent,
            (false, false) => c.field_edge,
        };

        let input = Input::new(&self.state)
            .appearance(false)
            .bordered(false)
            .focus_bordered(false)
            .aria_label(self.label.clone())
            .disabled(self.disabled)
            .when(self.password, |this| this.mask_toggle())
            .when_some(self.content_type, |this, kind| this.content_type(kind))
            .px(px(0.))
            .py(px(0.))
            .text_size(style.metrics.body)
            .line_height(px(20.));

        let control = div()
            .id(("field", self.state.entity_id()))
            .relative()
            .flex()
            .items_center()
            .gap(px(10.))
            .h(height)
            .w_full()
            .px(px(11.))
            .overflow_hidden()
            .rounded(style.metrics.control_radius)
            .border_1()
            .border_color(if fluent { c.control_border } else { line })
            .bg(if focused { c.field_focused } else { c.field })
            .when(!focused && !self.disabled, |this| this.hover(|this| this.bg(c.control_hover)))
            .text_body(&style)
            .on_click(move |_, window, cx| state.update(cx, |state, cx| state.focus(window, cx)))
            .children(self.icon.map(|icon| icon.size(px(16.)).text_color(c.text_secondary)))
            .child(div().flex().items_center().flex_1().min_w_0().h_full().child(input))
            .when(fluent, |this| {
                this.child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .bottom_0()
                        .h(if focused || failed { px(2.) } else { px(1.) })
                        .bg(line),
                )
            });

        div()
            .flex()
            .flex_col()
            .w_full()
            .gap(px(6.))
            .child(
                div().text_body(&style).when(self.disabled, |this| this.text_color(c.text_disabled)).child(self.label),
            )
            .child(
                div()
                    .rounded(style.metrics.control_radius)
                    .relative()
                    .child(control)
                    .when(focused && !fluent, |this| this.child(ring(style.metrics.control_radius, &style))),
            )
            .map(|this| match (self.error, self.hint) {
                (Some(error), _) => this.child(
                    div()
                        .flex()
                        .gap(px(6.))
                        .text_caption(&style)
                        .text_color(c.critical)
                        .child(Icon::Error.size(px(14.)).mt(px(1.)))
                        .child(div().flex_1().min_w_0().child(error)),
                ),
                (None, Some(hint)) => this.child(div().text_caption(&style).child(hint)),
                (None, None) => this,
            })
    }
}
