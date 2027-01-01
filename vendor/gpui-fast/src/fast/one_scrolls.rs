// Added for Private Home Hub.
//! One thing scrolls at a time.
//!
//! In gpui, everything at the pointer that can scroll hears of each step of the wheel, and each decides for itself. A box in
//! a page moved together with the page, and a box in a chat only got what the chat left over, which is nothing until the
//! chat is at its end. Here, one of them gets the step, as in a browser:
//!
//! - It's the innermost one that can go on in this direction. One that only goes sideways takes a wheel that turns up and
//!   down if nothing at the pointer goes up and down.
//! - It keeps the wheel until that has rested for a moment, the pointer is somewhere else or another key is held. So a page
//!   doesn't stop because a box in it came under the pointer, and doesn't jump away when the box is at its end.
//! - If something else takes the wheel, such as a long text that somebody writes, what is behind that waits just as long.
//!
//! Everything that scrolls says in the capture phase where it is and whether it can go on. Whatever is asked after that
//! whether it should handle the event ([`HitboxId::should_handle_scroll`]) gets its answer from here, also the parts of
//! gpui-kit, which know nothing of this.

use crate::{
    App, Axis, Bounds, DispatchEventResult, Hitbox, HitboxId, ListState, Modifiers, Overflow,
    Pixels, PlatformInput, Point, ScrollDelta, ScrollEvent, ScrollSource, TouchPhase, Window,
    StateInner, point, px,
};
use gpui_scheduler::Instant;
use smallvec::SmallVec;
use std::{
    cell::RefCell,
    rc::{Rc, Weak},
    time::Duration,
};

/// Whoever turns the wheel again after a longer rest means what is at the pointer then. The same as in Chrome.
const REST: Duration = Duration::from_millis(500);
/// A hand on a wheel also moves the mouse a little. The same as in Chrome.
const SLOP: f32 = 10.;
/// What is left because of rounding is no way to go.
const LEAST: Pixels = px(0.5);

/// Where something keeps how far it is scrolled. It stays the same from frame to frame, unlike a hitbox.
enum Scroller {
    Box(Rc<RefCell<Point<Pixels>>>),
    List(ListState),
}

enum WeakScroller {
    Box(Weak<RefCell<Point<Pixels>>>),
    List(Weak<RefCell<StateInner>>),
}

impl Scroller {
    fn at(&self) -> Point<Pixels> {
        match self {
            Self::Box(offset) => *offset.borrow(),
            Self::List(list) => list.scroll_px_offset_for_scrollbar(),
        }
    }

    fn downgrade(&self) -> WeakScroller {
        match self {
            Self::Box(offset) => WeakScroller::Box(Rc::downgrade(offset)),
            Self::List(list) => WeakScroller::List(Rc::downgrade(&list.0)),
        }
    }
}

impl WeakScroller {
    fn is(&self, other: &Scroller) -> bool {
        match (self, other) {
            (Self::Box(a), Scroller::Box(b)) => a.as_ptr() == Rc::as_ptr(b),
            (Self::List(a), Scroller::List(b)) => a.as_ptr() == Rc::as_ptr(&b.0),
            _ => false,
        }
    }
}

/// What something does with this step of the wheel.
#[derive(Clone, Copy, PartialEq)]
enum Goes {
    /// It goes the way that the wheel turns.
    Along,
    /// It goes the other way, because that is the only one it has, or because fingers never move quite straight.
    Aside,
    /// It's at its end.
    Not,
}

/// Something at the pointer that scrolls, because there is more in it than it shows.
struct Here {
    hitbox: HitboxId,
    bounds: Bounds<Pixels>,
    scroller: Scroller,
    before: Point<Pixels>,
    goes: Goes,
    /// Whether it scrolls the way that the wheel turns, also if it's at its end.
    has_way: bool,
}

/// The step that is being handed out.
struct Step {
    way: Point<f32>,
    axis: Axis,
    position: Point<Pixels>,
    modifiers: Modifiers,
    goes_on: bool,
}

/// What came of the last steps.
struct Held {
    by: WeakScroller,
    /// Or something in front of it has the wheel, and it waits.
    waits: bool,
    bounds: Bounds<Pixels>,
    axis: Axis,
    position: Point<Pixels>,
    modifiers: Modifiers,
    last: Instant,
}

