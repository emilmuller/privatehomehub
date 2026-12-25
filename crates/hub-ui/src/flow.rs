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
/// So much more room it takes for something to stand below what looks different.
const APART: Pixels = px(56.);
/// Lines at the end of a column that nearly end where the page does go there, so that they stand in rows.
const NEARLY: Pixels = px(32.);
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
        turn: 0,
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
    turn: usize,
    things: Vec<Thing>,
}

/// What looks alike stands below each other, so that boxes do not take turns with what has no edges.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    Card,
    Line,
}

struct Thing {
    id: SharedString,
    shape: Shape,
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

    /// As long as this is the same, everything keeps its column while other things come and go.
    pub fn turn(mut self, turn: usize) -> Self {
        self.turn = turn;
        self
    }

    /// As wide as so many columns with what is between them, or as the page if there are not that many.
    pub fn thing(
        mut self,
        columns: usize,
        shape: Shape,
        id: impl Into<SharedString>,
        content: impl IntoElement,
    ) -> Self {
        let (id, content) = (id.into(), content.into_any_element());
        self.things.push(Thing { id, shape, across: columns.max(1), content });
        self
    }
}

/// How wide that many columns are.
fn width(across: usize, columns: usize, column: Pixels, gap: Pixels, whole: Pixels) -> Pixels {
    if across >= columns { whole } else { (column + gap) * across as f32 - gap }
}

/// What [`arrange`] has to know about a thing.
struct Block {
    height: Pixels,
    /// How many columns it takes.
    across: usize,
    shape: Shape,
    /// The first of them, if it stands somewhere already.
    column: Option<usize>,
}

/// In which column everything begins and how far down, and how high all of it is.
fn arrange(things: &[Block], columns: usize, below: Pixels) -> (Vec<(usize, Pixels)>, Pixels) {
    /// Where the next thing would begin in each column, between two that take all of them.
    struct Part {
        ends: Vec<Pixels>,
        /// What is above that.
        above: Vec<Option<Shape>>,
        /// Where the wide one below begins.
        until: Option<Pixels>,
    }
    impl Part {
        fn from(top: Pixels, columns: usize) -> Self {
            Self { ends: vec![top; columns], above: vec![None; columns], until: None }
        }

        fn top(&self, column: usize, across: usize) -> Pixels {
            self.ends[column..column + across].iter().copied().fold(px(0.), Pixels::max)
        }

        /// Its own column, or the first of those with the most room, so that things are read from left to right.
        fn column(&self, thing: &Block) -> usize {
            if let Some(column) = thing.column {
                return column;
            }
            let room = |column: usize| {
                let top = self.top(column, thing.across);
                let above = &self.above[column..column + thing.across];
                let is_apart = above.iter().flatten().any(|above| *above != thing.shape);
                if is_apart { top + APART } else { top }
            };
            let places = (0..=self.ends.len() - thing.across).map(|column| (column, room(column)));
            places.reduce(|best, next| if next.1 + px(0.5) < best.1 { next } else { best }).unwrap_or_default().0
        }
    }
    let mut parts = vec![Part::from(px(0.), columns)];
    let mut places: Vec<(usize, Pixels)> = Vec::with_capacity(things.len());
    // What stands in each column of the last part.
    let mut stacks: Vec<Vec<usize>> = vec![vec![]; columns];
    for thing in things {
        // What has no height takes no room either.
        let after = |top: Pixels| if thing.height > px(0.) { top + thing.height + below } else { top };
        let last = parts.len() - 1;
        if thing.across >= columns {
            let top = parts[last].top(0, columns);
            parts[last].until = Some(top);
            parts.push(Part::from(after(top), columns));
            stacks.iter_mut().for_each(Vec::clear);
            places.push((0, top));
            continue;
        }
        let fits = |part: &Part| {
            let end = after(part.top(part.column(thing), thing.across));
            part.until.is_none_or(|until| end <= until + px(0.5))
        };
        let at = parts.iter().position(fits).unwrap_or(last);
        let part = &mut parts[at];
        let column = part.column(thing);
        if at == last && thing.height > px(0.) {
            stacks[column..column + thing.across].iter_mut().for_each(|stack| stack.push(places.len()));
        }
        let top = part.top(column, thing.across);
        part.ends[column..column + thing.across].fill(after(top));
        part.above[column..column + thing.across].fill(Some(thing.shape));
        places.push((column, top));
    }
    let mut end = parts.iter().flat_map(|part| &part.ends).copied().fold(px(0.), Pixels::max);
    let ends = parts.last().map(|part| part.ends.clone()).unwrap_or_default();
    // The lines at the end of each column. They stand in rows with those beside them, however many words each one has.
    let is_line = |index: &&usize| things[**index].shape == Shape::Line && things[**index].across == 1;
    let lines = |stack: &[usize]| stack.iter().rev().take_while(is_line).count();
    // Those that begin where the page does are in rows from there on.
    let first: Vec<&[usize]> = stacks.iter().map(Vec::as_slice).filter(|stack| lines(stack) == stack.len()).collect();
    let mut top = first.iter().filter_map(|stack| Some(places[*stack.first()?].1)).fold(px(0.), Pixels::max);
    for row in 0..first.iter().map(|stack| stack.len()).max().unwrap_or_default() {
        let row: Vec<usize> = first.iter().filter_map(|stack| stack.get(row).copied()).collect();
        row.iter().for_each(|index| places[*index].1 = top);
        top += row.iter().map(|index| things[*index].height).fold(px(0.), Pixels::max) + below;
        end = end.max(top);
    }
    // Those below something else are in rows up from the end of the page, if they nearly end there.
    let is_last = |stack: &[usize], its_end: Pixels| lines(stack) < stack.len() && end - its_end <= NEARLY;
    let last = stacks.iter().zip(ends).filter(|(stack, its_end)| is_last(stack, *its_end));
    let last: Vec<&[usize]> = last.map(|(stack, _)| &stack[stack.len() - lines(stack)..]).collect();
    // How far above the end each row begins.
    let mut above = vec![px(0.)];
    for row in 1..=last.iter().map(|lines| lines.len()).max().unwrap_or_default() {
        let heights = last.iter().filter_map(|lines| Some(things[lines[lines.len().checked_sub(row)?]].height));
        above.push(above[row - 1] + heights.fold(px(0.), Pixels::max) + below);
    }
    let ends = last.iter().filter_map(|lines| Some(places[*lines.first()?].1 + above[lines.len()]));
    let end = ends.fold(end, Pixels::max);
    for lines in last {
        for (at, index) in lines.iter().enumerate() {
            places[*index].1 = end - above[lines.len() - at];
        }
    }
    (places, if end > px(0.) { end - below } else { end })
}

