//! Lists whose lines glide to their new places when one comes, goes or moves, so that everybody sees what happened to
//! them.

use std::{
    collections::{HashMap, HashSet},
    hash::Hash,
    iter::Peekable,
};

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Bounds, Display, Div, Element, ElementId, FlexDirection, GlobalElementId, InspectorElementId,
    LayoutId, Length, Pixels, Pose, Size, Style, Window, div, point, posed, px, relative,
};
use web_time::Instant;

use crate::{
    motion::{Glide, MAKES_WAY, MOVES, Moves as _, ROOM},
    smooth::{Smooth, smooth},
    turn::came_with_page,
};

/// Lines below each other with `gap` between them, each with a key that nothing else in the list has. When one of them is
/// gone, new or somewhere else in the next frame, all others glide from where they were, a new one appears, and what is
/// below the list glides along.
///
/// ```ignore
/// in_order("devices", px(0.), devices.iter().map(|device| (device.id, self.device(device, cx))))
/// ```
pub fn in_order<K: Into<ElementId>, E: IntoElement>(
    id: impl Into<ElementId>,
    gap: Pixels,
    lines: impl IntoIterator<Item = (K, E)>,
) -> Smooth {
    let id = id.into();
    let lines = lines.into_iter().map(|(key, line)| (key.into(), line.into_any_element())).collect();
    smooth(id.clone()).as_list().child(InOrder { id, gap, lines })
}

/// One line of a tree, for [`branches`].
pub struct Branch {
    /// Nothing else in the tree has it.
    pub key: ElementId,
    pub line: AnyElement,
    pub depth: usize,
    /// For a line that has others in it: whether it is open.
    pub opens: Option<bool>,
}

/// A tree as a list of lines with `gap` between them, each one followed by those in it. When somebody opens or closes one
/// of them, what is in it unfolds and what is below it glides along. The lines in a closed one can be left out, except
/// right after it was open ([`JustClosed`](crate::JustClosed)).
pub fn branches(id: impl Into<ElementId>, gap: Pixels, lines: impl IntoIterator<Item = Branch>) -> Smooth {
    fn below(id: ElementId, depth: usize, gap: Pixels, lines: &mut Peekable<impl Iterator<Item = Branch>>) -> Smooth {
        let mut all = Vec::new();
        while let Some(Branch { key, line, depth, opens }) = lines.next_if(|branch| branch.depth >= depth) {
            let inside = opens.map(|is_open| {
                let inside = below((key.clone(), "inside").into(), depth + 1, gap, lines);
                inside.in_gap(gap).as_list().folded(!is_open)
            });
            all.push((key, div().flex().flex_col().gap(gap).child(line).children(inside)));
        }
        in_order(id, gap, all)
    }
    below(id.into(), 0, gap, &mut lines.into_iter().peekable())
}

struct InOrder {
    id: ElementId,
    gap: Pixels,
    lines: Vec<(ElementId, AnyElement)>,
}

/// Where a line is, seen from the top of the list, and how it gets there.
#[derive(Clone, Debug)]
struct Spot {
    key: ElementId,
    top: Pixels,
    height: Pixels,
    from: Option<Way>,
    /// Since when it's there, if it came into a list that was there already.
    new: Option<Instant>,
}

/// How far away from its place something was when it began to glide, when that was, and how it glides.
#[derive(Clone, Copy, Debug)]
struct Way {
    long: Pixels,
    since: Instant,
    glide: Glide,
}

impl Way {
    fn left(self, now: Instant) -> Pixels {
        self.long * (1. - share(self.glide, self.since, now))
    }
}

/// How far something is that began then, from 0 to 1.
fn share(glide: Glide, since: Instant, now: Instant) -> f32 {
    glide.share(now.saturating_duration_since(since))
}

/// Whether some that are in both lists follow each other in another order now.
fn is_sorted_anew<K: Eq + Hash>(before: &[K], now: &[K]) -> bool {
    let (old, new): (HashSet<_>, HashSet<_>) = (before.iter().collect(), now.iter().collect());
    let before = before.iter().filter(|key| new.contains(key));
    before.ne(now.iter().filter(|key| old.contains(key)))
}

/// The one that goes the longest way is what somebody looks at. When two change places, it's the one that goes up.
fn on_top(way: Pixels) -> (Pixels, Pixels) {
    (way.abs(), way)
}

impl Spot {
    fn away(&self, now: Instant) -> Pixels {
        self.from.map_or(px(0.), |way| way.left(now))
    }

