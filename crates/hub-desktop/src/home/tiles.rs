//! Which shapes everything on Home can have, and where it stands.

use std::{
    rc::Rc,
    time::{Duration, Instant},
};

use gpui_kit::{
    AnyElement, App, IntoElement, ParentElement, Pixels, Point, SharedString, Styled, div, prelude::FluentBuilder,
};
use hub_client::protocol::{
    front::{HomeKind, HomePlaced, HomeSize},
    notices::{Notice, Weight},
};
use hub_ui::{ActiveStyle, Cell, Filled, Grid, Shape, TILE_RADIUS, fill_page, shape};

use super::{Home, ground};

const LOW: &[Shape] = &[shape(1, 1, 0.), shape(2, 1, 0.4)];
const NEXT: &[Shape] = &[shape(1, 1, 0.), shape(2, 1, 0.3)];
const NEXT_DAY: &[Shape] = &[shape(2, 2, 0.), shape(1, 2, 0.6), shape(3, 2, 0.7), shape(2, 1, 1.5)];
const NEXT_DAYS: &[Shape] = &[shape(3, 2, 0.), shape(4, 2, 0.1), shape(2, 2, 0.4)];
const WARMTH: &[Shape] = &[shape(1, 1, 0.), shape(2, 1, 0.5)];
const HOURS: &[Shape] = &[shape(1, 2, 0.), shape(2, 1, 0.3), shape(2, 2, 0.4), shape(1, 1, 1.1)];
const DAYS: &[Shape] = &[shape(2, 2, 0.), shape(3, 2, 0.4), shape(1, 2, 0.9)];
const PICTURE: &[Shape] = &[shape(1, 2, 0.), shape(2, 2, 0.2), shape(2, 1, 0.7), shape(1, 1, 0.9)];
const LARGE_PICTURE: &[Shape] = &[shape(2, 2, 0.), shape(3, 2, 0.3), shape(2, 3, 0.4)];
const DANGER: &[Shape] = &[shape(4, 1, 0.), shape(3, 1, 0.1), shape(2, 1, 0.2)];
const MESSAGE: &[Shape] = &[shape(1, 1, 0.), shape(2, 1, 0.4)];
const WITH_BUTTONS: &[Shape] = &[shape(2, 1, 0.), shape(1, 2, 0.3), shape(3, 1, 0.5), shape(4, 1, 0.9)];
const LIST: &[Shape] = &[shape(1, 2, 0.), shape(2, 1, 0.4), shape(2, 2, 0.8)];
const FEW_PEOPLE: &[Shape] = &[shape(2, 1, 0.), shape(3, 1, 0.1), shape(4, 1, 0.3), shape(2, 2, 0.8)];
const MANY_PEOPLE: &[Shape] = &[shape(2, 2, 0.), shape(3, 2, 0.1), shape(2, 1, 0.8)];

impl Home {
    pub(super) fn shapes(&self, placed: &HomePlaced, cx: &App) -> &'static [Shape] {
        use HomeSize::{Large, Medium};
        match (placed.thing.kind, placed.size) {
            (HomeKind::Upcoming, Large) => NEXT_DAYS,
            (HomeKind::Upcoming, Medium) => NEXT_DAY,
            (HomeKind::Upcoming, _) => NEXT,
            (HomeKind::Weather, Large) => DAYS,
            (HomeKind::Weather, Medium) => HOURS,
            (HomeKind::Weather, _) => WARMTH,
            (HomeKind::Photo, Large) => LARGE_PICTURE,
            (HomeKind::Photo, _) => PICTURE,
            (HomeKind::Schedule, _) if self.today.read(cx).people(cx).len() > 3 => MANY_PEOPLE,
            (HomeKind::Schedule, _) => FEW_PEOPLE,
            (HomeKind::Notice, size) => match self.notice_of(placed, cx) {
                Some(notice) if notice.weight == Weight::Danger => DANGER,
                Some(notice) if size != HomeSize::Small && !notice.presses.is_empty() => WITH_BUTTONS,
                _ => MESSAGE,
            },
            (HomeKind::House | HomeKind::Screen, Medium | Large) => LIST,
            _ => LOW,
        }
    }

    fn notice_of(&self, placed: &HomePlaced, cx: &App) -> Option<Notice> {
        let its = |notice: &Notice| placed.thing.kind == HomeKind::Notice && notice.id == placed.thing.id;
        self.today.read(cx).for_all_eyes().into_iter().find(its)
    }

    /// What a tile lies on.
    pub(super) fn ground_of(&self, placed: &HomePlaced, cx: &App) -> AnyElement {
        match self.notice_of(placed, cx).is_some_and(|notice| notice.weight == Weight::Danger) {
            true => div().size_full().rounded(TILE_RADIUS).bg(cx.style().colors.danger).into_any_element(),
            false => {
                // While somebody drags it, its place is only just to be seen.
                let is_held = self.front.read(cx).carried().is_some_and(|(thing, _)| thing == placed.thing);
                let ground = div().size_full().child(ground(TILE_RADIUS, false, cx));
                ground.when(is_held, |this| this.opacity(0.4)).into_any_element()
            }
        }
    }
}