#[derive(Default)]
pub(crate) struct OneScrolls {
    step: Option<Step>,
    here: SmallVec<[Here; 4]>,
    held: Option<Held>,
    goes_on: bool,
    /// Fingers are on a touchpad or a screen. The system says when they are lifted.
    is_touched: bool,
}

/// Before an event is handed out.
pub(crate) fn begin(window: &mut Window, cx: &App, event: &PlatformInput) {
    let all = &mut window.fast_one_scrolls;
    all.step = None;
    all.here.clear();
    let PlatformInput::Scroll(event) = event else { return };
    let goes_on = all.goes_on;
    if event.touch_phase == TouchPhase::Started {
        (all.held, all.is_touched) = (None, true);
    }
    let is_precise = event.delta.precise() || event.source == ScrollSource::Touch;
    if !goes_on && let Some(held) = &mut all.held {
        let now = cx.background_executor().now();
        let moved = event.position - held.position;
        let is_same = (is_precise && all.is_touched)
            || (now.saturating_duration_since(held.last) < REST
                && moved.x.as_f32().hypot(moved.y.as_f32()) <= SLOP);
        if is_same && held.modifiers == event.modifiers {
            held.last = now;
        } else {
            all.held = None;
        }
    }
    if matches!(event.touch_phase, TouchPhase::Ended | TouchPhase::Cancelled) {
        all.is_touched = false;
    }
    let way = match event.delta {
        ScrollDelta::Pixels(way) => way.map(|way| way.as_f32()),
        ScrollDelta::Lines(way) | ScrollDelta::Pages(way) => way,
    };
    if way.x == 0. && way.y == 0. {
        return;
    }
    let axis = if way.x.abs() > way.y.abs() { Axis::Horizontal } else { Axis::Vertical };
    let (position, modifiers) = (event.position, event.modifiers);
    all.step = Some(Step { way, axis, position, modifiers, goes_on });
}

/// After everybody has heard of it.
pub(crate) fn end(window: &mut Window, cx: &App) {
    let all = &mut window.fast_one_scrolls;
    let Some(step) = all.step.take() else { return };
    let here = std::mem::take(&mut all.here);
    let moved = here.iter().find(|it| it.scroller.at() != it.before);
    let (it, waits) = match moved {
        Some(it) => (it, false),
        // Something in front took it, and not for the first time if this one waits already.
        None if !cx.propagate_event && all.held.as_ref().is_none_or(|held| held.axis != step.axis) => {
            match front(&here, &window.mouse_hit_test.ids, |it| it.goes == Goes::Along) {
                Some(it) => (it, true),
                None => return,
            }
        }
        None => return,
    };
    let is_same = |held: &Held| held.axis == step.axis && held.waits == waits && held.by.is(&it.scroller);
    if !all.held.as_ref().is_some_and(is_same) {
        all.held = Some(Held {
            by: it.scroller.downgrade(),
            waits,
            bounds: it.bounds,
            axis: step.axis,
            position: step.position,
            modifiers: step.modifiers,
            last: cx.background_executor().now(),
        });
    }
}

/// How far in front something is at the pointer.
fn place(at_pointer: &[HitboxId], id: HitboxId) -> usize {
    at_pointer.iter().position(|it| *it == id).unwrap_or(usize::MAX)
}

fn front<'a>(here: &'a [Here], at_pointer: &[HitboxId], is_it: impl Fn(&Here) -> bool) -> Option<&'a Here> {
    here.iter().filter(|it| is_it(it)).min_by_key(|it| place(at_pointer, it.hitbox))
}

/// Whether something at the pointer gets the step that is being handed out.
pub(crate) fn gets(window: &Window, id: HitboxId) -> bool {
    let (all, at_pointer) = (&window.fast_one_scrolls, &window.mouse_hit_test.ids[..]);
    let Some(step) = &all.step else { return true };
    let asks = place(at_pointer, id);
    let held = all.held.as_ref().filter(|held| held.axis == step.axis);
    let holder = held.and_then(|held| all.here.iter().find(|it| held.by.is(&it.scroller)).zip(Some(held.waits)));
    let (it, is_alone) = match holder {
        Some((it, true)) => return asks < place(at_pointer, it.hitbox),
        Some((it, false)) => (it, true),
        // The pointer has left it, and the rest of the step isn't for what is there now.
        None if step.goes_on && held.is_some_and(|held| !held.bounds.contains(&step.position)) => return false,
        None => {
            let has_way = all.here.iter().any(|it| it.has_way);
            let along = front(&all.here, at_pointer, |it| it.goes == Goes::Along);
            match along.or_else(|| front(&all.here, at_pointer, |it| it.goes == Goes::Aside && !has_way)) {
                Some(it) => (it, false),
                None => return !all.here.iter().any(|it| it.hitbox == id && it.goes == Goes::Aside),
            }
        }
    };
    if it.hitbox == id {
        return true;
    }
    if all.here.iter().any(|it| it.hitbox == id) {
        return false;
    }
    let own = place(at_pointer, it.hitbox);
    if asks < own {
        // Such as a map in a page, unless it only came under the pointer while the page went on.
        return !is_alone;
    }
    // What belongs to it is right behind it, such as what lets a list bounce. Behind the next one, nothing does.
    !all.here.iter().any(|next| (own + 1..=asks).contains(&place(at_pointer, next.hitbox)))
}