    /// How much of it lies under others that go a longer way, from 0 to 1. What passes over something is see-through, and
    /// nobody can read two lines in the same place.
    fn covered(&self, all: &[Self], now: Instant) -> f32 {
        let way = |spot: &Self| on_top(spot.from.map_or(px(0.), |way| way.long));
        let ends = |spot: &Self| {
            let top = spot.top + spot.away(now);
            (top, top + spot.height)
        };
        let (top, bottom) = ends(self);
        let over = all.iter().filter(|other| way(other) > way(self)).map(|other| {
            let (over, under) = ends(other);
            (bottom.min(under) - top.max(over)).max(px(0.)) / self.height.max(px(1.))
        });
        over.fold(0., f32::max).min(1.)
    }

    /// Forgets what is over.
    fn at(mut self, now: Instant) -> Self {
        self.from = self.from.filter(|way| share(way.glide, way.since, now) < 1.);
        self.new = self.new.filter(|since| share(ROOM, *since, now) < 1.);
        self
    }
}

/// Where the lines are from now on. They only glide when the list itself changed: when one of them gets higher, the layout
/// pushes the others along already.
fn next(before: Option<&[Spot]>, lines: &[(ElementId, Pixels, Pixels)], now: Instant) -> Vec<Spot> {
    let old = before.unwrap_or_default();
    let is_same = old.iter().map(|spot| &spot.key).eq(lines.iter().map(|(key, ..)| key));
    let find = |key: &ElementId| old.iter().find(|spot| spot.key == *key);
    // Something else entirely is a new list. Its lines come together with it.
    let is_other = before.is_none() || (!old.is_empty() && !lines.iter().any(|(key, ..)| find(key).is_some()));
    let keys = |spots: &[Spot]| spots.iter().map(|spot| spot.key.clone()).collect::<Vec<_>>();
    let new: Vec<_> = lines.iter().map(|(key, ..)| key.clone()).collect();
    let glide = if !is_same && is_sorted_anew(&keys(old), &new) { MOVES } else { ROOM };
    let spots = lines.iter().map(|(key, top, height)| {
        let (key, top, height) = (key.clone(), *top, *height);
        match find(&key) {
            Some(spot) if is_same => Spot { top, height, ..spot.clone() },
            Some(spot) => {
                let way = Way { long: spot.top + spot.away(now) - top, since: now, glide };
                Spot { key, top, height, from: (way.long != px(0.)).then_some(way), new: spot.new }
            }
            None => Spot { key, top, height, from: None, new: (!is_other).then_some(now) },
        }
    });
    spots.map(|spot| spot.at(now)).collect()
}

impl Element for InOrder {
    type RequestLayoutState = Vec<LayoutId>;
    /// How far away from its place each line is.
    type PrepaintState = Vec<Pixels>;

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
    ) -> (LayoutId, Vec<LayoutId>) {
        let now = window.glide_time(cx);
        let before = before(id, window);
        let old = before.as_deref().unwrap_or_default();
        // What is new is only known once it's laid out. It is as good as not there yet.
        let is_new = |key: &ElementId| before.is_some() && !old.iter().any(|spot| spot.key == *key);
        let is_other = !old.is_empty() && self.lines.iter().all(|(key, _)| is_new(key));
        if let Some(id) = id.filter(|_| is_other && !self.lines.is_empty()) {
            window.exchange_all_in(id);
        }
        let places = self.lines.iter_mut().map(|(key, line)| {
            let shown = match old.iter().find(|spot| spot.key == *key) {
                Some(spot) => spot.new.map_or(1., |since| share(ROOM, since, now)) * (1. - spot.covered(old, now)),
                None if is_new(key) && !is_other => 0.,
                None => 1.,
            };
            let inside = std::mem::replace(line, gpui_kit::Empty.into_any_element());
            let is_there = shown == 1. || cx.reduce_motion() || came_with_page();
            let whole = div().flex().flex_col().flex_none().w_full().child(inside);
            let whole = if is_there { whole } else { whole.opacity(shown) };
            // One that is taken out fades where it was, while the others close up.
            *line = posed((key.clone(), "line"), whole).goes_from_within(Pose::AWAY, MAKES_WAY).into_any_element();
            line.request_layout(window, cx)
        });
        let places: Vec<_> = places.collect();
        let style = Style {
            display: Display::Flex,
            flex_direction: FlexDirection::Column,
            flex_shrink: 0.,
            gap: Size { width: px(0.).into(), height: self.gap.into() },
            size: Size { width: relative(1.).into(), height: Length::Auto },
            ..Style::default()
        };
        (window.request_layout(style, places.iter().copied(), cx), places)
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        places: &mut Vec<LayoutId>,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<Pixels> {
        let now = window.glide_time(cx);
        let before = before(id, window);
        let lines = self.lines.iter().zip(places).map(|((key, _), place)| {
            let line = window.layout_bounds(*place);
            (key.clone(), line.top() - bounds.top(), line.size.height)
        });
        let spots = next(before.as_deref(), &lines.collect::<Vec<_>>(), now);
        if spots.iter().any(|spot| spot.from.is_some() || spot.new.is_some()) && !cx.reduce_motion() {
            window.request_animation_frame();
        }
        let away: Vec<_> = spots.iter().map(|spot| if cx.reduce_motion() { px(0.) } else { spot.away(now) }).collect();
        if let Some(id) = id {
            window.with_element_state(id, |_: Option<Option<Vec<Spot>>>, _| ((), Some(spots)));
        }
        for ((_, line), away) in self.lines.iter_mut().zip(&away) {
            window.with_element_offset(point(px(0.), *away), |window| line.prepaint(window, cx));
        }
        away
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Vec<LayoutId>,
        away: &mut Vec<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let mut lines: Vec<_> = self.lines.iter_mut().zip(away).collect();
        lines.sort_by_key(|(_, away)| on_top(**away));
        for ((_, line), _) in lines {
            line.paint(window, cx);
        }
    }
}