/// Where everything stands, and what that is about. As long as that is the same, nothing goes anywhere, also not while
/// nobody looks: people find a thing where they saw it last, or where they put it.
#[derive(Default)]
pub(super) struct Laid {
    room: (usize, usize),
    tiles: Vec<(SharedString, &'static [Shape])>,
    filled: Filled,
    /// Since when there is a hole, because something is gone.
    hole_since: Option<Instant>,
}

/// So long the others wait before they close a hole. The hub often has something else for it by then, and nothing has to
/// move twice.
pub(super) const CLOSES: Duration = Duration::from_millis(350);

/// So many pixels nearer another place has to be before a tile in the hand goes there.
const CLOSE: f64 = 24.;

/// How the tiles are spread over the page, for whoever drags one of them.
#[derive(Default)]
pub(super) struct Spread {
    pub grid: Option<Grid>,
    /// Where each of the tiles stands among all things on Home.
    pub places: Vec<usize>,
    /// Where they begin in the window.
    pub origin: Rc<std::cell::Cell<Point<Pixels>>>,
}

impl Laid {
    /// Where among all things a tile goes that somebody holds over the page, with its `middle` there in the window: the
    /// place that is closest to it, of all that it can have. None where it is close already, so it never goes back and
    /// forth.
    pub(super) fn goes_to(&self, spread: &Spread, name: &SharedString, middle: Point<Pixels>) -> Option<usize> {
        let grid = spread.grid?;
        let at = middle - spread.origin.get();
        let away = |cell: Cell| (grid.bounds(cell).center() - at).magnitude();
        let mine = self.tiles.iter().position(|(tile, _)| tile == name)?;
        let now = away(*self.filled.cells.get(mine)?);
        if now < CLOSE {
            return None;
        }
        let there = |to: usize| {
            let mut tiles = self.tiles.clone();
            let tile = tiles.remove(mine);
            tiles.insert(to, tile);
            away(fill(&tiles, self.room, &[]).cells[to])
        };
        let others = (0..self.tiles.len()).filter(|to| *to != mine).map(|to| (there(to), to));
        let (nearest, to) = others.min_by(|one, other| one.0.total_cmp(&other.0))?;
        (nearest + CLOSE < now).then(|| spread.places.get(to).copied()).flatten()
    }

    pub(super) fn has_hole(&self) -> bool {
        self.hole_since.is_some()
    }

