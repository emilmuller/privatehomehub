//! Which shapes everything on Home can have, and where it stands.

use gpui_kit::{AnyElement, App, IntoElement, ParentElement, SharedString, Styled, div, prelude::FluentBuilder};
use hub_client::protocol::{
    front::{HomeKind, HomePlaced, HomeSize},
    notices::{Notice, Weight},
};
use hub_ui::{ActiveStyle, Cell, Filled, Shape, TILE_RADIUS, fill_page, shape};

use super::{Home, ground};

const LOW: &[Shape] = &[shape(1, 1, 0.), shape(2, 1, 0.4)];
const NEXT: &[Shape] = &[shape(1, 1, 0.), shape(2, 1, 0.3)];
const NEXT_DAY: &[Shape] = &[shape(2, 2, 0.), shape(1, 2, 0.6), shape(3, 2, 0.7), shape(2, 1, 1.5)];
const NEXT_DAYS: &[Shape] = &[shape(3, 2, 0.), shape(4, 2, 0.1), shape(2, 2, 0.4)];
const WARMTH: &[Shape] = &[shape(1, 1, 0.), shape(2, 1, 0.5)];
const HOURS: &[Shape] = &[shape(1, 2, 0.), shape(2, 1, 0.3), shape(2, 2, 0.4)];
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

/// Where everything stands, and what that is about. As long as that is the same, nothing goes anywhere.
#[derive(Default)]
pub(super) struct Laid {
    turn: usize,
    room: (usize, usize),
    tiles: Vec<(SharedString, &'static [Shape])>,
    filled: Filled,
}

impl Laid {
    /// `room` is how many columns there are, and how many rows can be seen at once.
    pub(super) fn lay(
        &mut self,
        turn: usize,
        room: (usize, usize),
        tiles: Vec<(SharedString, &'static [Shape])>,
    ) -> Filled {
        if (self.turn, self.room) == (turn, room) && self.tiles == tiles {
            return self.filled.clone();
        }
        let stood = |name: &SharedString| self.tiles.iter().position(|(before, _)| before == name);
        let places: Vec<Option<usize>> = tiles.iter().map(|(name, _)| stood(name)).collect();
        // When somebody puts them in another order, that says where they stand and not where they were.
        let is_in_order = places.iter().flatten().is_sorted();
        let is_same = (self.turn, self.room) == (turn, room) && is_in_order;
        let before: Vec<Option<Cell>> =
            places.into_iter().map(|place| self.filled.cells.get(place?).copied().filter(|_| is_same)).collect();
        let shapes: Vec<&[Shape]> = tiles.iter().map(|(_, shapes)| *shapes).collect();
        let filled = fill_page(&shapes, room.0, room.1, &before);
        *self = Self { turn, room, tiles, filled };
        self.filled.clone()
    }
}

#[cfg(test)]
mod tests {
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
        let first = laid.lay(0, (4, 4), tiles("dwab"));
        let more = laid.lay(0, (4, 4), tiles("dwnab"));
        assert_eq!(more.cells[..2], first.cells[..2]);
        // Somebody drags the weather before the day.
        let moved = laid.lay(0, (4, 4), tiles("wdnab"));
        assert_eq!((moved.cells[0].column, moved.cells[0].row), (0, 0));
        // And lets it go somewhere else.
        assert_eq!(laid.lay(0, (4, 4), tiles("dwnab")).cells[0].column, 0);
    }
}