fn before(id: Option<&GlobalElementId>, window: &mut Window) -> Option<Vec<Spot>> {
    window.with_element_state(id?, |spots: Option<Option<Vec<Spot>>>, _| {
        let spots = spots.flatten();
        (spots.clone(), spots)
    })
}

/// The same for a list that only draws what is in view, such as a `uniform_list`, with one or more cells in a row. The page
/// keeps it, tells it what is in the list each time before that is drawn, and draws each cell with [`Order::cell`].
pub struct Order<K> {
    keys: Vec<K>,
    columns: usize,
    look: usize,
    moves: HashMap<K, Move>,
    glide: Glide,
    since: Instant,
    /// How far everything is, for the cells that are drawn now.
    share: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Move {
    /// So many columns and rows away.
    From(f32, f32),
    New,
}

/// Nobody can follow what comes from further away than this many rows.
const FAR: f32 = 12.;

impl<K> Default for Order<K> {
    fn default() -> Self {
        let (glide, since) = (ROOM, Instant::now());
        Self { keys: Vec::new(), columns: 1, look: 0, moves: HashMap::new(), glide, since, share: 1. }
    }
}

impl<K: Clone + Eq + Hash> Order<K> {
    /// What is in the list now. `look` says what the cells look like. In another look, nothing is where it was.
    pub fn set(&mut self, look: usize, columns: usize, keys: impl Iterator<Item = K>, window: &mut Window, cx: &App) {
        let now = window.glide_time(cx);
        self.change(look, columns.max(1), keys.collect(), now);
        self.share = share(self.glide, self.since, now);
        if cx.reduce_motion() {
            self.moves.clear();
        }
        if !self.moves.is_empty() {
            window.request_animation_frame();
        }
    }

    fn change(&mut self, look: usize, columns: usize, keys: Vec<K>, now: Instant) {
        let left = 1. - share(self.glide, self.since, now);
        if left == 0. {
            self.moves.clear();
        }
        if self.look != look || self.columns == columns && self.keys == keys {
            if self.look != look {
                (self.look, self.columns, self.keys) = (look, columns, keys);
                self.moves.clear();
            }
            return;
        }
        let cell = |at: usize, columns: usize| ((at % columns) as f32, (at / columns) as f32);
        let old: HashMap<&K, usize> = self.keys.iter().enumerate().map(|(at, key)| (key, at)).collect();
        // Something else entirely is a new list. What is in it comes together with it.
        let is_other = !keys.iter().any(|key| old.contains_key(key));
        let moves = keys.iter().enumerate().filter_map(|(at, key)| {
            let (column, row) = cell(at, columns);
            let Some(before) = old.get(key) else { return (!is_other).then(|| (key.clone(), Move::New)) };
            let (old_column, old_row) = cell(*before, self.columns);
            let (still_across, still_down) = match self.moves.get(key) {
                Some(Move::From(across, down)) => (across * left, down * left),
                _ => (0., 0.),
            };
            let (across, down) = (old_column + still_across - column, old_row + still_down - row);
            (across != 0. || down != 0.).then(|| (key.clone(), Move::From(across, down.clamp(-FAR, FAR))))
        });
        self.moves = moves.collect();
        self.glide = if is_sorted_anew(&self.keys, &keys) { MOVES } else { ROOM };
        (self.columns, self.keys, self.since) = (columns, keys, now);
    }

