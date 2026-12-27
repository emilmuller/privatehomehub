//! Edges that people pull, to make what is beside them wider or narrower.
//!
//! The mouse moves several times between two frames, while the edge stays where it was drawn last. So a new width never
//! comes from how far away from the edge the pointer is, but from how far it has gone since the button went down.

use gpui_kit::prelude::*;
use gpui_kit::{
    App, Context, CursorStyle, DragMoveEvent, ElementId, Empty, Global, MouseButton, Pixels, SharedString, Stateful,
    Window, div, px,
};

use crate::{ActiveStyle, Edge};

/// How far an edge can be taken from. Only the line in its middle is visible.
const WIDE: f32 = 8.;

/// The edge under the button that is down.
struct Held {
    edge: ElementId,
    at: Pixels,
    /// How wide it was when the button went down.
    width: f32,
}

#[derive(Default)]
struct Pulls {
    held: Option<Held>,
    count: usize,
}

impl Global for Pulls {}

/// Another number after each pull. What has settled for one width has to settle again.
pub(crate) fn pulls(cx: &App) -> usize {
    cx.try_global::<Pulls>().map_or(0, |pulls| pulls.count)
}

/// The edge that is being pulled in one of the windows.
pub fn pulled(cx: &App) -> Option<&ElementId> {
    cx.try_global::<Pulls>()?.held.as_ref().map(|held| &held.edge)
}

/// Lets go of the edge for whoever pulls it, because what it belongs to goes away. Says how wide that was before.
pub(crate) fn stop_pulling(cx: &mut App) -> Option<f32> {
    Some(cx.default_global::<Pulls>().held.take()?.width)
}

fn wanted(held: &Held, at: Pixels, stands: Edge) -> f32 {
    let gone = (at - held.at).as_f32();
    match stands {
        Edge::Left => held.width + gone,
        Edge::Right => held.width - gone,
    }
}

struct Pulled(ElementId);

/// So that nothing is shown under the pointer.
impl Render for Pulled {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

/// An edge on the left of what it is in, for something that stands on this side of it and is `width` wide now. `on_pull`
/// gets how wide people want that, or None after a double click, for its usual width.
///
/// Half of it lies on what is beside it, so it has to come after that. What is pressed there would mean both otherwise.
pub fn pull_edge(
    id: impl Into<ElementId>,
    stands: Edge,
    width: f32,
    on_pull: impl Fn(Option<f32>, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Stateful<gpui_kit::Div> {
    let id = id.into();
    let is_held = pulled(cx) == Some(&id);
    let group = SharedString::from(format!("edge {id}"));
    let accent = cx.style().colors.accent;
    let line = div()
        .h_full()
        .w(px(2.))
        .mx(px((WIDE - 2.) / 2.))
        .when(is_held, |this| this.bg(accent))
        .group_hover(group.clone(), |this| this.bg(accent.opacity(0.7)));
    let let_go = |window: &mut Window, cx: &mut App| {
        if cx.default_global::<Pulls>().held.take().is_some() {
            window.draw_changed();
        }
    };
    let (taken, moved) = (id.clone(), id.clone());
    let on_pull = std::rc::Rc::new(on_pull);
    let back = on_pull.clone();
    div()
        .id(id.clone())
        .group(group)
        .absolute()
        .top_0()
        .bottom_0()
        .w(px(WIDE))
        .left(px(-WIDE / 2.))
        .cursor(CursorStyle::ResizeLeftRight)
        .occlude()
        .child(line)
        .on_mouse_down(MouseButton::Left, move |event, window, cx| {
            let held = Held { edge: taken.clone(), at: event.position.x, width };
            cx.default_global::<Pulls>().held = Some(held);
            window.draw_changed();
        })
        .on_mouse_up(MouseButton::Left, move |_, window, cx| let_go(window, cx))
        .on_mouse_up_out(MouseButton::Left, move |_, window, cx| let_go(window, cx))
        .on_drag(Pulled(id), |_, _, _, cx| cx.new(|_| Pulled("pulled".into())))
        .on_drag_move(move |event: &DragMoveEvent<Pulled>, window, cx| {
            if event.drag(cx).0 != moved {
                return;
            }
            let pulls = cx.default_global::<Pulls>();
            let Some(held) = &pulls.held else { return };
            let wanted = wanted(held, event.event.position.x, stands);
            pulls.count += 1;
            on_pull(Some(wanted), window, cx);
            window.draw_changed();
        })
        .on_click(move |event, window, cx| {
            cx.stop_propagation();
            if event.click_count() == 2 {
                cx.default_global::<Pulls>().count += 1;
                back(None, window, cx);
                window.draw_changed();
            }
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_edge_follows_the_pointer_and_does_not_add_up() {
        let held = |width| Held { edge: "side".into(), at: px(235.), width };
        // Several moves before anything is drawn again.
        let widths = [240., 250., 262.].map(|at| wanted(&held(235.), px(at), Edge::Left));
        assert_eq!(widths, [240., 250., 262.]);
        assert_eq!(wanted(&held(300.), px(205.), Edge::Right), 330.);
    }
}