/// Where something stands.
#[derive(Clone, PartialEq)]
struct Stands {
    id: SharedString,
    across: usize,
    shape: Shape,
    column: usize,
}

/// Which column everything keeps. Nothing does if what stood here before is in another order or has another size now,
/// because then somebody wanted it to move.
fn kept(before: &[Stands], now: &[(SharedString, usize, Shape)]) -> Vec<Option<usize>> {
    let find = |id: &SharedString| before.iter().find(|stands| stands.id == *id);
    let old = before.iter().filter(|stands| now.iter().any(|(id, ..)| *id == stands.id));
    let same = now.iter().filter(|(id, ..)| find(id).is_some());
    let is_same = old.map(|stands| (&stands.id, stands.across, stands.shape)).eq(same.map(|(id, a, s)| (id, *a, *s)));
    now.iter().map(|(id, ..)| find(id).filter(|_| is_same).map(|stands| stands.column)).collect()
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
    /// For which turn and how many columns this is.
    turn: (usize, usize),
    stands: Vec<Stands>,
}

pub struct Laid {
    places: Vec<Point<Pixels>>,
    stands: Vec<Stands>,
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
        let turn = (self.turn, self.columns);
        let (known, before): (HashMap<SharedString, Glide>, Vec<Stands>) = id
            .map(|id| {
                window.with_element_state(id, |known: Option<Known>, _| {
                    let known = known.unwrap_or_default();
                    let before = if known.turn == turn { known.stands.clone() } else { vec![] };
                    ((known.glides.clone(), before), known)
                })
            })
            .unwrap_or_default();
        let still = cx.reduce_motion();
        let all: Vec<_> = self.things.iter().map(|it| (it.id.clone(), it.across.min(self.columns), it.shape)).collect();
        let mut blocks = Vec::with_capacity(all.len());
        for (thing, column) in self.things.iter_mut().zip(kept(&before, &all)) {
            let width = width(thing.across, self.columns, self.column, self.gap.width, self.width);
            // It is drawn for the first time in a moment, and nobody has seen it yet.
            let light = if still { 1. } else { known.get(&thing.id).map_or(0., Glide::light) };
            let inside = std::mem::replace(&mut thing.content, div().into_any_element());
            thing.content = div()
                .w(width)
                .flex()
                .flex_col()
                .when(light < 1., |this| this.opacity(light))
                .child(inside)
                .into_any_element();
            let room = size(AvailableSpace::Definite(width), AvailableSpace::MinContent);
            let height = thing.content.layout_as_root(room, window, cx).height;
            blocks.push(Block { height, across: thing.across, shape: thing.shape, column });
        }
        let (places, height) = arrange(&blocks, self.columns, self.gap.height);
        let stand =
            |((id, across, shape), (column, _)): (_, &(usize, Pixels))| Stands { id, across, shape, column: *column };
        let stands = all.into_iter().zip(&places).map(stand).collect();
        let point = |(column, top)| point((self.column + self.gap.width) * column as f32, top);
        let places = places.into_iter().map(point).collect();
        let style = Style {
            size: Size { width: self.width.into(), height: height.into() },
            flex_shrink: 0.,
            ..Style::default()
        };
        (window.request_layout(style, [], cx), Laid { places, stands, height })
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
                let (width, turn) = (self.width, (self.turn, self.columns));
                let stands = std::mem::take(&mut laid.stands);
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
                    let rises = |glide: &Glide| if still { px(0.) } else { RISES * (1. - glide.light()) };
                    let now = glides.iter().map(|(_, glide)| glide.now() + point(px(0.), rises(glide))).collect();
                    let moves = !still && glides.iter().any(|(_, glide)| !glide.is_there());
                    known = Known { glides: glides.into_iter().collect(), width, turn, stands };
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
    use super::Shape::{Card, Line};
    use super::*;

