//! How large the bar at the bottom of Home and its icons are, and how the icons grow around the pointer.
//!
//! All numbers are from the Dock of macOS 27, which tells where its icons are while they grow. They were the same to a
//! tenth of a point in 71 places of the pointer. `tools/mac-motion/dock.swift` measures them.

use std::f32::consts::FRAC_PI_2;

use gpui_kit::{Pixels, px};

/// How large the plate of an icon is, compared with the tile that it stands on. The rest is air for its shadow.
const PLATE: f32 = 0.8125;
/// Between two tiles.
const APART: f32 = 4.;
/// Below the tiles, and as much above them.
pub const UNDER_TILES: f32 = 10.;
/// Before the first tile and after the last one, with half of what is between two.
const BESIDE: f32 = 8.5;

/// How large the plates are where there is room, as on a new Mac, and the smallest that people still hit.
const LARGEST: f32 = 52.;
const SMALLEST: f32 = 34.;

/// How many times as large the one below the pointer gets, if there is room for that. Those beside it need some as well.
const GROWS: f32 = 1.5;
/// It isn't worth it for less. The icons are a little smaller then, so that this much fits.
const GROWS_AT_LEAST: f32 = 1.25;
/// How many tiles to each side of the pointer grow.
const REACH: f32 = 3.;

/// How everything fits into the room there is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fit {
    /// From one icon to the next.
    pub slot: f32,
    pub plate: f32,
    /// How many times as large the one below the pointer gets.
    pub grows: f32,
    /// Whether some of them are only there after scrolling.
    pub scrolls: bool,
    count: usize,
}

impl Fit {
    /// `grows` says whether they do that at all.
    pub fn new(room: Pixels, count: usize, grows: bool) -> Self {
        let (room, all) = (room.as_f32() - BESIDE * 2., count.max(1) as f32);
        // What a tile needs beside itself, for each time that it gets larger by its own size.
        let least = if grows { more_room(GROWS_AT_LEAST - 1.) } else { 0. };
        let tile = (room - all * APART) / (all + least);
        // An icon between two pixels isn't sharp.
        let plate = (tile * PLATE).floor().clamp(SMALLEST, LARGEST);
        let slot = (plate / PLATE + APART).round();
        let left = room - slot * all;
        let scrolls = left < 0.;
        let most = 1. + left.max(0.) / ((slot - APART) * more_room(1.));
        let grows = if grows && !scrolls { most.min(GROWS) } else { 1. };
        Self { slot, plate, grows, scrolls, count }
    }

    /// The same without anything that grows, for whoever wants nothing to move.
    pub fn still(self) -> Self {
        Self { grows: 1., ..self }
    }

    fn tile(self) -> f32 {
        self.slot - APART
    }

    pub fn height(self) -> Pixels {
        px(self.tile() + UNDER_TILES * 2.)
    }

    /// How high the largest icon reaches, and with it the place where the pointer keeps it that large.
    pub fn highest(self) -> Pixels {
        px(self.tile() * self.grows + UNDER_TILES * 2.)
    }

    pub fn beside(self) -> Pixels {
        px(BESIDE)
    }

    /// Where the arrow of a menu ends that belongs to the largest icon, above the lower edge of the bar.
    pub fn under_menu(self) -> Pixels {
        self.highest() + px(3.6)
    }

    /// Of all icons, without what is beside them.
    pub fn width(self) -> Pixels {
        px(self.slot * self.count as f32)
    }

    /// Of the corners of the bar.
    pub fn radius(self) -> Pixels {
        px((self.tile() * 0.34 + 3.4).round())
    }

    /// Below the plate of an icon.
    pub fn under(self) -> f32 {
        (self.height().as_f32() - self.plate) / 2.
    }

    /// The wave around the pointer. `at` is where that is from the first tile, and `much` how far the icons have grown,
    /// from 0 to 1.
    pub fn wave(self, at: f32, much: f32) -> Wave {
        let whole = self.width().as_f32();
        let larger = self.tile() * (self.grows - 1.) * much;
        Wave { at: at.clamp(0., whole), slot: self.slot, tile: self.tile(), lifts: larger / steepest() }
    }
}

/// How much more room something needs in which one tile gets larger by this many times its own size.
fn more_room(grows: f32) -> f32 {
    2. * grows / steepest()
}