    /// Puts something on its way to its place. `size` is that of a cell with the gap after it.
    pub fn cell(&self, key: &K, size: Size<Pixels>, item: Div) -> Div {
        let share = self.share;
        match self.moves.get(key) {
            Some(Move::From(across, down)) if share < 1. => {
                let left = 1. - share;
                // What goes over others is hard to read on the way, and so are they.
                let goes_far = down.abs() > 1. || across.abs() > 1.;
                let item = if goes_far { item.opacity(1. - 3.2 * share * left) } else { item };
                item.relative().left(size.width * (across * left)).top(size.height * (down * left))
            }
            Some(Move::New) if share < 1. => item.opacity(share),
            _ => item,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn lines(all: &[(&'static str, f32)]) -> Vec<(ElementId, Pixels, Pixels)> {
        all.iter().map(|(key, top)| (ElementId::from(*key), px(*top), px(40.))).collect()
    }

    fn away(spots: &[Spot], now: Instant) -> Vec<f32> {
        spots.iter().map(|spot| spot.away(now).round().into()).collect()
    }

    #[test]
    fn the_lines_below_a_deleted_one_close_the_gap() {
        let start = Instant::now();
        let all = next(None, &lines(&[("a", 0.), ("b", 40.), ("c", 80.)]), start);
        assert!(all.iter().all(|spot| spot.new.is_none() && spot.from.is_none()), "they came with the page");
        let less = next(Some(&all), &lines(&[("a", 0.), ("c", 40.)]), start);
        assert_eq!(away(&less, start), [0., 40.], "it begins where it was");
        let done = next(Some(&less), &lines(&[("a", 0.), ("c", 40.)]), start + Duration::from_millis(400));
        assert!(done.iter().all(|spot| spot.from.is_none()));
    }

    #[test]
    fn the_newest_goes_to_the_top_and_the_others_make_room() {
        let start = Instant::now();
        let all = next(None, &lines(&[("a", 0.), ("b", 40.), ("c", 80.)]), start);
        let moved = next(Some(&all), &lines(&[("c", 0.), ("a", 40.), ("b", 80.)]), start);
        assert_eq!(away(&moved, start), [80., -40., -40.]);
        // Another one comes when they are halfway: nothing jumps.
        let later = start + Duration::from_millis(100);
        assert!(moved[0].covered(&moved, start + Duration::from_millis(50)) == 0., "it's on top");
        assert!(moved[2].covered(&moved, start + Duration::from_millis(50)) > 0., "the one it passes makes way");
        let was: Vec<_> = moved.iter().map(|spot| spot.top + spot.away(later)).collect();
        let more = next(Some(&moved), &lines(&[("d", 0.), ("c", 40.), ("a", 80.), ("b", 120.)]), later);
        assert!(more[0].new.is_some());
        let is: Vec<_> = more[1..].iter().map(|spot| spot.top + spot.away(later)).collect();
        assert_eq!(was, is);
    }

    #[test]
    fn a_line_that_gets_higher_pushes_the_others_without_a_delay() {
        let start = Instant::now();
        let all = next(None, &lines(&[("a", 0.), ("b", 40.)]), start);
        assert_eq!(away(&next(Some(&all), &lines(&[("a", 0.), ("b", 52.)]), start), start), [0., 0.]);
    }

    #[test]
    fn another_list_is_there_at_once() {
        let start = Instant::now();
        let one = next(None, &lines(&[("a", 0.), ("b", 40.)]), start);
        assert!(next(Some(&one), &lines(&[("x", 0.), ("y", 40.)]), start).iter().all(|spot| spot.new.is_none()));
        let first = next(Some(&[]), &lines(&[("a", 0.)]), start);
        assert!(first[0].new.is_some(), "the first one in an empty list appears");
    }
    #[test]
    fn cells_go_to_the_next_row_and_come_back() {
        let start = Instant::now();
        let mut order = Order::default();
        order.change(0, 2, vec!["a", "b", "c"], start);
        assert!(order.moves.is_empty(), "the first ones come with the page");
        order.change(0, 2, vec!["new", "a", "b", "c"], start);
        assert_eq!(order.moves["a"], Move::From(-1., 0.));
        assert_eq!(order.moves["b"], Move::From(1., -1.));
        assert_eq!(order.moves["new"], Move::New);
        order.change(0, 2, vec!["new", "a", "b", "c"], start + Duration::from_millis(100));
        assert!(!order.moves.is_empty(), "drawing it again doesn't stop it");
        order.change(0, 2, vec!["new", "a", "b", "c"], start + Duration::from_millis(400));
        assert!(order.moves.is_empty());
        order.change(1, 1, vec!["new", "a", "b", "c"], start + Duration::from_millis(400));
        assert!(order.moves.is_empty(), "another look is another list");
        order.change(1, 1, vec!["x", "y"], start + Duration::from_millis(400));
        assert!(order.moves.is_empty(), "so is another folder");
    }
}