    const ALL: usize = usize::MAX;

    fn places(things: &[(f32, usize)], columns: usize) -> (Vec<(f32, f32)>, f32) {
        let things: Vec<_> = things.iter().map(|(height, across)| (*height, *across, Card, None)).collect();
        shaped(&things, columns)
    }

    fn shaped(things: &[(f32, usize, Shape, Option<usize>)], columns: usize) -> (Vec<(f32, f32)>, f32) {
        let block = |(height, across, shape, column): &_| Block {
            height: px(*height),
            across: *across,
            shape: *shape,
            column: *column,
        };
        let things: Vec<_> = things.iter().map(block).collect();
        let (places, height) = arrange(&things, columns, px(4.));
        (places.into_iter().map(|(column, top)| (column as f32 * 110., top.as_f32())).collect(), height.as_f32())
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
    fn what_looks_alike_stands_below_each_other() {
        // There is a little more room below the card.
        let (all, _) = shaped(&[(50., 1, Card, None), (60., 1, Line, None), (40., 1, Line, None)], 2);
        assert_eq!(all, [(0., 0.), (110., 0.), (110., 64.)]);
        // Much more is worth it.
        let (all, _) = shaped(&[(50., 1, Card, None), (140., 1, Line, None), (40., 1, Line, None)], 2);
        assert_eq!(all, [(0., 0.), (110., 0.), (0., 54.)]);
    }

    #[test]
    fn lines_at_the_end_stand_in_one_row() {
        let things = [(100., 1, Card, None), (90., 1, Card, None), (30., 1, Line, None), (30., 1, Line, Some(0))];
        let (all, height) = shaped(&things, 2);
        assert_eq!(all, [(0., 0.), (110., 0.), (110., 104.), (0., 104.)]);
        assert_eq!(height, 134.);
        // A card keeps its place, and so does what ends much higher.
        let (all, _) = shaped(&[(100., 1, Card, None), (90., 1, Card, None)], 2);
        assert_eq!(all, [(0., 0.), (110., 0.)]);
        let (all, _) = shaped(&[(200., 1, Card, None), (90., 1, Card, None), (30., 1, Line, Some(1))], 2);
        assert_eq!(all[2], (110., 94.));
        let (all, _) = shaped(&[(50., 1, Line, None), (30., 1, Line, None)], 2);
        assert_eq!(all, [(0., 0.), (110., 0.)]);
    }

    #[test]
    fn lines_with_more_words_stay_in_their_row() {
        // Two below each card, and one of them is higher.
        let line = |height, column| (height, 1, Line, Some(column));
        let cards = [(100., 1, Card, Some(0)), (96., 1, Card, Some(1))];
        let (all, height) = shaped(&[cards[0], cards[1], line(30., 0), line(30., 1), line(30., 0), line(46., 1)], 2);
        assert_eq!(all[2..], [(0., 104.), (110., 104.), (0., 138.), (110., 138.)]);
        assert_eq!(height, 184.);
        // The same where the page begins, and what stands alone at the end stays there.
        let (all, height) = shaped(&[line(46., 0), line(30., 1), line(30., 0), line(30., 1), line(30., 0)], 2);
        assert_eq!(all, [(0., 0.), (110., 0.), (0., 50.), (110., 50.), (0., 84.)]);
        assert_eq!(height, 114.);
    }

    #[test]
    fn what_is_there_stays_in_its_column() {
        // The one that was above the last one is gone, and the first one is new.
        let (all, _) = shaped(&[(30., 1, Card, None), (50., 1, Card, Some(0)), (20., 1, Card, Some(1))], 2);
        assert_eq!(all, [(0., 0.), (0., 34.), (110., 0.)]);
    }

    #[test]
    fn something_moves_if_somebody_wants_it_to() {
        let stands = |id: &'static str, column| Stands { id: id.into(), across: 1, shape: Card, column };
        let before = [stands("a", 0), stands("b", 1), stands("c", 1)];
        let kept = |now: &[&'static str]| {
            let now: Vec<_> = now.iter().map(|id| (SharedString::from(*id), 1, Card)).collect();
            kept(&before, &now)
        };
        assert_eq!(kept(&["a", "c"]), [Some(0), Some(1)]);
        assert_eq!(kept(&["a", "new", "b", "c"]), [Some(0), None, Some(1), Some(1)]);
        assert_eq!(kept(&["b", "a", "c"]), [None; 3]);
        let larger = [("a".into(), 2, Card), ("b".into(), 1, Card)];
        assert_eq!(super::kept(&before, &larger), [None; 2]);
    }

    #[test]
    fn what_is_empty_leaves_no_gap() {
        assert_eq!(places(&[(50., 1), (0., 1), (30., 1)], 1).1, 84.);
    }
}
