//! Where widgets can be on a screen. They line up with the edges of the screen and with each other, always with the same
//! gap, and never lie on top of each other.

use gpui_kit::{Bounds, Pixels, Point, Size, point, px};
use hub_ui::on_desktop::{Screen, Spot};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Between two widgets, and between a widget and the edge of the screen.
pub const GAP: Pixels = px(18.);
/// How far something moves by itself to line up with something else.
const REACH: Pixels = px(28.);

type Rect = Bounds<Pixels>;

/// A place that is kept: how far something is from the corner of the screen that is nearest. What somebody put on the
/// right stays there when the screen gets another size.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct At {
    pub screen: Uuid,
    from_right: bool,
    from_bottom: bool,
    x: f32,
    y: f32,
}

impl At {
    pub fn of(spot: Spot, free: Rect) -> Self {
        let its = spot.bounds;
        let from_right = its.center().x > free.center().x;
        let from_bottom = its.center().y > free.center().y;
        let x = if from_right { free.right() - its.right() } else { its.left() - free.left() };
        let y = if from_bottom { free.bottom() - its.bottom() } else { its.top() - free.top() };
        Self { screen: spot.screen, from_right, from_bottom, x: x.as_f32(), y: y.as_f32() }
    }

    /// Where that is now for something this large.
    pub fn on(&self, large: Size<Pixels>, free: Rect) -> Rect {
        let (x, y) = (px(self.x), px(self.y));
        let left = if self.from_right { free.right() - x - large.width } else { free.left() + x };
        let top = if self.from_bottom { free.bottom() - y - large.height } else { free.top() + y };
        Bounds { origin: point(left, top), size: large }
    }
}

/// The best place near the one that somebody chose: in line with what is around it, on the screen, and on no other
/// widget.
pub fn settled(wanted: Rect, others: &[Rect], screen: &Screen) -> Rect {
    let free = screen.free;
    let (across, down) = lines(wanted.size, others, free);
    let far = |one: Pixels, other: Pixels| (one - other).abs().as_f32();
    let near = |at: Pixels, lines: &[Pixels]| {
        let nearest = lines.iter().copied().min_by(|a, b| far(*a, at).total_cmp(&far(*b, at)));
        nearest.filter(|line| (*line - at).abs() <= REACH).unwrap_or(at)
    };
    let origin = point(near(wanted.left(), &across), near(wanted.top(), &down));
    let snapped = inside(Bounds { origin, size: wanted.size }, free);
    if is_clear(snapped, others) {
        return snapped;
    }
    let moved = |place: &Rect| away(place.origin, wanted.origin);
    let places = every(wanted.size, across.into_iter().chain([wanted.left()]), &down, Some(wanted.top()));
    let places = places.filter(|place| fits(*place, free) && is_clear(*place, others));
    // On a full screen, it lies where somebody put it.
    places.min_by(|a, b| moved(a).total_cmp(&moved(b))).unwrap_or(snapped)
}

/// Where something new goes: in the upper right corner, or below what is there already, because most people have their
/// icons on the left. None if there is no room.
pub fn first_free(large: Size<Pixels>, column: Pixels, others: &[Rect], screen: &Screen) -> Option<Rect> {
    let free = screen.free;
    let (across, down) = lines(large, others, free);
    let places = every(large, across.into_iter(), &down, None);
    let places = places.filter(|place| fits(*place, free) && is_clear(*place, others));
    // One column after the other, each as wide as a medium one, and in it from the top.
    let order = |place: &Rect| {
        let from_right = free.right() - GAP - place.right();
        let column = ((from_right + px(1.)) / (column + GAP)).floor();
        (column, place.top().as_f32().round(), from_right.as_f32().round())
    };
    places.min_by(|a, b| order(a).partial_cmp(&order(b)).unwrap_or(std::cmp::Ordering::Equal))
}

/// Everywhere the left and the upper edge of something this large can be, to be in line with something else.
fn lines(large: Size<Pixels>, others: &[Rect], free: Rect) -> (Vec<Pixels>, Vec<Pixels>) {
    let along = |from: Pixels, to: Pixels, long: Pixels, others: &mut dyn Iterator<Item = (Pixels, Pixels)>| {
        let of_others = others.flat_map(|(start, end)| [start, end - long, end + GAP, start - GAP - long]);
        [from + GAP, to - GAP - long].into_iter().chain(of_others).collect::<Vec<_>>()
    };
    let across = &mut others.iter().map(|it| (it.left(), it.right()));
    let down = &mut others.iter().map(|it| (it.top(), it.bottom()));
    (along(free.left(), free.right(), large.width, across), along(free.top(), free.bottom(), large.height, down))
}

