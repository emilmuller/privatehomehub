use std::f32::consts::TAU;

use gpui_kit::component::Selectable;
use gpui_kit::prelude::*;
use gpui_kit::{
    App, ElementId, Hsla, PathBuilder, Pixels, Role, SharedString, Window, canvas, div, point, px, transparent_black,
};

use crate::{
    ActiveStyle, Icon,
    focus::KeyboardFocus,
    motion::{Warm, blend, hovered},
};

/// How far something is: a ring that closes. Unlike [`progress_ring`](crate::progress_ring) it stands still, for what
/// takes so long that nobody waits for it.
pub fn share_ring(share: f32, size: Pixels, color: Hsla) -> impl IntoElement {
    const THICK: Pixels = px(2.5);
    canvas(
        |_, _, _| {},
        move |bounds, (), window, _| {
            let middle = bounds.center();
            let radius = (bounds.size.width - THICK) / 2.;
            let mut arc = |from: f32, to: f32, color: Hsla| {
                let at = |turn: f32| {
                    let angle = turn * TAU;
                    middle + point(radius * angle.sin(), -radius * angle.cos())
                };
                let mut path = PathBuilder::stroke(THICK);
                path.move_to(at(from));
                // Half a turn at most, because there are two ways from a point to itself.
                let half = f32::midpoint(from, to);
                for end in [half, to] {
                    path.arc_to(point(radius, radius), px(0.), false, true, at(end));
                }
                if let Ok(path) = path.build() {
                    window.paint_path(path, color);
                }
            };
            arc(0., 1., color.opacity(0.28));
            // A little of it shows from the beginning.
            arc(0., share.clamp(0.04, 1.), color);
        },
    )
    .flex_none()
    .size(size)
}

/// Says that something goes on, and how far it is, as something to click for more.
#[derive(IntoElement)]
pub struct Busy {
    id: ElementId,
    name: SharedString,
    share: Option<f32>,
    open: bool,
}

impl Busy {
    pub fn new(id: impl Into<ElementId>, name: impl Into<SharedString>, share: Option<f32>) -> Self {
        Self { id: id.into(), name: name.into(), share, open: false }
    }
}

impl Selectable for Busy {
    fn selected(mut self, selected: bool) -> Self {
        self.open = selected;
        self
    }

    fn is_selected(&self) -> bool {
        self.open
    }
}

impl RenderOnce for Busy {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        let radius = style.metrics.control_radius + px(4.);
        let focus = KeyboardFocus::of(&self.id, window, cx);
        let hovered = hovered(&self.id, window, cx);
        let lit = self.open || *hovered.read(cx);
        let over = c.subtle_hover;
        let ring = match self.share {
            Some(share) => share_ring(share, px(20.), c.text).into_any_element(),
            None => Icon::Clock.size(px(20.)).text_color(c.text).into_any_element(),
        };
        div()
            .id(self.id.clone())
            .role(Role::Button)
            .aria_label(self.name)
            .relative()
            .flex()
            .items_center()
            .justify_center()
            .size(px(36.))
            .rounded(radius)
            .track_focus(&focus.handle)
            .on_hover(move |over, _, cx| {
                hovered.update(cx, |hovered, cx| {
                    *hovered = *over;
                    cx.notify();
                });
            })
            .child(ring)
            .children(focus.ring(radius, &style))
            .warm(&self.id, lit, move |this, light| this.bg(blend(transparent_black(), over, light)))
    }
}
