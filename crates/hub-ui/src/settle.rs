//! What has its place on a page that isn't a list, such as an event between the days of a month. When somebody moves it,
//! here or on another device, it glides from where it was to where it is now, and something new comes into view softly.
//!
//! ```ignore
//! let spots = settling("month", self.month, window, cx);
//! // In an absolute() place of its own, with what tells it from the others and where it is, in whatever numbers.
//! place.child(spots.item(event.id, (week, row, column), self.event(event, cx)))
//! ```

use std::{
    cell::RefCell,
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
    rc::Rc,
    time::{Duration, Instant},
};

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, AvailableSpace, Bounds, ElementId, GlobalElementId, InspectorElementId, LayoutId, Pixels, Point,
    Style, Window, div, point, px, relative, size,
};

use crate::{
    motion::settle,
    travel::{TRIP, share},
};

/// What a page shows doesn't all come at once. Until so long after it is opened, nothing on it is new.
const OPENS: Duration = Duration::from_millis(900);
const COMES: Duration = Duration::from_millis(220);
/// How far below its place something new begins.
const BELOW: Pixels = px(7.);

/// What a page remembers. It doesn't matter in which part of the page something is, so it can go from one to another.
#[derive(Default)]
struct Spots {
    look: u64,
    since: Option<Instant>,
    /// In the last frame, and in this one.
    before: HashMap<u64, Known>,
    now: HashMap<u64, Known>,
}

/// Draws what is on one page, for one frame.
#[derive(Clone)]
pub struct Settling {
    spots: Rc<RefCell<Spots>>,
    is_open: bool,
    dropped: Option<(u64, Option<Point<Pixels>>)>,
}

fn hash(what: impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    what.hash(&mut hasher);
    hasher.finish()
}

/// `look` is what is shown, such as which month. In another one, nothing is where it was.
pub fn settling(id: impl Into<ElementId>, look: impl Hash, window: &mut Window, cx: &mut App) -> Settling {
    let spots = window.use_keyed_state(id, cx, |_, _| Rc::<RefCell<Spots>>::default()).read(cx).clone();
    let is_open = spots.borrow_mut().next(hash(look), Instant::now());
    Settling { spots, is_open, dropped: None }
}

impl Spots {
    /// Whether it has been open for so long that something can be new.
    fn next(&mut self, look: u64, now: Instant) -> bool {
        self.before = std::mem::take(&mut self.now);
        if self.since.is_none() || self.look != look {
            (self.look, self.since) = (look, Some(now));
            self.before.clear();
        }
        self.since.is_some_and(|since| now.duration_since(since) > OPENS)
    }
}

impl Settling {
    /// Somebody let go of the thing with this key a moment ago. It comes from where they let go, or if it was drawn in its
    /// new place all the time, from nowhere.
    pub fn dropped(mut self, key: u64, from: Option<Point<Pixels>>) -> Self {
        self.dropped = Some((key, from));
        self
    }

    /// It is as large as the box it's in. `key` stays the same wherever it is, and `spot` changes with its place. That is
    /// not where it is on the screen, which also changes when the window gets another size.
    pub fn item(&self, key: u64, spot: impl Hash, item: impl IntoElement) -> Settles {
        Settles { page: self.clone(), key, spot: hash(spot), item: Some(item.into_any_element()) }
    }
}

pub struct Settles {
    page: Settling,
    key: u64,
    spot: u64,
    item: Option<AnyElement>,
}

/// What is known of it from the last frame.
#[derive(Clone, Copy)]
struct Known {
    spot: u64,
    at: Point<Pixels>,
    from: Option<(Point<Pixels>, Instant)>,
    new: Option<Instant>,
}

impl Known {
    /// Where it is now, if its place is `to`.
    fn next(before: Option<Self>, item: &Settles, to: Bounds<Pixels>, now: Instant) -> Self {
        let Settling { is_open, dropped, .. } = item.page;
        let new = Self { spot: item.spot, at: to.origin, from: None, new: is_open.then_some(now) };
        let mut known = before.unwrap_or(new);
        if known.spot != item.spot {
            known.from = match dropped.filter(|(key, _)| *key == item.key) {
                Some((_, pointer)) => pointer.map(|pointer| (under(pointer, to), now)),
                None => Some((known.at, now)),
            };
            known.spot = item.spot;
        }
        known.from = known.from.filter(|(_, since)| now.duration_since(*since) < TRIP);
        known.new = known.new.filter(|since| now.duration_since(*since) < COMES);
        known.at = match known.from {
            Some((from, since)) => {
                let left = 1. - share(now.duration_since(since).as_secs_f32());
                to.origin + point((from.x - to.origin.x) * left, (from.y - to.origin.y) * left)
            }
            None => to.origin,
        };
        known
    }
}