    /// `room` is how many columns there are, and how many rows can be seen at once.
    pub(super) fn lay(&mut self, room: (usize, usize), tiles: Vec<(SharedString, &'static [Shape])>) -> Filled {
        let is_same_room = self.room == room;
        if is_same_room && self.tiles == tiles {
            self.hole_since = None;
            return self.filled.clone();
        }
        let same: Vec<usize> = tiles.iter().filter_map(|tile| self.tiles.iter().position(|it| it == tile)).collect();
        if is_same_room && !tiles.is_empty() && same.len() == tiles.len() && same.is_sorted() {
            let now = Instant::now();
            if now.duration_since(*self.hole_since.get_or_insert(now)) < CLOSES {
                return Filled { cells: same.into_iter().map(|at| self.filled.cells[at]).collect(), ..self.filled };
            }
        }
        let stood = |name: &SharedString| self.tiles.iter().position(|(before, _)| before == name);
        let places: Vec<Option<usize>> = tiles.iter().map(|(name, _)| stood(name)).collect();
        // When somebody puts them in another order, that says where they stand and not where they were.
        let is_in_order = places.iter().flatten().is_sorted();
        let is_same = is_same_room && is_in_order;
        let before: Vec<Option<Cell>> =
            places.into_iter().map(|place| self.filled.cells.get(place?).copied().filter(|_| is_same)).collect();
        let filled = fill(&tiles, room, &before);
        *self = Self { room, tiles, filled, hole_since: None };
        self.filled.clone()
    }
}

fn fill(
    tiles: &[(SharedString, &'static [Shape])],
    (columns, rows): (usize, usize),
    before: &[Option<Cell>],
) -> Filled {
    let shapes: Vec<&[Shape]> = tiles.iter().map(|(_, shapes)| *shapes).collect();
    fill_page(&shapes, columns, rows, before)
}

#[cfg(test)]
mod tests {
    use gpui_kit::{point, px, size};

    use super::*;

    fn tiles(names: &str) -> Vec<(SharedString, &'static [Shape])> {
        let shapes = |name| match name {
            'd' => NEXT_DAY,
            'w' => HOURS,
            'n' => WITH_BUTTONS,
            _ => LOW,
        };
        names.chars().map(|name| (SharedString::from(name.to_string()), shapes(name))).collect()
    }

    #[test]
    fn what_comes_moves_nothing_and_what_somebody_moves_goes_there() {
        let mut laid = Laid::default();
        let first = laid.lay((4, 4), tiles("dwab"));
        let more = laid.lay((4, 4), tiles("dwnab"));
        // The weather may get wider, but it begins in the same place.
        let begins = |filled: &Filled| filled.cells[..2].iter().map(|cell| (cell.column, cell.row)).collect::<Vec<_>>();
        assert_eq!((more.cells[0], begins(&more)), (first.cells[0], begins(&first)));
        // Somebody drags the weather before the day.
        let moved = laid.lay((4, 4), tiles("wdnab"));
        assert_eq!((moved.cells[0].column, moved.cells[0].row), (0, 0));
        // Without the notice, there is a hole until the hub had time to say what comes instead.
        let without = laid.lay((4, 4), tiles("wdab"));
        assert_eq!((without.cells[2], laid.has_hole()), (moved.cells[3], true));
        assert_eq!(laid.lay((4, 4), tiles("wdnab")), moved);
        assert!(!laid.has_hole());
        // And lets it go somewhere else.
        assert_eq!(laid.lay((4, 4), tiles("dwnab")).cells[0].column, 0);
    }

    #[test]
    fn what_somebody_holds_never_goes_back_and_forth() {
        let grid = Grid { cell: size(px(250.), px(110.)), gap: px(12.) };
        for y in (0..460).step_by(37) {
            for x in (0..1040).step_by(41) {
                let mut names: Vec<char> = "dwnab".chars().collect();
                let mut laid = Laid::default();
                laid.lay((4, 4), tiles(&String::from_iter(&names)));
                let spread = Spread { grid: Some(grid), places: (0..5).collect(), origin: Rc::default() };
                // The weather is held there.
                let moves = std::iter::from_fn(|| {
                    let to = laid.goes_to(&spread, &"w".into(), point(px(x as f32), px(y as f32)))?;
                    names.retain(|name| *name != 'w');
                    names.insert(to, 'w');
                    laid.lay((4, 4), tiles(&String::from_iter(&names)));
                    Some(to)
                });
                assert!(moves.take(6).count() < 6, "at {x}, {y}");
            }
        }
    }
}
