//! A frame that somebody draws with the mouse around many things, to choose them.
//!
//! The page holds an `Option<Lasso>`, says with [`Lassoed`] what lies within an area, calls [`begin`] when the mouse is
//! pressed where nothing is, which `on_background_mouse_down` tells it, and puts [`lasso`] on top of what scrolls. Shift adds to what was chosen, Ctrl (or Cmd)
//! turns around what the frame touches, and at the top or the bottom the page scrolls along.

use std::{collections::HashSet, hash::Hash};

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, Bounds, Context, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point,
    ScrollHandle, Window, canvas, div, point, px,
};
use web_time::Instant;

use crate::ActiveStyle;

/// Less than this is a click.
const LEAST: Pixels = px(3.);
/// So close to the top or the bottom it scrolls. A window that fills the screen has nothing beyond its edge.
const NEAR: Pixels = px(28.);

#[derive(Clone, Copy, PartialEq)]
enum How {
    Only,
    Add,
    Turn,
}

pub struct Lasso<Id> {
    /// Both corners are places on what scrolls, so that they move along with it.
    from: Point<Pixels>,
    to: Point<Pixels>,
    /// On the window.
    pointer: Point<Pixels>,
    before: HashSet<Id>,
    how: How,
    scroll: ScrollHandle,
    scrolls: bool,
    drawn: bool,
}

impl<Id> Lasso<Id> {
    /// Whether it is more than a click by now.
    pub fn is_drawn(&self) -> bool {
        self.drawn
    }

    /// How far the pointer is over the top (then it is less than nothing) or the bottom. Beginning there is not enough.
    fn over(&self) -> Pixels {
        let (view, y) = (self.scroll.bounds(), self.pointer.y);
        let down = if self.to.y > self.from.y { (y - view.bottom() + NEAR).max(px(0.)) } else { px(0.) };
        let up = if self.to.y < self.from.y { (y - view.top() - NEAR).min(px(0.)) } else { px(0.) };
        down + up
    }

    fn area(&self) -> Bounds<Pixels> {
        Bounds::from_corners(
            point(self.from.x.min(self.to.x), self.from.y.min(self.to.y)),
            point(self.from.x.max(self.to.x), self.from.y.max(self.to.y)),
        )
    }
}

/// A page on which people can draw a frame.
pub trait Lassoed: Sized + 'static {
    type Id: Clone + Eq + Hash + 'static;

    fn lasso(&mut self) -> &mut Option<Lasso<Self::Id>>;

    /// What an area touches. It is measured from the upper left corner of everything that scrolls.
    fn within(&self, area: Bounds<Pixels>, window: &Window, cx: &Context<Self>) -> Vec<Self::Id>;

    fn choose(&mut self, ids: HashSet<Self::Id>, cx: &mut Context<Self>);

    /// The mouse was let go.
    fn finished(&mut self, _: &mut Context<Self>) {}
}

/// A place on the window as one on what scrolls.
pub fn on_scrolled(scroll: &ScrollHandle, at: Point<Pixels>) -> Point<Pixels> {
    at - scroll.bounds().origin - scroll.offset()
}

/// The mouse was pressed where nothing is.
pub fn begin<P: Lassoed>(
    page: &mut P,
    scroll: &ScrollHandle,
    chosen: impl IntoIterator<Item = P::Id>,
    event: &MouseDownEvent,
    cx: &mut Context<P>,
) {
    if !scroll.bounds().contains(&event.position) {
        return;
    }
    let how = match event.modifiers {
        keys if keys.secondary(cx) => How::Turn,
        keys if keys.shift => How::Add,
        _ => How::Only,
    };
    let from = on_scrolled(scroll, event.position);
    *page.lasso() = Some(Lasso {
        from,
        to: from,
        pointer: event.position,
        before: chosen.into_iter().collect(),
        how,
        scroll: scroll.clone(),
        scrolls: false,
        drawn: false,
    });
    cx.notify();
}

/// Lets go of a frame and chooses what was chosen before it. Says whether there was one.
pub fn give_up<P: Lassoed>(page: &mut P, cx: &mut Context<P>) -> bool {
    let Some(lasso) = page.lasso().take() else { return false };
    if lasso.drawn {
        page.choose(lasso.before, cx);
    }
    page.finished(cx);
    cx.notify();
    true
}

