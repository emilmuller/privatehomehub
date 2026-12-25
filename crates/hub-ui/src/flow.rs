//! Puts things of different heights beside and below each other, the first ones first, and lets each glide to its new
//! place when another one comes, goes or grows.
//!
//! Nobody says where something is: it goes into the column that has the most room, or takes several of them. What comes
//! after something wide fills up what is left above that.

use std::{collections::HashMap, time::Duration, time::Instant};

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, AvailableSpace, Bounds, ElementId, GlobalElementId, InspectorElementId, LayoutId, Pixels, Point,
    SharedString, Size, Style, Window, div, point, px, size,
};

use crate::motion::settle;

/// Long enough to follow with the eyes when several things change places.
const GLIDES: Duration = Duration::from_millis(320);
const COMES: Duration = Duration::from_millis(220);
/// Between one thing and the next, when several come together.
const STAGGER: Duration = Duration::from_millis(36);
/// How far something rises when it comes.
const RISES: Pixels = px(8.);

/// `width` is how much room there is. It is given, because heights depend on it.
pub fn flow(id: impl Into<ElementId>, width: Pixels) -> Flow {
    Flow {
        id: id.into(),
        width,
        columns: 1,
        column: width,
        gap: size(px(0.), px(0.)),
        from_bottom: false,
        things: vec![],
    }
}

pub struct Flow {
    id: ElementId,
    width: Pixels,
    columns: usize,
    column: Pixels,
    gap: Size<Pixels>,
    from_bottom: bool,
    things: Vec<Thing>,
}

struct Thing {
    id: SharedString,
    /// How many columns it takes.
    across: usize,
    content: AnyElement,
}

impl Flow {
    /// Between the columns, and between what is in them.
    pub fn gaps(mut self, between: Pixels, below: Pixels) -> Self {
        self.gap = size(between, below);
        self
    }

    /// How many are beside each other, each as wide as `width`.
    pub fn columns(mut self, columns: usize, width: Pixels) -> Self {
        (self.columns, self.column) = (columns.max(1), width);
        self
    }

    /// For a page that ends at the bottom of the window. When its height changes, things keep their distance from there.
    pub fn from_bottom(mut self, from_bottom: bool) -> Self {
        self.from_bottom = from_bottom;
        self
    }

    /// As wide as so many columns with what is between them, or as the page if there are not that many.
    pub fn thing(mut self, columns: usize, id: impl Into<SharedString>, content: impl IntoElement) -> Self {
        self.things.push(Thing { id: id.into(), across: columns.max(1), content: content.into_any_element() });
        self
    }
}

/// How wide that many columns are.
fn width(across: usize, columns: usize, column: Pixels, gap: Pixels, whole: Pixels) -> Pixels {
    if across >= columns { whole } else { (column + gap) * across as f32 - gap }
}

/// Where everything goes, and how high all of it is. Takes the height of each thing, and how many columns it takes.
fn arrange(
    things: &[(Pixels, usize)],
    columns: usize,
    column: Pixels,
    gap: Size<Pixels>,
) -> (Vec<Point<Pixels>>, Pixels) {
    /// Where the next thing would begin in each column, between two that take all of them.
    struct Part {
        ends: Vec<Pixels>,
        /// Where the wide one below begins.
        until: Option<Pixels>,
    }
    // The first of the places with the most room, so that things are read from left to right.
    let most_room = |ends: &[Pixels], across: usize| {
        let tops = ends.windows(across).map(|ends| ends.iter().copied().fold(px(0.), Pixels::max));
        tops.enumerate().reduce(|best, next| if next.1 + px(0.5) < best.1 { next } else { best }).unwrap_or_default()
    };
    let mut parts = vec![Part { ends: vec![px(0.); columns], until: None }];
    let mut places = Vec::with_capacity(things.len());
    for (height, across) in things {
        // What has no height takes no room either.
        let after = |top: Pixels| if *height > px(0.) { top + *height + gap.height } else { top };
        let last = parts.len() - 1;
        if *across >= columns {
            let top = parts[last].ends.iter().copied().fold(px(0.), Pixels::max);
            parts[last].until = Some(top);
            parts.push(Part { ends: vec![after(top); columns], until: None });
            places.push(point(px(0.), top));
            continue;
        }
        let fits =
            |part: &Part| part.until.is_none_or(|until| after(most_room(&part.ends, *across).1) <= until + px(0.5));
        let part = parts.iter().position(fits).unwrap_or(last);
        let (at, top) = most_room(&parts[part].ends, *across);
        parts[part].ends[at..at + across].fill(after(top));
        places.push(point((column + gap.width) * at as f32, top));
    }
    let end = parts.iter().flat_map(|part| &part.ends).copied().fold(px(0.), Pixels::max);
    (places, if end > px(0.) { end - gap.height } else { end })
}

/// How something gets to its place.
#[derive(Clone, Copy)]
struct Glide {
    from: Point<Pixels>,
    to: Point<Pixels>,
    since: Instant,
    /// When it came, and how long it waited for the others.
    came: Instant,
}

impl Glide {
    fn now(&self) -> Point<Pixels> {
        let t = settle((self.since.elapsed().as_secs_f32() / GLIDES.as_secs_f32()).min(1.));
        self.from + (self.to - self.from) * t
    }

    /// How much of it there is.
    fn light(&self) -> f32 {
        settle((Instant::now().saturating_duration_since(self.came).as_secs_f32() / COMES.as_secs_f32()).min(1.))
    }

    fn is_there(&self) -> bool {
        self.since.elapsed() >= GLIDES && self.light() >= 1.
    }
}

#[derive(Default)]
struct Known {
    glides: HashMap<SharedString, Glide>,
    /// Another width puts everything somewhere else at once.
    width: Pixels,
}