fn every(
    large: Size<Pixels>,
    across: impl Iterator<Item = Pixels>,
    down: &[Pixels],
    also: Option<Pixels>,
) -> impl Iterator<Item = Rect> {
    across.flat_map(move |x| {
        let down = down.iter().copied().chain(also);
        down.map(move |y| Bounds { origin: point(x, y), size: large }).collect::<Vec<_>>()
    })
}

fn inside(place: Rect, free: Rect) -> Rect {
    let along = |at: Pixels, from: Pixels, to: Pixels, long: Pixels| at.min(to - GAP - long).max(from + GAP);
    let x = along(place.left(), free.left(), free.right(), place.size.width);
    let y = along(place.top(), free.top(), free.bottom(), place.size.height);
    Bounds { origin: point(x, y), ..place }
}

/// A little less than a pixel is nothing, because places are kept in fractions of them.
const NOTHING: Pixels = px(0.5);

fn fits(place: Rect, free: Rect) -> bool {
    let there = inside(place, free);
    away(there.origin, place.origin) <= NOTHING.as_f32()
}

/// Whether it has a gap to all others.
fn is_clear(place: Rect, others: &[Rect]) -> bool {
    let gap = GAP - NOTHING;
    !others.iter().any(|other| {
        place.left() < other.right() + gap
            && other.left() < place.right() + gap
            && place.top() < other.bottom() + gap
            && other.top() < place.bottom() + gap
    })
}

fn away(one: Point<Pixels>, other: Point<Pixels>) -> f32 {
    (one.x - other.x).as_f32().hypot((one.y - other.y).as_f32())
}

#[cfg(test)]
mod tests {
    use gpui_kit::size;

    use super::*;

    const SMALL: Size<Pixels> = Size { width: px(164.), height: px(164.) };
    const MEDIUM: Size<Pixels> = Size { width: px(346.), height: px(164.) };

    fn screen() -> Screen {
        let free = Bounds { origin: Point::default(), size: size(px(1920.), px(1032.)) };
        Screen { id: Uuid::from_u128(1), free }
    }

    fn at(x: f32, y: f32, large: Size<Pixels>) -> Rect {
        Bounds { origin: point(px(x), px(y)), size: large }
    }

    #[test]
    fn it_lines_up_with_what_is_near() {
        let one = at(1000., 300., MEDIUM);
        let beside = settled(at(1355., 311., SMALL), &[one], &screen());
        assert_eq!(beside, at(1364., 300., SMALL));
        let below = settled(at(1012., 470., SMALL), &[one], &screen());
        assert_eq!(below, at(1000., 482., SMALL));
        let far = settled(at(300., 700., SMALL), &[one], &screen());
        assert_eq!(far, at(300., 700., SMALL), "nothing is near");
        assert_eq!(settled(at(-40., 5., SMALL), &[one], &screen()), at(18., 18., SMALL));
    }

    #[test]
    fn it_never_lies_on_another_one() {
        let others = [at(1000., 300., MEDIUM), at(1000., 482., SMALL)];
        let place = settled(at(1010., 440., SMALL), &others, &screen());
        assert!(is_clear(place, &others) && place != others[1], "{place:?}");
        assert_eq!(place, at(1182., 482., SMALL));
    }

    #[test]
    fn new_ones_fill_the_right_side() {
        let mut there = Vec::new();
        let mut add = |large| {
            let place = first_free(large, MEDIUM.width, &there, &screen()).unwrap();
            there.push(place);
            (place.left().as_f32(), place.top().as_f32())
        };
        assert_eq!(add(MEDIUM), (1556., 18.));
        assert_eq!(add(SMALL), (1738., 200.));
        assert_eq!(add(SMALL), (1556., 200.));
        assert_eq!(add(MEDIUM), (1556., 382.));
        assert_eq!(add(size(px(346.), px(346.))), (1556., 564.));
        assert_eq!(add(MEDIUM), (1192., 18.), "the next column");
    }

    #[test]
    fn what_is_on_the_right_stays_there() {
        let free = screen().free;
        let spot = Spot { screen: screen().id, bounds: at(1556., 200., MEDIUM) };
        let kept = At::of(spot, free);
        assert_eq!(kept.on(MEDIUM, free), spot.bounds);
        let smaller = Bounds { size: size(px(1280.), px(680.)), ..free };
        assert_eq!(kept.on(MEDIUM, smaller), at(916., 200., MEDIUM));
        assert_eq!(kept.on(SMALL, free), at(1738., 200., SMALL), "it shrinks towards its corner");
    }
}
