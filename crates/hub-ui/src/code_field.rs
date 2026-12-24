use std::time::Duration;

use gpui_kit::component::input::OtpState;
use gpui_kit::prelude::*;
use gpui_kit::{
    Animation, AnimationExt, App, ClickEvent, ElementId, Entity, Focusable, MouseDownEvent, Pixels, SharedString,
    Window, div, px,
};

use crate::{
    ActiveStyle, Icon, StyledText,
    motion::{Late, Rise, Warm, blend},
};

const BOX: (Pixels, Pixels) = (px(54.), px(62.));

/// A box for every digit of a short code. It goes on by itself after the last one, so it needs no button.
#[derive(IntoElement)]
pub struct CodeField {
    state: Entity<OtpState>,
    label: SharedString,
    error: Option<SharedString>,
    /// How often it was wrong, because it shakes its head every time.
    wrong: usize,
    busy: bool,
}

impl CodeField {
    /// The label is only for screen readers.
    pub fn new(state: &Entity<OtpState>, label: impl Into<SharedString>) -> Self {
        Self { state: state.clone(), label: label.into(), error: None, wrong: 0, busy: false }
    }

    /// Shown under it. `wrong` is how often there was one.
    pub fn error(mut self, error: Option<impl Into<SharedString>>, wrong: usize) -> Self {
        self.error = error.map(Into::into);
        self.wrong = wrong;
        self
    }

    pub fn busy(mut self, busy: bool) -> Self {
        self.busy = busy;
        self
    }
}

impl RenderOnce for CodeField {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let style = cx.style();
        let c = style.colors.clone();
        let state = self.state.read(cx);
        let focus = state.focus_handle(cx);
        let is_focused = focus.is_focused(window) && !self.busy;
        let (filled, len, blinks) = (state.value().chars().count(), state.len(), state.cursor_visible(cx));
        let (failed, id) = (self.error.is_some(), self.state.entity_id());
        let line = if failed { c.critical } else { c.accent };

        let boxes = (0..len).map(|at| {
            let is_next = is_focused && at == filled.min(len - 1);
            let id = ElementId::from((SharedString::from(format!("digit-{id}")), at));
            let radius = style.metrics.control_radius;
            let (rest, lit) = ((c.field, c.field_edge), (c.field_focused, line));
            let inside = if at < filled {
                let dot = div().size(px(12.)).rounded_full().bg(c.text);
                Some(dot.rise_for(Duration::from_millis(90), 3., ("dot", at), 0).into_any_element())
            } else {
                (is_next && blinks).then(|| div().w(px(1.5)).h(px(24.)).bg(c.accent).into_any_element())
            };
            div()
                .relative()
                .flex()
                .items_center()
                .justify_center()
                .w(BOX.0)
                .h(BOX.1)
                .rounded(radius)
                .border_1()
                .children(inside)
                .warm(&id, is_next || failed, move |this, t| {
                    let spill = px(3.5 * t);
                    this.bg(blend(rest.0, lit.0, t)).border_color(blend(rest.1, lit.1, t)).when(t > 0.01, |this| {
                        this.child(
                            div()
                                .absolute()
                                .inset(-spill - px(1.))
                                .rounded(radius + spill)
                                .border(spill)
                                .border_color(line.opacity(0.24 * t)),
                        )
                    })
                })
        });
        let boxes = div().flex().gap(px(10.)).children(boxes);
        let boxes = match self.wrong {
            _ if !failed => boxes.into_any_element(),
            wrong => boxes
                .relative()
                .with_animation(("wrong", wrong), Animation::new(Duration::from_millis(340)), |this, t| {
                    this.left(px(9. * (1. - t).powi(2) * (t * std::f32::consts::TAU * 2.5).sin()))
                })
                .into_any_element(),
        };
        let words = self.error.map(|error| {
            div()
                .flex()
                .gap(px(6.))
                .text_caption(&style)
                .text_color(c.critical)
                .child(Icon::Error.size(px(14.)).mt(px(1.)))
                .child(div().flex_1().min_w_0().child(error))
        });
        let input = gpui_kit::base::OtpInput::new(&self.state).disabled(self.busy).child(boxes);
        let click = {
            let focus = focus.clone();
            move |_: &ClickEvent, window: &mut Window, cx: &mut App| focus.focus(window, cx)
        };
        // Typing goes on after a click beside it. There is nothing else to type where it is.
        let beside = move |_: &MouseDownEvent, window: &mut Window, cx: &mut App| {
            let focus = focus.clone();
            window.defer(cx, move |window, cx| focus.focus(window, cx));
        };
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(div().id(("code", id)).aria_label(self.label).on_click(click).on_mouse_down_out(beside).child(
                if self.busy {
                    div().child(input).late("busy", |this, t| this.opacity(1. - 0.55 * t)).into_any_element()
                } else {
                    input.into_any_element()
                },
            ))
            // There is always room for them, so that nothing moves away from somebody who tries again.
            .child(div().h(px(20.)).children(words))
    }
}