pub struct Laid {
    places: Vec<Point<Pixels>>,
    height: Pixels,
}

impl Element for Flow {
    type RequestLayoutState = Laid;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Laid) {
        let known: HashMap<SharedString, Glide> = id
            .map(|id| {
                window.with_element_state(id, |known: Option<Known>, _| {
                    let known = known.unwrap_or_default();
                    (known.glides.clone(), known)
                })
            })
            .unwrap_or_default();
        let still = cx.reduce_motion();
        let mut heights = Vec::with_capacity(self.things.len());
        for thing in &mut self.things {
            let width = width(thing.across, self.columns, self.column, self.gap.width, self.width);
            // It is drawn for the first time in a moment, and nobody has seen it yet.
            let light = if still { 1. } else { known.get(&thing.id).map_or(0., Glide::light) };
            let inside = std::mem::replace(&mut thing.content, div().into_any_element());
            thing.content = div()
                .w(width)
                .flex()
                .flex_col()
                .when(light < 1., |this| this.opacity(light).pt(RISES * (1. - light)).mb(-RISES * (1. - light)))
                .child(inside)
                .into_any_element();
            let room = size(AvailableSpace::Definite(width), AvailableSpace::MinContent);
            heights.push((thing.content.layout_as_root(room, window, cx).height, thing.across));
        }
        let (places, height) = arrange(&heights, self.columns, self.column, self.gap);
        let style = Style {
            size: Size { width: self.width.into(), height: height.into() },
            flex_shrink: 0.,
            ..Style::default()
        };
        (window.request_layout(style, [], cx), Laid { places, height })
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        laid: &mut Laid,
        window: &mut Window,
        cx: &mut App,
    ) {
        let still = cx.reduce_motion();
        let base = if self.from_bottom { laid.height } else { px(0.) };
        let wanted: Vec<(SharedString, Point<Pixels>)> = self
            .things
            .iter()
            .zip(&laid.places)
            .map(|(thing, place)| (thing.id.clone(), point(place.x, place.y - base)))
            .collect();
        let now: Vec<Point<Pixels>> = match id {
            None => wanted.iter().map(|(_, place)| *place).collect(),
            Some(id) => {
                let width = self.width;
                let (now, moves) = window.with_element_state(id, |known: Option<Known>, _| {
                    let mut known = known.unwrap_or_default();
                    let is_other = known.width != width;
                    let mut new = 0;
                    let glides = wanted.iter().map(|(id, to)| {
                        let glide = match known.glides.get(id) {
                            None => {
                                let came = Instant::now() + STAGGER * new;
                                new += 1;
                                Glide { from: *to, to: *to, since: Instant::now(), came }
                            }
                            Some(glide) if glide.to == *to => *glide,
                            Some(glide) if is_other || still => Glide { from: *to, to: *to, ..*glide },
                            Some(glide) => Glide { from: glide.now(), to: *to, since: Instant::now(), ..*glide },
                        };
                        (id.clone(), glide)
                    });
                    let glides: Vec<_> = glides.collect();
                    let now = glides.iter().map(|(_, glide)| glide.now()).collect();
                    let moves = !still && glides.iter().any(|(_, glide)| !glide.is_there());
                    known = Known { glides: glides.into_iter().collect(), width };
                    ((now, moves), known)
                });
                if moves {
                    window.request_animation_frame();
                }
                now
            }
        };
        for (thing, place) in self.things.iter_mut().zip(now) {
            thing.content.prepaint_at(bounds.origin + point(place.x, place.y + base), window, cx);
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Laid,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        for thing in &mut self.things {
            thing.content.paint(window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: usize = usize::MAX;

    fn places(things: &[(f32, usize)], columns: usize) -> (Vec<(f32, f32)>, f32) {
        let things: Vec<_> = things.iter().map(|(height, across)| (px(*height), *across)).collect();
        let (places, height) = arrange(&things, columns, px(100.), size(px(10.), px(4.)));
        (places.into_iter().map(|place| (place.x.as_f32(), place.y.as_f32())).collect(), height.as_f32())
    }

    #[test]
    fn everything_goes_where_there_is_the_most_room() {
        let (all, height) = places(&[(50., ALL), (80., 1), (30., 1), (30., 1), (20., ALL)], 2);
        assert_eq!(all, [(0., 0.), (0., 54.), (110., 54.), (110., 88.), (0., 138.)]);
        assert_eq!(height, 158.);
    }

    #[test]
    fn something_can_stand_beside_what_takes_several_columns() {
        let (all, height) = places(&[(60., 2), (80., 1), (20., 1), (10., 2)], 3);
        assert_eq!(all, [(0., 0.), (220., 0.), (0., 64.), (110., 84.)]);
        assert_eq!(height, 94.);
        assert_eq!(places(&[(60., 2), (80., 1)], 2).0, [(0., 0.), (0., 64.)]);
    }

    #[test]
    fn what_is_left_above_something_wide_is_filled_up() {
        // The third one fits there, and the fourth one would push the wide one down.
        let (all, _) = places(&[(60., 1), (10., ALL), (40., 1), (30., 1)], 2);
        assert_eq!(all, [(0., 0.), (0., 64.), (110., 0.), (0., 78.)]);
    }

    #[test]
    fn one_column_is_a_list() {
        let (all, height) = places(&[(50., 1), (10., ALL), (30., 1)], 1);
        assert_eq!(all, [(0., 0.), (0., 54.), (0., 68.)]);
        assert_eq!(height, 98.);
        assert_eq!(places(&[], 3).1, 0.);
    }

    #[test]
    fn what_is_empty_leaves_no_gap() {
        assert_eq!(places(&[(50., 1), (0., 1), (30., 1)], 1).1, 84.);
    }
}
