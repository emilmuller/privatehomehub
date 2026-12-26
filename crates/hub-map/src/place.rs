use serde::{Deserialize, Serialize};

/// In metres. Whoever is less sure than this where something is cannot tell the street.
pub const SURE: f64 = 120.;

/// Somewhere on Earth, in degrees.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Spot {
    pub latitude: f64,
    pub longitude: f64,
}

/// The same on the flat map (Web Mercator), where the whole world is a square from 0 to 1. The north is at the top.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct World {
    pub x: f64,
    pub y: f64,
}

/// Around the equator, in metres.
const AROUND: f64 = 40_075_016.686;

impl Spot {
    pub fn on_map(self) -> World {
        // The map ends shortly before the poles.
        let latitude = self.latitude.clamp(-85.05, 85.05).to_radians();
        World { x: (self.longitude + 180.) / 360., y: (1. - latitude.tan().asinh() / std::f64::consts::PI) / 2. }
    }

    /// In metres, along the ground.
    pub fn distance(self, other: Self) -> f64 {
        let (a, b) = (self.latitude.to_radians(), other.latitude.to_radians());
        let across = (other.longitude - self.longitude).to_radians();
        let half = ((b - a) / 2.).sin().powi(2) + a.cos() * b.cos() * (across / 2.).sin().powi(2);
        AROUND / std::f64::consts::PI * half.sqrt().min(1.).asin()
    }
}

impl World {
    pub fn spot(self) -> Spot {
        let latitude = (std::f64::consts::PI * (1. - 2. * self.y)).sinh().atan().to_degrees();
        Spot { latitude, longitude: self.x * 360. - 180. }
    }

    /// How much of the map a metre takes here. The map is stretched more and more towards the poles.
    pub fn of_a_metre(self) -> f64 {
        1. / (AROUND * self.spot().latitude.to_radians().cos().max(0.01))
    }
}

/// A square of the map. With every step of `z`, one becomes four.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Tile {
    pub z: u8,
    pub x: u32,
    pub y: u32,
}

impl Tile {
    /// The most detailed ones: every house with its number, every shop, every tree. Nothing new appears when looking
    /// closer.
    pub const CLOSEST: u8 = 15;
    /// The first with every street. They have few houses and shops, but there is less to fetch.
    pub const STREETS: u8 = 14;

    pub fn at(world: World, z: u8) -> Self {
        let count = f64::from(1u32 << z);
        let part = |value: f64| (value * count).clamp(0., count - 1.) as u32;
        Self { z, x: part(world.x), y: part(world.y) }
    }

    /// The square with less detail that this one is in.
    pub fn above(self, z: u8) -> Self {
        let steps = self.z.saturating_sub(z);
        Self { z: self.z - steps, x: self.x >> steps, y: self.y >> steps }
    }

    /// Its north-western corner, and how wide it is.
    pub fn on_map(self) -> (World, f64) {
        let size = 1. / f64::from(1u32 << self.z);
        (World { x: f64::from(self.x) * size, y: f64::from(self.y) * size }, size)
    }

    pub fn middle(self) -> World {
        let (World { x, y }, size) = self.on_map();
        World { x: x + size / 2., y: y + size / 2. }
    }

    /// Its number along the Hilbert curve that runs through all tiles with the same `z`, after all with less detail.
    /// Tiles close to each other have numbers close to each other, and everything in one tile follows each other.
    pub fn number(self) -> u64 {
        let (mut x, mut y, mut along) = (u64::from(self.x), u64::from(self.y), 0);
        for step in (0..self.z).rev() {
            let size = 1u64 << step;
            let (right, down) = (u64::from(x & size > 0), u64::from(y & size > 0));
            along += size * size * ((3 * right) ^ down);
            (x, y) = turn(size, x & (size - 1), y & (size - 1), right, down);
        }
        first_number(self.z) + along
    }

    pub fn from_number(number: u64) -> Self {
        let mut z = 0;
        while first_number(z + 1) <= number {
            z += 1;
        }
        let mut rest = number - first_number(z);
        let (mut x, mut y) = (0u64, 0u64);
        for step in 0..z {
            let size = 1u64 << step;
            let right = 1 & (rest / 2);
            let down = 1 & (rest ^ right);
            (x, y) = turn(size, x, y, right, down);
            x += size * right;
            y += size * down;
            rest /= 4;
        }
        Self { z, x: x as u32, y: y as u32 }
    }

    /// The numbers of everything in it, at another `z` that is the same or has more detail.
    pub fn numbers_at(self, z: u8) -> std::ops::Range<u64> {
        let count = 1u64 << (2 * (z - self.z));
        let first = first_number(z) + (self.number() - first_number(self.z)) * count;
        first..first + count
    }
}