fn stretch<P: Lassoed>(page: &mut P, pointer: Point<Pixels>, window: &mut Window, cx: &mut Context<P>) {
    let Some(lasso) = page.lasso() else { return };
    lasso.pointer = pointer;
    lasso.to = on_scrolled(&lasso.scroll, pointer);
    let area = lasso.area();
    lasso.drawn |= area.size.width > LEAST || area.size.height > LEAST;
    if !lasso.drawn {
        return;
    }
    let (outside, begins) = (lasso.over() != px(0.), !lasso.scrolls);
    lasso.scrolls |= outside;
    let touched = page.within(area, window, cx);
    let Some(lasso) = page.lasso() else { return };
    let ids = choice(&lasso.before, touched, lasso.how);
    page.choose(ids, cx);
    if outside && begins {
        scroll_along(window, cx);
    }
    cx.notify();
}

fn choice<Id: Clone + Eq + Hash>(before: &HashSet<Id>, touched: Vec<Id>, how: How) -> HashSet<Id> {
    let touched: HashSet<Id> = touched.into_iter().collect();
    match how {
        How::Only => touched,
        How::Add => before | &touched,
        How::Turn => before ^ &touched,
    }
}

/// Goes on while the frame reaches over the top or the bottom, faster the further it does.
fn scroll_along<P: Lassoed>(window: &mut Window, cx: &mut Context<P>) {
    /// How far it goes in a second for each pixel that the pointer is outside, and at most.
    const FAST: f32 = 25.;
    const FASTEST: f32 = 2000.;
    let before = Instant::now();
    cx.on_next_frame(window, move |page, window, cx| {
        let Some(lasso) = page.lasso() else { return };
        let (scroll, pointer) = (lasso.scroll.clone(), lasso.pointer);
        let (offset, over) = (scroll.offset(), lasso.over());
        if over == px(0.) {
            lasso.scrolls = false;
            return;
        }
        // The screen says when, so this goes by the time. After a pause it does not jump.
        let seconds = before.elapsed().as_secs_f32().min(0.05);
        let by = (over * FAST).clamp(px(-FASTEST), px(FASTEST)) * seconds;
        let y = (offset.y - by).clamp(-scroll.max_offset().y.abs(), px(0.));
        if y != offset.y {
            scroll.set_offset(point(offset.x, y));
            stretch(page, pointer, window, cx);
        }
        scroll_along(window, cx);
    });
}

/// The frame as it is drawn. Goes on top of what scrolls and is as large as what can be seen of it.
pub fn lasso<P: Lassoed>(lasso: Option<&Lasso<P::Id>>, cx: &Context<P>) -> Option<AnyElement> {
    let lasso = lasso?;
    let accent = cx.style().colors.accent;
    let page = cx.entity();
    let follow = canvas(
        |_, _, _| {},
        move |_, (), window, _| {
            let moving = page.clone();
            let let_go = |page: &mut P, cx: &mut Context<P>| {
                *page.lasso() = None;
                page.finished(cx);
                cx.notify();
            };
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                if !phase.bubble() {
                    return;
                }
                moving.update(cx, |page, cx| match event.pressed_button {
                    Some(MouseButton::Left) => stretch(page, event.position, window, cx),
                    // It was let go outside of the window.
                    _ => let_go(page, cx),
                });
            });
            window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                if phase.capture() {
                    page.update(cx, let_go);
                }
            });
        },
    );
    let drawn = lasso.drawn.then(|| {
        let area = lasso.area();
        let at = area.origin + lasso.scroll.offset();
        div()
            .absolute()
            .left(at.x)
            .top(at.y)
            .w(area.size.width)
            .h(area.size.height)
            .rounded(px(3.))
            .border_1()
            .border_color(accent.opacity(0.8))
            .bg(accent.opacity(0.12))
    });
    let all = div().absolute().inset_0().overflow_hidden();
    Some(all.child(follow.absolute().size_full()).children(drawn).into_any_element())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shift_adds_and_ctrl_turns_around() {
        let before = HashSet::from([1, 2]);
        assert_eq!(choice(&before, vec![2, 3], How::Only), HashSet::from([2, 3]));
        assert_eq!(choice(&before, vec![2, 3], How::Add), HashSet::from([1, 2, 3]));
        assert_eq!(choice(&before, vec![2, 3], How::Turn), HashSet::from([1, 3]));
    }
}
