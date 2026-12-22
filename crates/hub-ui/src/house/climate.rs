//! What grows around the house, and when. Comes from a map of the climates of the world, so it needs no internet.
//!
//! The map is the one by Köppen and Geiger for 1986 to 2010, by Rubel, Brugger, Haslinger and Auer (2017),
//! doi:10.1127/metz/2016/0816, made coarser: a pixel is a quarter of a degree, and its value is a place in [`ZONES`].

use std::sync::LazyLock;

use image::GrayImage;

use super::sky::Place;

/// What a place looks like all year.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Land {
    /// Spruces, and winters with snow.
    Firs,
    /// Trees that lose their leaves, and winters without much snow.
    Leafy,
    /// Cypresses, dry summers and green winters.
    Dry,
    Palms,
    Desert,
    /// Too cold for trees.
    Tundra,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Season {
    Winter,
    Spring,
    Summer,
    Autumn,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Climate {
    pub land: Land,
    pub season: Season,
    pub snow: bool,
}

const ZONES: [&str; 32] = [
    "", "Af", "Am", "As", "Aw", "BSh", "BSk", "BWh", "BWk", "Cfa", "Cfb", "Cfc", "Csa", "Csb", "Csc", "Cwa", "Cwb",
    "Cwc", "Dfa", "Dfb", "Dfc", "Dfd", "Dsa", "Dsb", "Dsc", "Dsd", "Dwa", "Dwb", "Dwc", "Dwd", "EF", "ET",
];

static MAP: LazyLock<GrayImage> = LazyLock::new(|| {
    image::load_from_memory(include_bytes!("climate.png")).expect("the map is a valid picture").into_luma8()
});

impl Climate {
    pub fn at(place: Place, month: i8) -> Self {
        let zone = zone(place);
        let land = match zone.as_bytes() {
            [b'A', ..] => Land::Palms,
            [b'B', b'W', ..] => Land::Desert,
            [b'B', ..] | [b'C', b's', ..] => Land::Dry,
            [b'C', ..] => Land::Leafy,
            [b'E', ..] => Land::Tundra,
            _ => Land::Firs,
        };
        // Counted as on the northern half of the world.
        let month = if place.latitude < 0.0 { (month + 5) % 12 + 1 } else { month };
        let season = match month {
            12 | 1 | 2 => Season::Winter,
            3..=5 => Season::Spring,
            6..=8 => Season::Summer,
            _ => Season::Autumn,
        };
        let snow = match zone.as_bytes() {
            b"EF" => true,
            b"ET" => !matches!(month, 6..=9),
            [b'D', _, b'c' | b'd'] => matches!(month, 11 | 12 | 1..=3),
            [b'D', ..] => season == Season::Winter,
            _ => false,
        };
        Self { land, season, snow }
    }

    /// Whether people light the stove.
    pub fn is_cold(&self) -> bool {
        match self.land {
            Land::Palms | Land::Desert => false,
            Land::Dry | Land::Leafy => self.season == Season::Winter,
            Land::Firs => self.season != Season::Summer,
            Land::Tundra => true,
        }
    }
}

fn zone(place: Place) -> &'static str {
    let (width, height) = MAP.dimensions();
    let x = ((place.longitude + 180.0) / 360.0 * f64::from(width)) as u32 % width;
    let y = (((90.0 - place.latitude) / 180.0 * f64::from(height)) as u32).min(height - 1);
    let at = |x: u32, y: u32| ZONES.get(usize::from(MAP.get_pixel(x, y).0[0])).copied().unwrap_or("");
    let here = at(x, y);
    if !here.is_empty() && !here.starts_with('E') {
        return here;
    }
    // A map this coarse shows the mountains and the sea, and people live in the valleys and on the coast.
    let around = (y.saturating_sub(1)..=(y + 1).min(height - 1))
        .flat_map(|y| [x + width - 1, x, x + 1].map(|x| at(x % width, y)))
        .find(|zone| !zone.is_empty() && !zone.starts_with('E'));
    match around.unwrap_or(here) {
        zone if !zone.is_empty() => zone,
        // Small islands are not on the map. The sea keeps them mild, so how far north or south they are says enough.
        _ => match place.latitude.abs() {
            ..28.0 => "Af",
            ..45.0 => "Csa",
            ..60.0 => "Cfb",
            _ => "ET",
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn climate(latitude: f64, longitude: f64, month: i8) -> Climate {
        Climate::at(Place { latitude, longitude }, month)
    }

    #[test]
    fn every_place_gets_its_own_land() {
        assert_eq!(climate(59.9, 10.8, 1), Climate { land: Land::Firs, season: Season::Winter, snow: true });
        // A valley between mountains without a tree.
        assert_eq!(climate(61.77, 9.54, 1).land, Land::Firs);
        assert_eq!(climate(78.2, 15.6, 1).land, Land::Tundra);
        assert_eq!(climate(51.5, -0.1, 1), Climate { land: Land::Leafy, season: Season::Winter, snow: false });
        assert_eq!(climate(41.9, 12.5, 7).land, Land::Dry);
        assert_eq!(climate(1.3, 103.8, 1).land, Land::Palms);
        assert_eq!(climate(25.3, 55.3, 1).land, Land::Desert);
        assert_eq!(climate(78.2, 15.6, 5), Climate { land: Land::Tundra, season: Season::Spring, snow: true });
        assert_eq!(climate(21.3, -157.9, 1).land, Land::Palms, "Honolulu is not on the map");
    }

    #[test]
    fn seasons_are_the_other_way_round_in_the_south() {
        assert_eq!(climate(-33.9, 151.2, 12).season, Season::Summer);
        assert_eq!(climate(-33.9, 151.2, 7).season, Season::Winter);
        assert_eq!(climate(-33.9, 151.2, 4).season, Season::Autumn);
    }
}
