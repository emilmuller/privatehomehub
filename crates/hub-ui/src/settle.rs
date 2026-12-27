//! What has its place on a page that isn't a list, such as an event between the days of a month. When somebody moves it,
//! here or on another device, it glides from where it was to where it is now, and something new fades in. The page is not
//! built again for that.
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
    time::Duration,
};

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, AvailableSpace, Bounds, ElementId, GlobalElementId, InspectorElementId, LayoutId, Pixels, Point,
    Pose, Style, Window, point, posed, px, relative, size,
};
use web_time::Instant;

use crate::motion::{MOVES, Moves as _, ROOM};

/// What a page shows doesn't all come at once. Until so long after it is opened, nothing on it is new.
const OPENS: Duration = Duration::from_millis(900);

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
    together: bool,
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
    Settling { spots, is_open, dropped: None, together: false }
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

    /// They all go at the same time, and get larger or smaller on the way, such as the photos on a wall. So none of them
    /// is above the others.
    pub fn together(mut self) -> Self {
        self.together = true;
        self
    }

    /// Whether something that wasn't there in the last frame is new. On a page where only what is in view is drawn, it can
    /// also have been out of view.
    pub fn with_new_ones(mut self, are_new: bool) -> Self {
        self.is_open &= are_new;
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
    at: Bounds<Pixels>,
    from: Option<(Bounds<Pixels>, Instant)>,
}

/// What begins with this frame.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Begins {
    Nothing,
    ToCome,
    ToGlide,
}

impl Known {
    /// Where it is now, if its place is `to`.
    fn next(before: Option<Self>, item: &Settles, to: Bounds<Pixels>, now: Instant) -> (Self, Begins) {
        let Settling { is_open, dropped, together, .. } = item.page;
        let Some(mut known) = before else {
            let begins = if is_open { Begins::ToCome } else { Begins::Nothing };
            return (Self { spot: item.spot, at: to, from: None }, begins);
        };
        let mut begins = Begins::Nothing;
        if known.spot != item.spot {
            known.from = match dropped.filter(|(key, _)| *key == item.key) {
                Some((_, pointer)) => pointer.map(|pointer| (Bounds::new(under(pointer, to), to.size), now)),
                None if together => Some((known.at, now)),
                None => Some((Bounds::new(known.at.origin, to.size), now)),
            };
            known.spot = item.spot;
            if known.from.is_some() {
                begins = Begins::ToGlide;
            }
        }
        known.from = known.from.filter(|(_, since)| now.duration_since(*since) < MOVES.takes());
        known.at = match known.from {
            Some((from, since)) => {
                let left = 1. - MOVES.share(now.duration_since(since));
                let between = |from: Pixels, to: Pixels| to + (from - to) * left;
                Bounds::new(
                    point(between(from.left(), to.left()), between(from.top(), to.top())),
                    size(between(from.size.width, to.size.width), between(from.size.height, to.size.height)),
                )
            }
            None => to,
        };
        (known, begins)
    }