/// How much of the way a tile gets that has the pointer in its middle.
fn steepest() -> f32 {
    2. * (FRAC_PI_2 / (2. * REACH)).sin()
}

/// Where everything goes that has a place on the bar. What is below the pointer stays there, and all else makes room. So
/// the icon below the pointer is always the one that is there while nothing has grown.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Wave {
    at: f32,
    slot: f32,
    tile: f32,
    /// How far something moves away that is out of reach.
    lifts: f32,
}

impl Wave {
    pub fn place(self, rest: f32) -> f32 {
        let far = ((rest - self.at) / (self.slot * REACH)).clamp(-1., 1.);
        rest + self.lifts * (far * FRAC_PI_2).sin()
    }

    /// The middle of a tile that begins there, and how many times as large it is.
    pub fn tile(self, rest: f32) -> (f32, f32) {
        let (from, to) = (self.place(rest), self.place(rest + self.slot));
        ((from + to) / 2., (to - from - APART) / self.tile)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How the Dock of a Mac was set for this: 12 tiles of 48 that grow to 96.
    const MAC: Fit = Fit { slot: 52., plate: 39., grows: 2., scrolls: false, count: 12 };

    #[test]
    fn icons_grow_as_in_the_dock_of_a_mac() {
        // The pointer is in the middle of the fifth one.
        let wave = MAC.wave(4.5 * 52., 1.);
        let widths: Vec<_> = (0..9).map(|tile| wave.tile(tile as f32 * 52.).1 * 48. + 4.).collect();
        for (width, measured) in widths.iter().zip([52., 55.2, 76., 93.6, 100., 93.6, 76., 55.2, 52.]) {
            assert!((width - measured).abs() < 0.06, "{widths:?}");
        }
        assert!((wave.place(0.) - (95.6 - 188.3)).abs() < 0.06);
        // Between two, both are the same.
        let wave = MAC.wave(6. * 52., 1.);
        assert!((wave.place(5. * 52.) - (401.9 - 188.3)).abs() < 0.06);
        // At the end, nothing goes out of the bar.
        assert_eq!(MAC.wave(-6., 1.).place(0.), 0.);
    }

    #[test]
    fn what_is_below_the_pointer_stays_below_it() {
        for at in 0..620 {
            let (at, wave) = (at as f32, MAC.wave(at as f32, 1.));
            let tile = (at / MAC.slot).floor().min(11.) * MAC.slot;
            assert!(wave.place(tile) <= at + 0.01 && wave.place(tile + MAC.slot) >= at - 0.01, "{at}");
        }
    }

    #[test]
    fn the_bar_is_as_high_as_that_of_a_mac() {
        for (tile, height, radius, under) in [(48., 68., 20., 14.), (64., 84., 25., 16.), (128., 148., 47., 22.)] {
            let fit = Fit { slot: tile + 4., plate: tile * PLATE, ..MAC };
            assert_eq!(fit.height(), px(height));
            assert!((fit.radius() - px(radius)).abs() <= px(1.), "{:?}", fit.radius());
            assert!((fit.under() - under).abs() < 1., "{}", fit.under());
        }
    }

    #[test]
    fn everything_fits_while_icons_are_as_large_as_they_get() {
        for count in 1..20 {
            for room in (500..2400).step_by(7).map(|room| px(room as f32)) {
                let fit = Fit::new(room, count, true);
                if fit.scrolls {
                    assert!(fit.plate == SMALLEST && fit.grows == 1.);
                    continue;
                }
                let wave = fit.wave(fit.width().as_f32() / 2., 1.);
                let width = wave.place(fit.width().as_f32()) - wave.place(0.) + BESIDE * 2.;
                assert!(width <= room.as_f32() + 0.1, "{count} in {room}: {fit:?}");
            }
        }
        // The window as it comes, with everything that a home has from the first day.
        let usual = Fit::new(px(1044.), 15, true);
        assert!(usual.plate >= 48. && usual.grows >= GROWS_AT_LEAST - 0.05, "{usual:?}");
        let wide = Fit::new(px(1600.), 15, true);
        assert_eq!((wide.plate, wide.grows), (LARGEST, GROWS));
        assert!(Fit::new(px(390.), 15, true).scrolls);
    }
}
