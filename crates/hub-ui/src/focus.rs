use std::{cell::Cell, rc::Rc};

use gpui_kit::prelude::*;
use gpui_kit::{
    AnimationElement, AnimationExt as _, App, Bounds, BoxShadow, Context, Div, ElementId, FocusHandle, Hsla, Pixels,
    PlatformInput, Point, Role, ScrollDelta, ScrollEvent, SharedString, Stateful, Window, canvas, div, point, px,
};

use crate::{
    ActiveStyle, Style,
    choose::{is_for_menu, right_click},
    motion::{FOCUS, Moves as _},
};

/// How wide the ring around a control is.
const RING: Pixels = px(3.5);

/// Where the keyboard is. Lets a control show it with a ring, which takes a layer of its own: anything drawn behind a
/// control shines through, because most controls are translucent.
pub struct KeyboardFocus {
    pub handle: FocusHandle,
    visible: bool,
    /// The keyboard has just come here.
    is_new: bool,
}

/// What is kept of a control from one frame to the next.
struct Known {
    handle: FocusHandle,
    was_visible: bool,
}

impl KeyboardFocus {
    /// For the control with this id. Pass the handle on with `track_focus`.
    pub fn of(id: &ElementId, window: &mut Window, cx: &mut App) -> Self {
        let id = ElementId::from((id.clone(), "focus"));
        let known = window.use_keyed_state(id, cx, |_, cx: &mut Context<Known>| Known {
            handle: cx.focus_handle(),
            was_visible: false,
        });
        let Known { handle, was_visible } = known.read(cx);
        let (handle, was_visible) = (handle.clone().tab_stop(true).tab_index(0), *was_visible);
        let visible = handle.is_focused(window) && window.last_input_was_keyboard();
        if visible != was_visible {
            known.update(cx, |known, _| known.was_visible = visible);
        }
        Self { handle, visible, is_new: visible && !was_visible }
    }

    /// The last child of the control, which must be `relative` and must not cut off its children.
    pub fn ring(&self, radius: Pixels, style: &Style) -> Option<impl IntoElement + use<>> {
        let ring = || closes_in("focus-ring", radius, style.colors.focus_outer.opacity(0.6));
        self.visible
            .then(|| div().absolute().inset_0().child(ring()).when(self.is_new, |this| this.child(come_into_view())))
    }
}

/// Scrolls what surrounds the control so far that it can be seen.
fn come_into_view() -> impl IntoElement {
    const AIR: Pixels = px(24.);
    let look = |bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App| {
        // What cuts it off is what it scrolls in.
        let seen = window.content_mask().bounds;
        let above = seen.top() + AIR - bounds.top();
        let below = bounds.bottom() + AIR - seen.bottom();
        let distance = if above > px(0.) {
            above
        } else if below > px(0.) {
            -below
        } else {
            return;
        };
        scroll_by(distance, seen.center(), window, cx);
    };
    canvas(look, |_, (), _, _| {}).absolute().inset_0()
}

/// Moves what is at `position` down by `distance`, or up, as the wheel of a mouse does.
pub(crate) fn scroll_by(distance: Pixels, position: Point<Pixels>, window: &mut Window, cx: &mut App) {
    let delta = ScrollDelta::Pixels(point(px(0.), distance));
    let event = ScrollEvent { position, delta, ..Default::default() };
    window.defer(cx, move |window, cx| {
        window.dispatch_event(PlatformInput::Scroll(event), cx);
    });
}

/// The ring around something with corners of `radius`. Once, when it's new, it closes in from further away, so that people
/// see where the keyboard went.
fn closes_in(id: impl Into<ElementId>, radius: Pixels, color: Hsla) -> AnimationElement<Div> {
    const FROM: f32 = 7.;
    div().absolute().border(RING).border_color(color).with_animation(id, FOCUS.animation(), move |this, t| {
        let reach = RING + px(1. + FROM * (1. - t));
        this.inset(-reach).rounded(radius + reach - px(1.)).opacity(t)
    })
}

/// The light around a field that somebody types in, as the last child of it. The field has corners of `radius` and a
/// border.
pub(crate) fn field_ring(id: impl Into<ElementId>, radius: Pixels, line: Hsla) -> AnimationElement<Div> {
    closes_in(id, radius, line.opacity(0.24))
}

/// For everything that can be clicked and is not one of the controls here, such as the rows of a list and photos.
pub trait Reachable {
    /// Lets people get here with Tab and press it with Enter or Space. The menu key does the same as a right click. Call
    /// it once, after everything about its look.
    ///
    /// A list that people go through with the arrow keys is a single stop instead, so its rows do without this.
    fn reachable(self, cx: &App) -> Self;

    /// Announces it to screen readers as a button that is called `name`, and lets people get here with Tab. Whatever has
    /// an `on_click` needs this, unless it is a control or the row of a list, which have it already.
    fn as_button(self, name: impl Into<SharedString>, cx: &App) -> Self;

    /// The same without Tab, for one of very many, such as the days of a month, and for what a button beside it does as
    /// well.
    fn announced(self, name: impl Into<SharedString>) -> Self;
}

impl Reachable for Stateful<Div> {
    fn reachable(self, cx: &App) -> Self {
        let rings = rings(&cx.style());
        let spot = Rc::new(Cell::new(Bounds::default()));
        let on = spot.clone();
        self.tab_index(0)
            .focus_visible(move |this| this.shadow(rings))
            .on_key_down(move |event, window, cx| {
                if is_for_menu(&event.keystroke) {
                    cx.stop_propagation();
                    right_click(on.get(), window, cx);
                }
            })
            .child(canvas(move |bounds, _, _| spot.set(bounds), |_, (), _, _| {}).absolute().inset_0())
    }

    fn as_button(self, name: impl Into<SharedString>, cx: &App) -> Self {
        self.announced(name).reachable(cx)
    }

    fn announced(self, name: impl Into<SharedString>) -> Self {
        self.role(Role::Button).aria_label(name)
    }
}

/// The ring inside of something, where one around it would be cut off or lie on what is next to it.
pub(crate) fn rings(style: &Style) -> Vec<BoxShadow> {
    let ring = |color: Hsla, width: f32| BoxShadow::new(px(0.), px(0.), color).spread_radius(px(width)).inset();
    // The last one lies on top, and both begin at the edge.
    vec![ring(style.colors.focus_inner, 3.), ring(style.colors.focus_outer, 2.)]
}

/// The same ring as the last child of something that is covered by a picture. Its parent must be `relative`.
pub fn ring_inside(radius: Pixels, cx: &App) -> impl IntoElement + use<> {
    let c = &cx.style().colors;
    div()
        .absolute()
        .inset_0()
        .rounded(radius)
        .border_2()
        .border_color(c.focus_outer)
        .child(div().size_full().rounded((radius - px(2.)).max(px(0.))).border_1().border_color(c.focus_inner))
}