    /// How that is to be drawn when it is laid out at `to`.
    fn pose(&self, to: Bounds<Pixels>) -> Pose {
        let away = self.at.center() - to.center();
        Pose::REST.scaled(self.at.size.width / to.size.width.max(px(1.))).moved(away.x, away.y)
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
        let (now, item) = (window.glide_time(cx), self.item.take()?);
        let before = self.page.spots.borrow_mut().before.remove(&self.key);
        let (mut known, mut begins) = Known::next(before, self, to, now);
        if cx.reduce_motion() {
            (known.from, known.at, begins) = (None, to, Begins::Nothing);
        }
        self.page.spots.borrow_mut().now.insert(self.key, known);
        let item = posed("item", item);
        let mut item = match begins {
            Begins::Nothing => item.at(Pose::REST, MOVES),
            Begins::ToCome => item.comes(Pose::AWAY, ROOM).at(Pose::REST, ROOM),
            Begins::ToGlide => {
                if !self.page.together {
                    back_in_line(window, cx);
                }
                item.starts(known.pose(to)).at(Pose::REST, MOVES)
            }
        }
        .into_any_element();
        item.layout_as_root(to.size.map(AvailableSpace::Definite), window, cx);
        if known.from.is_some() && !self.page.together {
            // Above all the others, which it passes over.
            let mask = window.content_mask();
            window.defer_draw(item, to.origin, 0, Some(mask));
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

/// Draws the page once more when something has arrived, so that it lies between the others again.
fn back_in_line(window: &Window, cx: &App) {
    let page = window.current_view();
    let arrives = MOVES.takes() + Duration::from_millis(100);
    cx.spawn(async move |cx| {
        cx.background_executor().timer(arrives).await;
        cx.update(|cx| cx.notify(page));
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use gpui_kit::{bounds, div};

    use super::*;

    fn at(left: f32, top: f32) -> Bounds<Pixels> {
        bounds(point(px(left), px(top)), size(px(100.), px(20.)))
    }

    fn page(is_open: bool) -> Settling {
        Settling { spots: Rc::default(), is_open, dropped: None, together: false }
    }

    #[test]
    fn it_glides_when_its_place_changes() {
        let start = Instant::now();
        let first = Known::next(None, &page(false).item(7, 0, div()), at(0., 0.), start);
        assert!(first.0.from.is_none() && first.1 == Begins::Nothing, "it came with the page");
        let wider = Known::next(Some(first.0), &page(true).item(7, 0, div()), at(40., 0.), start);
        assert_eq!((wider.0.from, wider.0.at), (None, at(40., 0.)), "only the window is wider");
        let (to, item) = (at(340., 90.), || page(true).item(7, 1, div()));
        let moved = Known::next(Some(wider.0), &item(), to, start);
        assert_eq!((moved.0.at, moved.1), (at(40., 0.), Begins::ToGlide));
        let half = Known::next(Some(moved.0), &item(), to, start + MOVES.takes() / 3);
        assert!(half.0.at.left() > px(140.) && half.0.at.top() > px(20.), "{:?}", half.0.at);
        assert_eq!(half.1, Begins::Nothing, "it is on its way already");
        let there = Known::next(Some(half.0), &item(), to, start + MOVES.takes()).0;
        assert_eq!((there.from, there.at), (None, to));
    }

    #[test]
    fn photos_get_larger_on_the_way() {
        let start = Instant::now();
        let wall = |spot: i32| page(true).together().item(7, spot, div());
        let (first, _) = Known::next(None, &wall(0), at(0., 0.), start);
        let to = bounds(point(px(100.), px(40.)), size(px(200.), px(40.)));
        let (going, begins) = Known::next(Some(first), &wall(1), to, start);
        assert_eq!((going.at, begins), (at(0., 0.), Begins::ToGlide));
        assert_eq!(going.pose(to), Pose::REST.scaled(0.5).moved(px(-150.), px(-50.)));
        let (half, _) = Known::next(Some(going), &wall(1), to, start + MOVES.takes() / 3);
        assert!(half.at.size.width > px(140.) && half.at.size.width < px(200.), "{:?}", half.at);
        let (new, begins) = Known::next(None, &page(true).with_new_ones(false).item(8, 0, div()), to, start);
        assert_eq!((begins, new.from), (Begins::Nothing, None), "it was only out of view");
    }

    #[test]
    fn it_comes_from_where_somebody_let_go() {
        let start = Instant::now();
        let (first, _) = Known::next(None, &page(false).item(7, 0, div()), at(0., 0.), start);
        let pointer = point(px(500.), px(100.));
        let let_go = page(true).dropped(7, Some(pointer)).item(7, 1, div());
        assert_eq!(Known::next(Some(first), &let_go, at(480., 60.), start).0.at.origin, point(px(476.), px(90.)));
        let there_already = page(true).dropped(7, None).item(7, 1, div());
        assert_eq!(Known::next(Some(first), &there_already, at(480., 60.), start).1, Begins::Nothing);
    }

    #[test]
    fn nothing_is_where_it_was_in_another_month() {
        let (mut spots, start) = (Spots::default(), Instant::now());
        assert!(!spots.next(1, start), "everything on it comes with it");
        spots.now.insert(7, Known { spot: 0, at: Bounds::default(), from: None });
        assert!(spots.next(1, start + OPENS * 2) && spots.before.contains_key(&7));
        spots.now.insert(7, Known { spot: 0, at: Bounds::default(), from: None });
        assert!(!spots.next(2, start + OPENS * 3) && spots.before.is_empty());
    }

    #[test]
    fn something_new_comes_softly() {
        let (new, begins) = Known::next(None, &page(true).item(8, 0, div()), at(0., 0.), Instant::now());
        assert_eq!((begins, new.from), (Begins::ToCome, None));
    }
}