/// A box with `overflow_scroll` says where it is.
pub(crate) fn note_box(
    window: &mut Window,
    hitbox: &Hitbox,
    offset: &Rc<RefCell<Point<Pixels>>>,
    max: Point<Pixels>,
    overflow: Point<Overflow>,
    is_restricted: bool,
) {
    let scrolls = overflow.map(|overflow| overflow == Overflow::Scroll);
    let turns = |along: bool, across: bool| along && !across && !is_restricted;
    let turns = point(turns(scrolls.x, scrolls.y), turns(scrolls.y, scrolls.x));
    let max = point(
        if scrolls.x { max.x } else { px(0.) },
        if scrolls.y { max.y } else { px(0.) },
    );
    note(window, hitbox, Scroller::Box(offset.clone()), max, turns);
}

/// A `list` does.
pub(crate) fn note_list(window: &mut Window, hitbox: &Hitbox, list: &ListState) {
    let max = point(px(0.), list.0.borrow().wheel_max(hitbox.bounds.size.height));
    note(window, hitbox, Scroller::List(list.clone()), max, point(false, false));
}

/// `turns` says for each way whether it goes that way too if the wheel turns the other way.
fn note(window: &mut Window, hitbox: &Hitbox, scroller: Scroller, max: Point<Pixels>, turns: Point<bool>) {
    let Some(step) = &window.fast_one_scrolls.step else { return };
    let is_here = window.mouse_hit_test.ids.contains(&hitbox.id);
    if !is_here || (max.x <= LEAST && max.y <= LEAST) {
        return;
    }
    let at = scroller.at();
    let goes = |by: f32, other: f32, turns: bool, at: Pixels, max: Pixels| {
        let by = if by == 0. && turns { other } else { by };
        max > LEAST && ((by > 0. && at < -LEAST) || (by < 0. && at > LEAST - max))
    };
    let goes = point(
        goes(step.way.x, step.way.y, turns.x, at.x, max.x),
        goes(step.way.y, step.way.x, turns.y, at.y, max.y),
    );
    let is_upright = step.axis == Axis::Vertical;
    let (along, aside, way) = if is_upright { (goes.y, goes.x, max.y) } else { (goes.x, goes.y, max.x) };
    let goes = match (along, aside) {
        (true, _) => Goes::Along,
        (_, true) => Goes::Aside,
        _ => Goes::Not,
    };
    let here =
        Here { hitbox: hitbox.id, bounds: hitbox.bounds, scroller, before: at, goes, has_way: way > LEAST };
    window.fast_one_scrolls.here.push(here);
}

impl Window {
    /// Hands out a part of a step of the wheel that has begun already, such as what a glide goes in one frame. It's for what
    /// got the first part, and isn't a step that keeps the wheel there for longer.
    pub fn go_on_scrolling(&mut self, event: ScrollEvent, cx: &mut App) -> DispatchEventResult {
        self.fast_one_scrolls.goes_on = true;
        let result = self.dispatch_event(PlatformInput::Scroll(event), cx);
        self.fast_one_scrolls.goes_on = false;
        result
    }

    /// Hands out a step that no hand has made, such as one that brings into view what the keyboard went to. It's for what is
    /// at its place, whatever somebody scrolls at the moment.
    pub fn scroll_alone(&mut self, event: ScrollEvent, cx: &mut App) -> DispatchEventResult {
        let held = self.fast_one_scrolls.held.take();
        let result = self.dispatch_event(PlatformInput::Scroll(event), cx);
        self.fast_one_scrolls.held = held;
        result
    }
}
