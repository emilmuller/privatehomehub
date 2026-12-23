//! Says in words where something is, from the map that is here already. So nobody has to be asked, who would learn it.

use crate::{
    Map, Spot, Tile, World,
    read::{EXTENT, Form},
};

/// In metres. Whoever is less sure than this where something is cannot tell the street.
pub const SURE: f64 = 120.;

/// Such as `Storgata, Grønland`, or only `Grønland` if it may be `unsure` metres away from there. `None` if the map for
/// it is not here, or there is nothing with a name around.
pub fn describe(map: &Map, spot: Spot, unsure: f64) -> Option<String> {
    let on_map = spot.on_map();
    let tile = Tile::at(on_map, Tile::CLOSEST);
    let metre = on_map.of_a_metre();
    let street = nearest(map, tile, on_map, "roads", |kind, _| match kind {
        "highway" | "major_road" | "minor_road" | "other" | "path" => Some(1.),
        _ => None,
    })
    .filter(|(_, away)| unsure < SURE && *away < 90. * metre);
    // The closest name around, where a farm has to be closer than a town.
    let place = |z: u8, far: f64| {
        let tile = tile.above(z);
        let found = nearest(map, tile, on_map, "places", |kind, detail| match (kind, detail) {
            ("neighbourhood", _) => Some(1.),
            ("macrohood", _) => Some(1.4),
            ("locality", "city") => Some(0.6),
            ("locality", "town") => Some(0.8),
            ("locality", "village") => Some(1.),
            ("locality", _) => Some(2.5),
            _ => None,
        });
        found.filter(|(_, away)| *away < far * metre)
    };
    let place = place(Tile::CLOSEST, 1500.).or_else(|| place(11, 8000.)).or_else(|| place(8, 40_000.));
    match (street, place) {
        (Some((street, _)), Some((place, _))) if street != place => Some(format!("{street}, {place}")),
        (Some((name, _)), _) => Some(name),
        (None, Some((place, away))) => Some(if away < 1500. * metre { place } else { format!("Near {place}") }),
        (None, None) => None,
    }
}

/// The nearest thing with a name in a layer, and how far away it is on the map. `weigh` makes some seem further away.
fn nearest(
    map: &Map,
    tile: Tile,
    spot: World,
    layer: &str,
    weigh: impl Fn(&str, &str) -> Option<f64>,
) -> Option<(String, f64)> {
    let shapes = map.shapes(tile)?;
    let layer = shapes.layer(layer)?;
    let (corner, wide) = tile.on_map();
    let step = wide / f64::from(EXTENT);
    let here = (((spot.x - corner.x) / step) as f32, ((spot.y - corner.y) / step) as f32);
    let mut best: Option<(&str, f64, f64)> = None;
    for feature in &layer.features {
        let Some(weight) = weigh(layer.kind(feature), layer.detail(feature)) else { continue };
        let Some(name) = layer.name(feature) else { continue };
        let away = match feature.form {
            Form::Point => {
                feature.parts.iter().flatten().map(|at| (at.0 - here.0).hypot(at.1 - here.1)).fold(f32::MAX, f32::min)
            }
            _ => feature
                .parts
                .iter()
                .flat_map(|part| part.windows(2))
                .map(|line| beside(here, line))
                .fold(f32::MAX, f32::min),
        };
        let away = f64::from(away) * step;
        if best.is_none_or(|(_, seems, _)| away * weight < seems) {
            best = Some((name, away * weight, away));
        }
    }
    best.map(|(name, _, away)| (name.to_owned(), away))
}

/// How far a point is from a line between two others.
fn beside(point: (f32, f32), line: &[(f32, f32)]) -> f32 {
    let (from, to) = (line[0], line[1]);
    let (along_x, along_y) = (to.0 - from.0, to.1 - from.1);
    let length = along_x * along_x + along_y * along_y;
    let part = if length > 0. {
        (((point.0 - from.0) * along_x + (point.1 - from.1) * along_y) / length).clamp(0., 1.)
    } else {
        0.
    };
    (from.0 + along_x * part - point.0).hypot(from.1 + along_y * part - point.1)
}
