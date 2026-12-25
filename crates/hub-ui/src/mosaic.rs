//! Tiles of different sizes that fill a page together, without a hole between them. When one comes, goes or changes its
//! size, the others glide to where they stand then.
//!
//! [`fill_page`] finds out who stands where, and [`mosaic`] draws it. Every tile says which shapes it can have and how much
//! it likes each of them, so nobody has to know what else is on the page.

use std::{cell, collections::HashMap, rc::Rc};

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, AvailableSpace, Bounds, ElementId, GlobalElementId, InspectorElementId, LayoutId, Pixels, Point,
    SharedString, Size, SpringConfig, Style, Window, div, px, relative, size,
};

use crate::spring::{Spring, Springs};

/// So many columns there are at most.
pub const MOST_COLUMNS: usize = 6;
/// What it costs to be as wide or as high as nobody asked for, so that there is always a way to fill the page.
const STRETCHED: f32 = 4.;
/// What it costs to leave a column at the side empty.
const NARROWER: f32 = 1.2;
/// What a row costs that is only there after scrolling.
const TOO_HIGH: f32 = 1.6;
/// What it costs to stand before something more important.
const BEFORE: f32 = 0.7;
/// What it costs to go somewhere else than where somebody has seen it.
const MOVED: f32 = 0.5;
/// So many ways are tried at most. The first ones are the best already for nearly every page.
const TRIES: usize = 24_000;

/// How many columns and rows a tile takes, and how little it likes that. 0 is what it wants to be.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shape {
    pub across: usize,
    pub down: usize,
    pub cost: f32,
}

pub const fn shape(across: usize, down: usize, cost: f32) -> Shape {
    Shape { across, down, cost }
}

/// Where a tile stands, counted in columns and rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cell {
    pub column: usize,
    pub row: usize,
    pub across: usize,
    pub down: usize,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Filled {
    /// In the order of the tiles.
    pub cells: Vec<Cell>,
    pub columns: usize,
    pub rows: usize,
}

/// Fills as many of the `columns` as look good, the first tile first. `rows` is how many can be seen at once, and `before`
/// is where the same tiles stood, if they did. There are few tiles, so it takes less than a millisecond.
pub fn fill_page(tiles: &[&[Shape]], columns: usize, rows: usize, before: &[Option<Cell>]) -> Filled {
    let columns = columns.clamp(1, MOST_COLUMNS);
    let mut best: Option<(f32, Filled)> = None;
    for wide in (1..=columns).rev() {
        let shapes = tiles.iter().map(|shapes| all_shapes(shapes, wide)).collect::<Vec<_>>();
        let least = shapes.iter().map(|shapes| shapes.first().map_or(0., |shape| shape.cost)).collect();
        let mut search = Search {
            shapes: &shapes,
            least,
            before,
            columns: wide,
            rows,
            taken: Vec::new(),
            cells: vec![None; tiles.len()],
            tries: TRIES / columns,
            best: best.take(),
        };
        search.fill((columns - wide) as f32 * NARROWER);
        best = search.best;
    }
    best.map(|(_, filled)| filled).unwrap_or_default()
}

/// The ones it likes, and those that it takes if there is no other way. The best ones come first.
fn all_shapes(wanted: &[Shape], columns: usize) -> Vec<Shape> {
    let mut all: Vec<Shape> = wanted.iter().filter(|shape| shape.across <= columns).copied().collect();
    let least = wanted.iter().map(|shape| shape.down).min().unwrap_or(1);
    for across in 1..=columns {
        if all.iter().all(|shape| (shape.across, shape.down) != (across, least)) {
            all.push(shape(across, least, STRETCHED));
        }
    }
    all.sort_by(|one, other| one.cost.total_cmp(&other.cost));
    all
}

struct Search<'a> {
    shapes: &'a [Vec<Shape>],
    /// The least that each tile costs.
    least: Vec<f32>,
    before: &'a [Option<Cell>],
    columns: usize,
    rows: usize,
    /// What is taken of each row, as bits.
    taken: Vec<u32>,
    cells: Vec<Option<Cell>>,
    tries: usize,
    best: Option<(f32, Filled)>,
}