/// How many tiles have less detail.
fn first_number(z: u8) -> u64 {
    ((1u64 << (2 * z)) - 1) / 3
}

fn turn(size: u64, x: u64, y: u64, right: u64, down: u64) -> (u64, u64) {
    match (right, down) {
        (_, 1) => (x, y),
        (0, _) => (y, x),
        _ => (size - 1 - y, size - 1 - x),
    }
}

/// What the map is passed on in: everything in a tile, for a few steps of `z`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Piece {
    pub level: u8,
    pub x: u32,
    pub y: u32,
}

/// The `z` of the tile that a piece fills, and those of the tiles in it. The world is one piece of about 6 MB, a
/// country one or a few of 5 MB, a city two of 1 and 10 to 35 MB, and everything in a part of it 5 to 15 MB.
const LEVELS: [(u8, u8, u8); 5] =
    [(0, 0, 4), (5, 5, 8), (9, 9, 11), (9, 12, Tile::STREETS), (11, Tile::CLOSEST, Tile::CLOSEST)];

impl Piece {
    /// The one with this tile in it.
    pub fn with(tile: Tile) -> Self {
        let level = LEVELS.iter().position(|(_, _, last)| tile.z <= *last).unwrap_or(LEVELS.len() - 1);
        let Tile { x, y, .. } = tile.above(LEVELS[level].0);
        Self { level: level as u8, x, y }
    }

    pub fn exists(self) -> bool {
        LEVELS.get(usize::from(self.level)).is_some_and(|(z, ..)| self.x < 1 << z && self.y < 1 << z)
    }

    /// The numbers of the tiles in it, for each `z`.
    pub fn numbers(self) -> impl Iterator<Item = std::ops::Range<u64>> {
        let (z, first, last) = LEVELS[usize::from(self.level)];
        let root = Tile { z, x: self.x, y: self.y };
        (first..=last).map(move |z| root.numbers_at(z))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiles_have_the_numbers_of_the_standard() {
        // From the specification of PMTiles.
        for (z, x, y, number) in [(0, 0, 0, 0), (1, 0, 0, 1), (1, 0, 1, 2), (1, 1, 1, 3), (1, 1, 0, 4), (2, 0, 0, 5)] {
            assert_eq!(Tile { z, x, y }.number(), number);
        }
        assert_eq!(Tile { z: 12, x: 3423, y: 1763 }.number(), 19_078_479);
        for number in (0..200_000).chain([19_078_479, 300_000_000]) {
            assert_eq!(Tile::from_number(number).number(), number);
        }
    }

    #[test]
    fn a_piece_has_exactly_its_tiles() {
        let tile = Tile::at(Spot { latitude: 59.91, longitude: 10.75 }.on_map(), 14);
        let piece = Piece::with(tile);
        assert_eq!(piece.level, 3);
        let ranges: Vec<_> = piece.numbers().collect();
        assert_eq!(ranges.iter().map(|range| range.end - range.start).collect::<Vec<_>>(), [64, 256, 1024]);
        assert!(ranges[2].contains(&tile.number()));
        assert!(ranges.into_iter().flatten().all(|number| Piece::with(Tile::from_number(number)) == piece));
        assert_eq!(Piece::with(tile.above(3)), Piece { level: 0, x: 0, y: 0 });
        let closest = Tile { z: Tile::CLOSEST, x: tile.x * 2, y: tile.y * 2 };
        assert_eq!(Piece::with(closest), Piece { level: 4, x: tile.x >> 3, y: tile.y >> 3 });
        assert!(!Piece { level: 0, x: 1, y: 0 }.exists() && !Piece { level: 5, x: 0, y: 0 }.exists());
    }

    #[test]
    fn the_flat_map_and_back() {
        let oslo = Spot { latitude: 59.9139, longitude: 10.7522 };
        let back = oslo.on_map().spot();
        assert!((back.latitude - oslo.latitude).abs() < 1e-9 && (back.longitude - oslo.longitude).abs() < 1e-9);
        let bergen = Spot { latitude: 60.3913, longitude: 5.3221 };
        assert!((oslo.distance(bergen) - 305_000.).abs() < 2_000.);
        let near = Spot { latitude: 59.9139, longitude: 10.7532 };
        let on_map = (near.on_map().x - oslo.on_map().x) / oslo.on_map().of_a_metre();
        assert!((on_map / oslo.distance(near) - 1.).abs() < 0.01);
    }
}