/// Where it was while the pointer held it: near its left end, as most people take it there.
fn under(pointer: Point<Pixels>, to: Bounds<Pixels>) -> Point<Pixels> {
    pointer - point((to.size.width / 2.).min(px(24.)), to.size.height / 2.)
}

impl Element for Settles {
    type RequestLayoutState = ();
    type PrepaintState = Option<AnyElement>;

    fn id(&self) -> Option<ElementId> {
        Some(("settles", self.key).into())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let style = Style { size: size(relative(1.).into(), relative(1.).into()), ..Style::default() };
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        to: Bounds<Pixels>,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        let (now, item) = (Instant::now(), self.item.take()?);
        let before = self.page.spots.borrow_mut().before.remove(&self.key);
        let mut known = Known::next(before, self, to, now);
        if cx.reduce_motion() {
            (known.from, known.new, known.at) = (None, None, to.origin);
        }
        self.page.spots.borrow_mut().now.insert(self.key, known);
        let mut item = match known.new {
            Some(since) => {
                let there = settle(now.duration_since(since).as_secs_f32() / COMES.as_secs_f32());
                let below = BELOW * (1. - there);
                div().size_full().relative().top(below).opacity(there).child(item).into_any_element()
            }
            None => item,
        };
        if known.from.is_some() || known.new.is_some() {
            window.request_animation_frame();
        }
        item.layout_as_root(to.size.map(AvailableSpace::Definite), window, cx);
        if known.from.is_some() {
            // Above all the others, which it passes over.
            let mask = window.content_mask();
            window.defer_draw(item, known.at, 0, Some(mask));
            return None;
        }
        item.prepaint_at(to.origin, window, cx);
        Some(item)
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        (): &mut (),
        item: &mut Option<AnyElement>,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(item) = item {
            item.paint(window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::bounds;

    use super::*;

    fn at(left: f32, top: f32) -> Bounds<Pixels> {
        bounds(point(px(left), px(top)), size(px(100.), px(20.)))
    }

    fn page(is_open: bool) -> Settling {
        Settling { spots: Rc::default(), is_open, dropped: None }
    }

    #[test]
    fn it_glides_when_its_place_changes() {
        let start = Instant::now();
        let first = Known::next(None, &page(false).item(7, 0, div()), at(0., 0.), start);
        assert!(first.from.is_none() && first.new.is_none(), "it came with the page");
        let wider = Known::next(Some(first), &page(true).item(7, 0, div()), at(40., 0.), start);
        assert_eq!((wider.from, wider.at), (None, at(40., 0.).origin), "only the window is wider");
        let moved = Known::next(Some(wider), &page(true).item(7, 1, div()), at(340., 90.), start);
        assert_eq!(moved.at, at(40., 0.).origin);
        let half = Known::next(Some(moved), &page(true).item(7, 1, div()), at(340., 90.), start + TRIP / 3);
        assert!(half.at.x > px(140.) && half.at.y > px(20.), "{:?}", half.at);
        let there = Known::next(Some(half), &page(true).item(7, 1, div()), at(340., 90.), start + TRIP);
        assert_eq!((there.from, there.at), (None, at(340., 90.).origin));
    }

    #[test]
    fn it_comes_from_where_somebody_let_go() {
        let start = Instant::now();
        let first = Known::next(None, &page(false).item(7, 0, div()), at(0., 0.), start);
        let pointer = point(px(500.), px(100.));
        let let_go = page(true).dropped(7, Some(pointer)).item(7, 1, div());
        assert_eq!(Known::next(Some(first), &let_go, at(480., 60.), start).at, point(px(476.), px(90.)));
        let there_already = page(true).dropped(7, None).item(7, 1, div());
        assert!(Known::next(Some(first), &there_already, at(480., 60.), start).from.is_none());
    }

    #[test]
    fn nothing_is_where_it_was_in_another_month() {
        let (mut spots, start) = (Spots::default(), Instant::now());
        assert!(!spots.next(1, start), "everything on it comes with it");
        spots.now.insert(7, Known { spot: 0, at: Point::default(), from: None, new: None });
        assert!(spots.next(1, start + OPENS * 2) && spots.before.contains_key(&7));
        spots.now.insert(7, Known { spot: 0, at: Point::default(), from: None, new: None });
        assert!(!spots.next(2, start + OPENS * 3) && spots.before.is_empty());
    }

    #[test]
    fn something_new_comes_softly() {
        let start = Instant::now();
        let new = Known::next(None, &page(true).item(8, 0, div()), at(0., 0.), start);
        assert_eq!((new.new, new.from), (Some(start), None));
    }
}