impl Search<'_> {
    /// Puts something into the first place that is free, and goes on from there.
    fn fill(&mut self, cost: f32) {
        if self.tries == 0 {
            return;
        }
        self.tries -= 1;
        let full = (1_u32 << self.columns) - 1;
        let row = self.taken.iter().position(|row| *row != full).unwrap_or(self.taken.len());
        let is_whole = row == self.taken.len();
        let left: Vec<usize> = (0..self.cells.len()).filter(|tile| self.cells[*tile].is_none()).collect();
        if left.is_empty() {
            if is_whole && self.best.as_ref().is_none_or(|(best, _)| cost < *best) {
                let cells = self.cells.iter().flatten().copied().collect();
                self.best = Some((cost, Filled { cells, columns: self.columns, rows: self.taken.len() }));
            }
            return;
        }
        let least: f32 = left.iter().map(|tile| self.least[*tile]).sum();
        if self.best.as_ref().is_some_and(|(best, _)| cost + least >= *best) {
            return;
        }
        let column = if is_whole { 0 } else { (!self.taken[row]).trailing_zeros() as usize };
        let shapes = self.shapes;
        for (later, tile) in left.iter().take(4).copied().enumerate() {
            for Shape { across, down, cost: own } in shapes[tile].iter().copied() {
                let bits = ((1_u32 << across) - 1) << column;
                let is_free = |at: usize| self.taken.get(at).is_none_or(|taken| taken & bits == 0);
                if column + across > self.columns || !(row..row + down).all(is_free) {
                    continue;
                }
                let cell = Cell { column, row, across, down };
                let high = self.taken.len().max(row + down);
                let too_high = high.saturating_sub(self.rows) - self.taken.len().saturating_sub(self.rows);
                let is_moved = self.before.get(tile).copied().flatten().is_some_and(|before| before != cell);
                let cost =
                    cost + own + later as f32 * BEFORE + too_high as f32 * TOO_HIGH + if is_moved { MOVED } else { 0. };
                let before = self.taken.len();
                self.taken.resize(high, 0);
                self.taken[row..row + down].iter_mut().for_each(|taken| *taken |= bits);
                self.cells[tile] = Some(cell);
                self.fill(cost);
                self.cells[tile] = None;
                self.taken[row..row + down].iter_mut().for_each(|taken| *taken &= !bits);
                self.taken.truncate(before);
            }
        }
    }
}

/// How large the cells are, and how far they are from each other.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Grid {
    pub cell: Size<Pixels>,
    pub gap: Pixels,
}

impl Grid {
    pub fn size(&self, across: usize, down: usize) -> Size<Pixels> {
        let long = |one: Pixels, count: usize| ((one + self.gap) * count as f32 - self.gap).max(px(0.));
        size(long(self.cell.width, across), long(self.cell.height, down))
    }

    /// Where that is, from the upper left of all of them.
    pub fn bounds(&self, cell: Cell) -> Bounds<Pixels> {
        let at = |one: Pixels, count: usize| (one + self.gap) * count as f32;
        let origin = gpui_kit::point(at(self.cell.width, cell.column), at(self.cell.height, cell.row));
        Bounds { origin, size: self.size(cell.across, cell.down) }
    }
}

/// How a tile gets to its place, with a hint of life at the end.
const GOES: SpringConfig = SpringConfig::new(300., 28., 1.);
/// How it comes into view.
const COMES: SpringConfig = SpringConfig::new(170., 24., 1.);
/// How it goes out of view.
const LEAVES: SpringConfig = SpringConfig::new(900., 60., 1.);
/// How much smaller it is in the end.
const SHRINKS: f32 = 0.08;
/// Between one and the next, when several come together, for each step away from the upper left.
const WAVE: f32 = 0.045;
/// How far below its place it begins.
const BELOW: f32 = 22.;

pub fn mosaic(id: impl Into<ElementId>, grid: Grid, filled: &Filled) -> Mosaic {
    let whole = grid.size(filled.columns, filled.rows);
    let (from_bottom, tiles) = (false, Vec::new());
    Mosaic { id: id.into(), grid, whole, from_bottom, lands: None, carried: None, leaves: None, tells: None, tiles }
}

pub struct Mosaic {
    id: ElementId,
    grid: Grid,
    whole: Size<Pixels>,
    from_bottom: bool,
    lands: Option<(SharedString, Point<Pixels>)>,
    carried: Option<Ground>,
    leaves: Option<Ground>,
    tells: Option<Rc<cell::Cell<Point<Pixels>>>>,
    tiles: Vec<Tile>,
}

