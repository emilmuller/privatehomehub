//! Finds everything in a tile that is written on the map, and says how important it is.

use std::collections::HashMap;

use crate::{
    Exact, Group, Palette, Town, World,
    labels::{At, Name, Style},
    lines::{Line, Point, distance, join, within_tile},
    read::{Feature, Form, Layer, Shapes},
    sights::sort,
};

/// From here on, houses have numbers.
pub(crate) const NUMBERS: f32 = 16.3;

/// Collects them, tile by tile.
pub(crate) struct Names<'a> {
    pub z: f32,
    pub colors: &'a Palette,
    pub found: Vec<Name>,
    /// Lines with the same name, and how it is written there. They are put together when all tiles are through.
    lines: HashMap<(String, u8), (Style, f32, Vec<Line>)>,
    shields: HashMap<String, Vec<Line>>,
}

/// From a place in the tile to one in the picture.
type Place<'a> = &'a dyn Fn(Point) -> Point;

fn first(feature: &Feature) -> Option<Point> {
    feature.parts.first()?.first().copied()
}

impl<'a> Names<'a> {
    pub fn new(z: f32, colors: &'a Palette) -> Self {
        Self { z, colors, found: Vec::new(), lines: HashMap::new(), shields: HashMap::new() }
    }

    /// `has_numbers` says that the numbers of the houses are known from somewhere better.
    pub fn read(&mut self, shapes: &Shapes, has_numbers: bool, place: Place, on_map: &dyn Fn(Point) -> World) {
        type Look<'a> = fn(&mut Names<'a>, &Layer, &Feature, Place);
        let looks: [(&str, Look<'a>); 4] =
            [("places", Self::place), ("water", Self::water), ("roads", Self::road), ("buildings", Self::number)];
        for (name, look) in looks.into_iter().filter(|(name, _)| !has_numbers || *name != "buildings") {
            let Some(layer) = shapes.layer(name) else { continue };
            for feature in &layer.features {
                look(self, layer, feature, place);
            }
        }
        for layer in shapes.layer("pois").into_iter() {
            for feature in &layer.features {
                self.sight(layer, feature, place, on_map);
            }
        }
    }

    /// All of them, the most important ones first.
    pub fn finish(mut self) -> Vec<Name> {
        for ((text, _), (style, rank, lines)) in std::mem::take(&mut self.lines) {
            for line in join(lines, 1.5) {
                // A long street is found more easily, and easier to write on.
                let long = crate::lines::length(&line);
                let rank = rank - (long / 2000.).min(0.9);
                self.found.push(Name { text: text.clone(), style, at: At::Line(line), rank });
            }
        }
        let style = Style { strong: true, ..Style::new(10.5, self.colors.shield_name) };
        for (text, lines) in std::mem::take(&mut self.shields) {
            for line in join(lines, 1.5) {
                self.found.push(Name { text: text.clone(), style, at: At::Shield(line), rank: 49. });
            }
        }
        self.found.sort_by(|a, b| a.rank.total_cmp(&b.rank).then_with(|| a.text.cmp(&b.text)));
        self.found
    }

    fn spot(&mut self, text: &str, style: Style, at: Point, rank: f32) {
        self.found.push(Name { text: text.into(), style, at: At::Spot(at.0, at.1), rank });
    }

    fn place(&mut self, layer: &Layer, feature: &Feature, place: Place) {
        let (Some(text), Some(spot)) = (layer.name(feature), first(feature)) else { return };
        let (z, colors) = (self.z, self.colors);
        // From 0 for a farm to about 15 for the largest cities.
        let people = layer.number(feature, "population_rank").unwrap_or(0.) as f32;
        let grown = |from: f32, to: f32| (from + (z - 4.) * (to - from) / 10.).clamp(from, to);
        let style = |size, strong, color, space| Style { strong, space, ..Style::new(size, color) };
        let (style, rank) = match (layer.kind(feature), layer.detail(feature)) {
            ("country", _) if z < 7. => (style(grown(13., 19.), true, colors.district, 0.6), 0.),
            ("region", _) if (4.5..8.).contains(&z) => (style(12., false, colors.district, 0.8), 30.),
            ("locality", "city") if z < 14.5 => {
                let size = grown(12., 21.) + (people - 9.).max(0.) * 0.5;
                (Style { dot: z < 8., ..style(size, true, colors.place, 0.) }, 5. - people)
            }
            ("locality", "town") if (6.4..15.5).contains(&z) => {
                (Style { dot: z < 9., ..style(grown(10., 17.), true, colors.place, 0.) }, 15. - people)
            }
            ("locality", "village") if (9.5..16.5).contains(&z) => {
                (style(grown(9., 15.), true, colors.place, 0.), 24. - people)
            }
            ("locality", _) if (12.5..17.).contains(&z) => (style(12., false, colors.district, 0.), 45. - people),
            ("macrohood", _) if (10.5..15.8).contains(&z) => (style(grown(8., 14.), true, colors.district, 0.4), 20.),
            ("neighbourhood", _) if (12.4..17.).contains(&z) => (style(12.5, true, colors.district, 0.4), 28.),
            _ => return,
        };
        self.spot(text, style, place(spot), rank);
    }

    fn water(&mut self, layer: &Layer, feature: &Feature, place: Place) {
        let Some(text) = layer.name(feature) else { return };
        let style = |size| Style { space: 0.5, ..Style::new(size, self.colors.water_name) };
        match feature.form {
            Form::Point => {
                let least = layer.number(feature, "min_zoom").unwrap_or(0.) as f32;
                if let Some(spot) = first(feature).filter(|_| self.z + 1. > least) {
                    let size = if matches!(layer.kind(feature), "ocean" | "sea") { 14. } else { 12. };
                    let style = style(size);
                    self.spot(text, style, place(spot), 18. + least);
                }
            }
            Form::Line if self.z > 12.5 => {
                let style = style(12.);
                self.along(text, 0, style, 40., feature, place);
            }
            _ => {}
        }
    }

    fn road(&mut self, layer: &Layer, feature: &Feature, place: Place) {
        if feature.form != Form::Line {
            return;
        }
        let kind = layer.kind(feature);
        let detail = layer.detail(feature);
        let from = match (kind, detail) {
            ("highway", _) => 7.,
            ("major_road", "trunk") => 8.,
            ("major_road", "primary") => 10.,
            ("major_road", "secondary") => 12.,
            _ => f32::MAX,
        };
        if self.z > from
            && let Some(shield) = layer.text(feature, "shield_text").filter(|text| (1..=7).contains(&text.len()))
        {
            let lines = self.shields.entry(shield.into()).or_default();
            lines.extend(feature.parts.iter().flat_map(|part| within_tile(part)).map(|part| on(part, place)));
        }
        if self.z > 16.3 && kind.ends_with("road") && !layer.has(feature, "is_link") {
            self.arrows(layer.text(feature, "oneway"), feature, place);
        }
        let Some(text) = layer.name(feature) else { return };
        let (from, size, rank, class) = match (kind, detail) {
            ("highway", _) => (12., 12., 50., 1),
            ("major_road", "trunk" | "primary") => (12., 12.5, 51., 1),
            ("major_road", _) => (12.8, 12., 53., 1),
            ("minor_road", "service") => (16., 11., 67., 2),
            ("minor_road" | "other", _) => (13.8, 11.5, 56., 1),
            ("path", "pedestrian") => (14.4, 11.5, 57., 1),
            ("path", _) => (15.5, 11., 67.5, 2),
            _ => return,
        };
        if self.z > from {
            let size = size + (self.z - 14.).clamp(0., 3.) * 0.8;
            let style = Style { space: 0.2, ..Style::new(size, self.colors.road_name) };
            self.along(text, class, style, rank, feature, place);
        }
    }

    fn along(&mut self, text: &str, class: u8, style: Style, rank: f32, feature: &Feature, place: Place) {
        let (known, least, lines) = self.lines.entry((text.into(), class)).or_insert_with(|| (style, rank, Vec::new()));
        if rank < *least {
            (*known, *least) = (style, rank);
        }
        lines.extend(feature.parts.iter().flat_map(|part| within_tile(part)).map(|part| on(part, place)));
    }

    /// Which way one may drive.
    fn arrows(&mut self, oneway: Option<&str>, feature: &Feature, place: Place) {
        let turn = match oneway {
            Some("yes" | "1" | "true") => 0.,
            Some("-1") => std::f32::consts::PI,
            _ => return,
        };
        for part in feature.parts.iter().flat_map(|part| within_tile(part)) {
            let line = on(part, place);
            for pair in line.windows(2).filter(|pair| distance(pair[0], pair[1]) > 34.) {
                let (from, to) = (pair[0], pair[1]);
                let angle = (to.1 - from.1).atan2(to.0 - from.0) + turn;
                let count = (distance(from, to) / 150.).ceil();
                for step in 0..count as usize {
                    let far = (step as f32 + 0.5) / count;
                    let at = (from.0 + (to.0 - from.0) * far, from.1 + (to.1 - from.1) * far);
                    let style = Style::new(9., self.colors.arrow);
                    self.found.push(Name { text: String::new(), style, at: At::Arrow(at.0, at.1, angle), rank: 90. });
                }
            }
        }
    }

    /// The number of a house.
    fn number(&mut self, layer: &Layer, feature: &Feature, place: Place) {
        if self.z < NUMBERS || layer.kind(feature) != "address" {
            return;
        }
        if let (Some(number), Some(spot)) = (layer.text(feature, "addr_housenumber"), first(feature)) {
            self.write_number(number, place(spot));
        }
    }

    fn write_number(&mut self, number: &str, (x, y): Point) {
        let style = Style::new(10. + (self.z - NUMBERS).clamp(0., 2.), self.colors.house_name);
        self.found.push(Name { text: number.into(), style, at: At::Number(x, y), rank: 70. });
    }

    /// The numbers of all houses for which `place` finds a place in the picture.
    pub fn houses(&mut self, town: &Town, place: &dyn Fn(Exact) -> Option<Point>) {
        for house in &town.houses {
            if let Some(at) = place(house.at) {
                self.write_number(&house.number, at);
            }
        }
    }

    fn sight(&mut self, layer: &Layer, feature: &Feature, place: Place, on_map: &dyn Fn(Point) -> World) {
        let Some(sort) = sort(layer.kind(feature)) else { return };
        let text = layer.name(feature).unwrap_or_default();
        // The well-known ones have a smaller number, and are there from further away.
        let least = layer.number(feature, "min_zoom").unwrap_or(15.) as f32;
        let from = if least < 14. { sort.from.min(least) } else { sort.from };
        if self.z < from || (text.is_empty() && !sort.is_small && self.z < from + 1.2) {
            return;
        }
        let Some(spot) = first(feature) else { return };
        let color = self.colors.group(sort.group);
        let style = Style::new(if sort.group == Group::Transport { 12. } else { 11.5 }, color);
        let (x, y) = place(spot);
        let rank = sort.rank + (least - 15.).clamp(-6., 0.5) * 2. + if text.is_empty() { 12. } else { 0. };
        let text = if sort.is_small { "" } else { text };
        self.found.push(Name { text: text.into(), style, at: At::Sight { x, y, sort, spot: on_map(spot) }, rank });
    }
}

fn on(line: Line, place: Place) -> Line {
    line.into_iter().map(place).collect()
}
