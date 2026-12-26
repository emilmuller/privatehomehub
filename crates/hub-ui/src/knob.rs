//! The knob of a switch or a slider. While somebody holds it, it turns to glass and gets larger, as on a Mac.

use gpui_kit::prelude::*;
use gpui_kit::{App, Div, ElementId, Entity, MouseButton, Pixels, Pose, Size, Window, div, posed, px, white};

use crate::{
    OnGlass,
    glass::glass,
    motion::{KNOB, PRESS},
};

/// Whether somebody holds the control with this id.
pub(crate) fn held(id: &ElementId, window: &mut Window, cx: &mut App) -> Entity<bool> {
    window.use_keyed_state(ElementId::from((id.clone(), "held")), cx, |_, _| false)
}

pub(crate) trait Holds: InteractiveElement + Sized {
    /// Keeps track of that.
    fn holds(self, held: &Entity<bool>) -> Self {
        let set = |to: bool| {
            let held = held.clone();
            move |cx: &mut App| {
                if *held.read(cx) != to {
                    held.update(cx, |held, cx| {
                        *held = to;
                        cx.notify();
                    });
                }
            }
        };
        let (press, let_go, let_go_elsewhere) = (set(true), set(false), set(false));
        self.on_mouse_down(MouseButton::Left, move |_, _, cx| press(cx))
            .on_mouse_up(MouseButton::Left, move |_, _, cx| let_go(cx))
            .on_mouse_up_out(MouseButton::Left, move |_, _, cx| let_go_elsewhere(cx))
    }
}

impl<E: InteractiveElement> Holds for E {}

/// The glass is `grows` times as large as the knob. `at` is how far the knob is to the right of where it was laid out, and
/// `then` how far it is once somebody lets go.
pub(crate) fn knob(size: Size<Pixels>, grows: f32, is_held: bool, at: Pixels, then: Pixels) -> Div {
    let glide = if is_held { PRESS } else { KNOB };
    let there = Pose::REST.moved(at, px(0.));
    let solid = div().size_full().rounded_full().bg(white()).shadow_sm();
    let solid = posed("solid", solid).at(if is_held { there.scaled(grows).faded(0.) } else { there }, glide);
    let lens = is_held.then(|| {
        let beyond = |side: Pixels| side * ((1. - grows) / 2.);
        let glass = glass(size.height * (grows / 2.)).clear().high(0.6);
        let lens = div()
            .on_glass(glass)
            .absolute()
            .left(beyond(size.width))
            .right(beyond(size.width))
            .top(beyond(size.height))
            .bottom(beyond(size.height));
        let small = |at: Pixels| Pose::AWAY.scaled(1. / grows).moved(at, px(0.));
        posed("lens", lens).at(there, PRESS).comes(small(at), PRESS).goes(small(then), KNOB)
    });
    div().relative().w(size.width).h(size.height).child(solid).children(lens)
}