type Ground = Box<dyn Fn(&mut App) -> AnyElement>;

struct Tile {
    id: SharedString,
    cell: Cell,
    ground: AnyElement,
    content: AnyElement,
}

impl Mosaic {
    /// For a page that ends at the bottom of the window. When there are more rows, the others stay where they are.
    pub fn from_bottom(mut self, from_bottom: bool) -> Self {
        self.from_bottom = from_bottom;
        self
    }

    /// Somebody has just let go of this tile here, in the window, and it glides to its place from there. Only for the
    /// one time that it is drawn after that. `carried` is what it lay on in the hand, and fades on the way.
    pub fn lands<E: IntoElement>(
        mut self,
        tile: Option<(SharedString, Point<Pixels>)>,
        carried: impl Fn(&mut App) -> E + 'static,
    ) -> Self {
        self.lands = tile;
        self.carried = Some(Box::new(move |cx| carried(cx).into_any_element()));
        self
    }

    /// Keeps in there where the upper left of all of them is in the window, once nothing moves any more.
    pub fn tells_origin(mut self, origin: &Rc<cell::Cell<Point<Pixels>>>) -> Self {
        self.tells = Some(origin.clone());
        self
    }

    /// What there is of a tile that has just gone, for the moment in which it fades.
    pub fn leaves<E: IntoElement>(mut self, ground: impl Fn(&mut App) -> E + 'static) -> Self {
        self.leaves = Some(Box::new(move |cx| ground(cx).into_any_element()));
        self
    }

    /// `ground` is what it lies on. Both are as large as the tile is at every moment. `content` begins with what there is
    /// room for in the end, see [`Grid::size`].
    pub fn tile(
        mut self,
        id: impl Into<SharedString>,
        cell: Cell,
        ground: impl IntoElement,
        content: impl IntoElement,
    ) -> Self {
        let (ground, content) = (ground.into_any_element(), content.into_any_element());
        self.tiles.push(Tile { id: id.into(), cell, ground, content });
        self
    }
}

/// Where it is, how large, and how much of it is there.
#[derive(Debug, Clone, Copy)]
struct Moving {
    now: [Spring; 4],
    light: Spring,
    /// How many seconds it still waits for the others.
    waits: f32,
}

impl Moving {
    fn bounds(&self) -> Bounds<Pixels> {
        let [x, y, w, h] = self.now.map(|side| px(side.now()));
        Bounds { origin: gpui_kit::point(x, y), size: size(w.max(px(0.)), h.max(px(0.))) }
    }
}

#[derive(Default)]
struct Known {
    springs: Springs,
    tiles: HashMap<SharedString, Moving>,
    high: Option<Spring>,
    /// Other cells put everything somewhere else at once.
    grid: Option<Grid>,
    /// Where all of it was in the window.
    origin: Point<Pixels>,
    /// The one that somebody let go of last, and how much there still is of what it lay on. It is above the others, so
    /// that it glides over them.
    landed: Option<(SharedString, Spring)>,
}

/// A tile, its cell, and where that is: left, top, width and height.
type Wanted = (SharedString, Cell, [f32; 4]);

