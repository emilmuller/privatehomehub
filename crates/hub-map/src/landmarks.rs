//! Districts, villages and landmarks: what everybody around knows by its name. Lists of businesses do not have them, or
//! do not say which of ten places with a similar name is the famous one. A map does, by how early it shows a name.

use crate::{Map, Spot, Tile, World, read::EXTENT};

#[derive(Debug, Clone, PartialEq)]
pub struct Landmark {
    pub name: String,
    /// Such as "Neighborhood", "Museum" or "Winter sports".
    pub kind: String,
    pub spot: Spot,
    /// People live there. It is no single place to go to.
    pub is_area: bool,
    /// From 0 to 4. A national arena has 3, and a hotel 1.
    pub fame: f64,
}

/// The least detailed tiles that have the names of districts.
pub const DISTRICTS: u8 = 13;

/// Those in a square, as far as tiles with this `z` have them. Empty if they are not here.
pub fn landmarks(map: &Map, square: Tile, z: u8) -> Vec<Landmark> {
    let count = 1u32 << z.saturating_sub(square.z);
    let tiles = (0..count).flat_map(|down| (0..count).map(move |across| (across, down)));
    let tiles = tiles.map(|(across, down)| Tile { z, x: square.x * count + across, y: square.y * count + down });
    tiles.flat_map(|tile| in_tile(map, tile)).collect()
}

fn in_tile(map: &Map, tile: Tile) -> Vec<Landmark> {
    let Some(shapes) = map.shapes(tile) else { return Vec::new() };
    let (corner, wide) = tile.on_map();
    let step = wide / f64::from(EXTENT);
    let mut found = Vec::new();
    for (layer, is_area) in [("places", true), ("pois", false)] {
        let Some(layer) = shapes.layer(layer) else { continue };
        for feature in &layer.features {
            let Some(&(x, y)) = feature.parts.first().and_then(|part| part.first()) else { continue };
            // What is beyond the edge is in the next tile too.
            let is_here = (0. ..EXTENT).contains(&x) && (0. ..EXTENT).contains(&y);
            let Some(name) = layer.name(feature).filter(|_| is_here) else { continue };
            let kind = match (layer.kind(feature), layer.detail(feature)) {
                ("neighbourhood" | "macrohood", _) => "Neighborhood".into(),
                ("locality", "city") => "City".into(),
                ("locality", "town") => "Town".into(),
                ("locality", _) => "Village".into(),
                ("administrative", _) => "District".into(),
                // Countries and regions.
                _ if is_area => continue,
                (kind, _) => in_words(kind),
            };
            let is_area = is_area || kind == "District";
            let spot = World { x: corner.x + f64::from(x) * step, y: corner.y + f64::from(y) * step }.spot();
            let from = layer.number(feature, "min_zoom").unwrap_or(15.);
            found.push(Landmark { name: name.into(), kind, spot, is_area, fame: (15. - from).clamp(0., 4.) });
        }
    }
    found
}

/// `winter_sports` are "Winter sports".
fn in_words(word: &str) -> String {
    let mut letters = word.replace('_', " ").replace("centre", "center");
    if let Some(first) = letters.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    letters
}