impl Known {
    /// Goes on to this moment, and tells where everything is and how high all of it.
    fn go_on(&mut self, wanted: &[Wanted], high: f32, grid: Grid) -> Laid {
        let springs = &mut self.springs;
        let is_first = self.grid.is_none();
        if self.grid.replace(grid) != Some(grid) {
            self.high = None;
            self.tiles.retain(|known, _| wanted.iter().any(|(id, ..)| id == known));
            for (id, _, to) in wanted {
                self.tiles.entry(id.clone()).and_modify(|tile| tile.now = to.map(Spring::at));
            }
        }
        let high = springs.send(self.high.get_or_insert(Spring::at(high)), high, GOES, 0.2);
        let mut tiles = HashMap::with_capacity(wanted.len());
        for (id, cell, to) in wanted {
            // One that comes alone does not wait for anybody.
            let waits = if is_first { WAVE * (cell.column + cell.row) as f32 } else { 0. };
            let new = || Moving { now: to.map(Spring::at), light: Spring::at(0.), waits };
            let mut tile = self.tiles.remove(id).unwrap_or_else(new);
            for (side, to) in tile.now.iter_mut().zip(to) {
                springs.send(side, *to, GOES, 0.2);
            }
            // It keeps asking for pictures while it waits, because it is not where it goes.
            tile.waits = if springs.is_still() { 0. } else { (tile.waits - springs.since()).max(0.) };
            if tile.waits > 0. {
                springs.go_on();
            } else {
                springs.send(&mut tile.light, 1., COMES, 0.004);
            }
            tiles.insert(id.clone(), tile);
        }
        let mut left = Vec::new();
        for (id, mut tile) in self.tiles.drain() {
            if springs.send(&mut tile.light, 0., LEAVES, 0.01) > 0. {
                left.push(tile);
                tiles.insert(id, tile);
            }
        }
        self.tiles = tiles;
        let mut order: Vec<_> = (0..wanted.len()).collect();
        let mut carried = 0.;
        if let Some((landed, light)) = &mut self.landed {
            carried = springs.send(light, 0., GOES, 0.004).clamp(0., 1.);
            order.sort_by_key(|&tile| wanted[tile].0 == *landed);
        }
        let places = wanted.iter().map(|(id, ..)| self.tiles[id]).collect();
        Laid { places, order, carried, left, high: px(high) }
    }
}

pub struct Laid {
    places: Vec<Moving>,
    /// From the lowest to the one above all others.
    order: Vec<usize>,
    /// How much there still is of what that one lay on in the hand.
    carried: f32,
    /// Where those are that have just gone.
    left: Vec<Moving>,
    high: Pixels,
}

impl Element for Mosaic {
    type RequestLayoutState = Laid;
    type PrepaintState = Vec<AnyElement>;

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
        let high = self.whole.height.as_f32();
        let base = if self.from_bottom { high } else { 0. };
        let wanted: Vec<Wanted> = self
            .tiles
            .iter()
            .map(|tile| {
                let Bounds { origin, size } = self.grid.bounds(tile.cell);
                let to = [origin.x.as_f32(), origin.y.as_f32() - base, size.width.as_f32(), size.height.as_f32()];
                (tile.id.clone(), tile.cell, to)
            })
            .collect();
        let (grid, lands) = (self.grid, self.lands.take());
        let go_on = |known: Option<Known>, window: &mut Window| {
            let mut known = known.unwrap_or_default();
            if let Some((id, at)) = lands
                && let Some(tile) = known.tiles.get_mut(&id)
            {
                let at = at - known.origin;
                [tile.now[0], tile.now[1]] = [Spring::at(at.x.as_f32()), Spring::at(at.y.as_f32() - base)];
                known.landed = Some((id, Spring::at(1.)));
            }
            known.springs.begin(cx);
            let now = known.go_on(&wanted, high, grid);
            known.springs.end(window);
            (now, known)
        };
        let laid = match id {
            Some(id) => window.with_element_state(id, go_on),
            None => go_on(None, window).0,
        };
        let style = Style {
            size: Size { width: self.whole.width.into(), height: laid.high.into() },
            flex_shrink: 0.,
            ..Style::default()
        };
        (window.request_layout(style, [], cx), laid)
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        laid: &mut Laid,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<AnyElement> {
        if let Some(id) = id {
            window.with_element_state(id, |known: Option<Known>, _| {
                ((), Known { origin: bounds.origin, ..known.unwrap_or_default() })
            });
        }
        let base = if self.from_bottom { laid.high } else { px(0.) };
        if let Some(origin) = &self.tells {
            let above = if self.from_bottom { laid.high - self.whole.height } else { px(0.) };
            origin.set(bounds.origin + gpui_kit::point(px(0.), above));
        }
        for &at in &laid.order {
            let (tile, place) = (&mut self.tiles[at], &laid.places[at]);
            let (now, light) = (place.bounds(), place.light.now().clamp(0., 1.));
            let whole = self.grid.size(tile.cell.across, tile.cell.down);
            let take = |element: &mut AnyElement| std::mem::replace(element, div().into_any_element());
            let is_there = now.size == whole;
            let is_carried = laid.carried > 0. && Some(&at) == laid.order.last();
            let carried = self.carried.as_ref().filter(|_| is_carried).map(|ground| ground(cx));
            tile.content = div()
                .relative()
                .size_full()
                .when(light < 1., |this| this.opacity(light))
                .child(take(&mut tile.ground))
                .children(carried.map(|ground| div().absolute().inset_0().opacity(laid.carried).child(ground)))
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .size(relative(1.))
                        .when(!is_there, |this| this.overflow_hidden())
                        .child(take(&mut tile.content)),
                )
                .into_any_element();
            tile.content.layout_as_root(now.size.map(AvailableSpace::Definite), window, cx);
            let rises = px(BELOW * (1. - light));
            let origin = bounds.origin + now.origin + gpui_kit::point(px(0.), base + rises);
            tile.content.prepaint_at(origin, window, cx);
        }
        let Some(ground) = &self.leaves else { return Vec::new() };
        let left = laid.left.iter().map(|place| {
            let (now, light) = (place.bounds(), place.light.now().clamp(0., 1.));
            let smaller = now.size.map(|side| side * (SHRINKS * (1. - light)));
            let mut element = div().relative().size_full().opacity(light).child(ground(cx)).into_any_element();
            element.layout_as_root((now.size - smaller).map(AvailableSpace::Definite), window, cx);
            let middle = gpui_kit::point(smaller.width / 2., smaller.height / 2. + base);
            element.prepaint_at(bounds.origin + now.origin + middle, window, cx);
            element
        });
        left.collect()
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        laid: &mut Laid,
        left: &mut Vec<AnyElement>,
        window: &mut Window,
        cx: &mut App,
    ) {
        // The others go over them.
        left.iter_mut().for_each(|tile| tile.paint(window, cx));
        for &tile in &laid.order {
            self.tiles[tile].content.paint(window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: &[Shape] = &[shape(2, 2, 0.), shape(1, 2, 0.6), shape(2, 1, 1.5)];
    const TALL: &[Shape] = &[shape(1, 2, 0.), shape(2, 1, 0.3), shape(2, 2, 0.8)];
    const WORDS: &[Shape] = &[shape(2, 1, 0.), shape(1, 2, 0.4), shape(3, 1, 0.5), shape(4, 1, 0.9)];
    const SMALL: &[Shape] = &[shape(1, 1, 0.), shape(2, 1, 0.3)];

    /// Draws it with a letter for every tile, and makes sure that there is no hole.
    fn draw(filled: &Filled) -> String {
        let mut page = vec![vec!['.'; filled.columns]; filled.rows];
        for (cell, name) in filled.cells.iter().zip('a'..) {
            for row in &mut page[cell.row..cell.row + cell.down] {
                for place in &mut row[cell.column..cell.column + cell.across] {
                    assert_eq!(*place, '.', "two in one place: {filled:?}");
                    *place = name;
                }
            }
        }
        let page = page.into_iter().map(String::from_iter).collect::<Vec<_>>().join(" ");
        assert!(!page.contains('.'), "{page}");
        page
    }

    #[test]
    fn everything_fills_the_page_together() {
        let page = |tiles: &[&[Shape]], columns| draw(&fill_page(tiles, columns, 4, &[]));
        assert_eq!(page(&[DAY, TALL, TALL, WORDS, SMALL, SMALL], 4), "aabc aabc ddef");
        assert_eq!(page(&[SMALL], 4), "aa", "one alone is not as wide as the page");
        assert_eq!(page(&[DAY, TALL], 4), "aabb aabb");
        assert_eq!(page(&[], 4), "");
        for columns in 1..=MOST_COLUMNS {
            for count in 1..=9 {
                let tiles: Vec<_> = [DAY, SMALL, TALL, WORDS].into_iter().cycle().take(count).collect();
                assert_eq!(fill_page(&tiles, columns, 4, &[]).cells.len(), count);
                page(&tiles, columns);
            }
        }
    }

    #[test]
    fn what_somebody_has_seen_stays_where_it_is() {
        let before = fill_page(&[DAY, TALL, SMALL, SMALL], 4, 4, &[]);
        assert_eq!(draw(&before), "aabc aabd");
        // A notice comes, and everything else keeps its place.
        let known: Vec<_> = before.cells.iter().copied().map(Some).chain([None]).collect();
        let after = fill_page(&[DAY, TALL, SMALL, SMALL, WORDS], 4, 4, &known);
        assert_eq!(after.cells[..4], before.cells[..4], "{}", draw(&after));
    }
}
