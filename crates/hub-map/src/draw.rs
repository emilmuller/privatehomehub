//! Paints the ground: land, water, woods, streets and houses. In layers, from the ground up.

use tiny_skia::{Color, FillRule, LineCap, LineJoin, Paint, Path, PathBuilder, Pixmap, Stroke, StrokeDash, Transform};

use crate::{
    Shapes, Tile,
    read::{EXTENT, Feature, Form, Layer},
};

/// A picture with red, green, blue and opacity for each pixel. The colours are multiplied with the opacity.
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

impl From<Pixmap> for Picture {
    fn from(pixmap: Pixmap) -> Self {
        Self { width: pixmap.width(), height: pixmap.height(), pixels: pixmap.take() }
    }
}

/// The colours of the map. They are quiet, because the people on it are what matters.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Palette {
    land: u32,
    town: u32,
    work: u32,
    wood: u32,
    grass: u32,
    sand: u32,
    ice: u32,
    pitch: u32,
    square: u32,
    water: u32,
    house: u32,
    house_edge: u32,
    street: u32,
    street_edge: u32,
    main: u32,
    main_edge: u32,
    motorway: u32,
    motorway_edge: u32,
    path: u32,
    rail: u32,
    ferry: u32,
    border: u32,
    pub(crate) halo: u32,
    pub(crate) place: u32,
    pub(crate) district: u32,
    pub(crate) road_name: u32,
    pub(crate) water_name: u32,
    pub(crate) green_name: u32,
}

impl Palette {
    pub const LIGHT: Self = Self {
        land: 0xf6f4f0,
        town: 0xf0ede8,
        work: 0xecebee,
        wood: 0xd3e6cb,
        grass: 0xdeedd3,
        sand: 0xf3ead2,
        ice: 0xf4fafd,
        pitch: 0xc9e4c2,
        square: 0xefebe6,
        water: 0xa9d5ee,
        house: 0xe5e0d9,
        house_edge: 0xd8d1c8,
        street: 0xffffff,
        street_edge: 0xddd8d0,
        main: 0xfff4d1,
        main_edge: 0xe5d29b,
        motorway: 0xffd98a,
        motorway_edge: 0xe0ac4d,
        path: 0xcbbfae,
        rail: 0xbab6b8,
        ferry: 0x79b3d6,
        border: 0xa79bb0,
        halo: 0xfbfaf8,
        place: 0x2b2f36,
        district: 0x6c6875,
        road_name: 0x6b655c,
        water_name: 0x3a7ba3,
        green_name: 0x4a7a4a,
    };

    pub const DARK: Self = Self {
        land: 0x23262b,
        town: 0x272a30,
        work: 0x292b33,
        wood: 0x21322a,
        grass: 0x25362c,
        sand: 0x35322a,
        ice: 0x3a4148,
        pitch: 0x294033,
        square: 0x2b2e34,
        water: 0x142c40,
        house: 0x30343b,
        house_edge: 0x3a3f47,
        street: 0x3f444d,
        street_edge: 0x1e2025,
        main: 0x545048,
        main_edge: 0x1f1f21,
        motorway: 0x7a6238,
        motorway_edge: 0x2a2419,
        path: 0x4b4d52,
        rail: 0x51535c,
        ferry: 0x2f5b7c,
        border: 0x7b7088,
        halo: 0x1a1d21,
        place: 0xeef0f3,
        district: 0xa7a9b6,
        road_name: 0xb3aea4,
        water_name: 0x6fa9d0,
        green_name: 0x86b08a,
    };

    /// Where the map is still on its way.
    pub fn land(&self) -> u32 {
        self.land
    }
}

pub(crate) fn color(value: u32) -> Color {
    let [_, r, g, b] = value.to_be_bytes();
    Color::from_rgba8(r, g, b, 255)
}

pub(crate) fn paint(value: u32) -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color(color(value));
    paint.anti_alias = true;
    paint
}

/// Gets thicker with every step closer. `at` lists some widths, for `z` in between it is worked out.
fn width(z: f32, at: &[(f32, f32)]) -> f32 {
    let after = at.iter().position(|(other, _)| *other > z);
    match after {
        Some(0) => at[0].1,
        None => at[at.len() - 1].1,
        Some(after) => {
            let ((from, thin), (to, thick)) = (at[after - 1], at[after]);
            let way = (z - from) / (to - from);
            if thin <= 0. { thick * way } else { thin * (thick / thin).powf(way) }
        }
    }
}

struct Road {
    /// The more important ones are painted later.
    rank: u8,
    width: f32,
    /// Around it, on both sides together.
    edge: f32,
    fill: u32,
    edge_color: u32,
}

fn road(layer: &Layer, feature: &Feature, z: f32, colors: &Palette) -> Option<Road> {
    let is_link = layer.has(feature, "is_link");
    let slim = if is_link { 0.62 } else { 1. };
    let edge = width(z, &[(9., 0.6), (14., 1.3), (18., 2.2)]);
    let new = |rank, width, fill, edge_color| Some(Road { rank, width: width * slim, edge, fill, edge_color });
    let main = |rank, wide| new(rank, wide, colors.main, colors.main_edge);
    let street = |rank, wide| new(rank, wide, colors.street, colors.street_edge);
    match (layer.kind(feature), layer.detail(feature)) {
        ("highway", _) => {
            let wide = width(z, &[(4., 0.6), (8., 1.6), (11., 3.), (14., 7.), (18., 34.)]);
            new(6, wide, colors.motorway, colors.motorway_edge)
        }
        ("major_road", "trunk" | "trunk_link") => {
            main(5, width(z, &[(6., 0.7), (9., 1.5), (11., 2.5), (14., 6.5), (18., 32.)]))
        }
        ("major_road", "primary" | "primary_link") => {
            main(4, width(z, &[(7., 0.5), (10., 1.4), (12., 2.6), (14., 6.), (18., 30.)]))
        }
        ("major_road", "secondary" | "secondary_link") => {
            street(3, width(z, &[(8., 0.5), (11., 1.4), (14., 5.4), (18., 27.)]))
        }
        ("major_road", _) => street(2, width(z, &[(10., 0.6), (12., 1.4), (14., 4.8), (18., 24.)])),
        ("minor_road", "service") => street(0, width(z, &[(13., 0.4), (15., 2.), (18., 11.)])),
        ("minor_road", _) => street(1, width(z, &[(12., 0.5), (14., 3.2), (18., 20.)])),
        ("other", "living_street" | "pedestrian") => street(1, width(z, &[(12., 0.5), (14., 2.8), (18., 18.)])),
        _ => None,
    }
}

/// The picture of a tile, `size` pixels wide. If it is closer than [`Tile::CLOSEST`], it is a part of the one in
/// `shapes`. `scale` says how many pixels of the screen make one of the layout.
pub fn draw(shapes: &Shapes, tile: Tile, size: u32, scale: f32, colors: &Palette) -> Picture {
    let mut pixmap = Pixmap::new(size.max(1), size.max(1)).expect("tiles are small");
    let source = tile.above(Tile::CLOSEST);
    let parts = (1u32 << (tile.z - source.z)) as f32;
    let steps = size as f32 * parts / EXTENT;
    let part = |whole: u32, of: u32| (whole - (of << (tile.z - source.z))) as f32 * size as f32;
    let place = Transform::from_row(steps, 0., 0., steps, -part(tile.x, source.x), -part(tile.y, source.y));
    // How close it really is, with everything in between two steps.
    let z = f32::from(tile.z) + (size as f32 / scale / 512.).log2();
    let mut canvas = Canvas { pixmap: &mut pixmap, place, steps, scale, reach: size as f32 };

    if tile.z < 6 {
        // Without a piece of land there is the sea, and far away the land comes in many colours.
        canvas.pixmap.fill(color(colors.water));
        canvas.areas(shapes.layer("earth"), |_, _| Some(colors.land));
        canvas.areas(shapes.layer("landcover"), |layer, feature| match layer.kind(feature) {
            "forest" => Some(colors.wood),
            "grassland" | "scrub" => Some(colors.grass),
            "barren" => Some(colors.sand),
            "glacier" => Some(colors.ice),
            _ => None,
        });
    } else {
        canvas.pixmap.fill(color(colors.land));
    }
    canvas.areas(shapes.layer("landuse"), |layer, feature| {
        Some(match layer.kind(feature) {
            "residential" => colors.town,
            "wood" | "forest" => colors.wood,
            "nature_reserve" | "national_park" | "protected_area" if z < 9. => return None,
            "park" | "grass" | "meadow" | "grassland" | "golf_course" | "village_green" | "garden" | "cemetery"
            | "recreation_ground" | "allotments" | "scrub" | "dog_park" | "zoo" | "orchard" => colors.grass,
            "pitch" | "playground" | "stadium" => colors.pitch,
            "beach" | "sand" => colors.sand,
            "glacier" => colors.ice,
            "industrial" | "commercial" | "railway" | "aerodrome" | "military" | "hospital" | "school"
            | "university" | "college" | "kindergarten" => colors.work,
            "pedestrian" | "platform" => colors.square,
            _ => return None,
        })
    });
    canvas.areas(shapes.layer("water"), |layer, feature| {
        (layer.kind(feature) != "swimming_pool" || z > 15.).then_some(colors.water)
    });
    canvas.lines(shapes.layer("water"), |_, _| Some((colors.water, width(z, &[(9., 0.6), (13., 1.6), (18., 9.)]))));

    let roads = shapes.layer("roads");
    canvas.dashed(roads, [5., 4.], |layer, feature| (layer.kind(feature) == "ferry").then_some((colors.ferry, 1.2)));
    if z > 13.6 {
        let wide = width(z, &[(13., 0.8), (16., 1.6), (18., 2.6)]);
        canvas.dashed(roads, [3., 1.6], |layer, feature| {
            let is_minor = matches!(layer.detail(feature), "sidewalk" | "crossing" | "corridor");
            (layer.kind(feature) == "path" && !is_minor).then_some((colors.path, wide))
        });
        canvas.areas(shapes.layer("buildings"), |_, _| Some(colors.house));
        if z > 15. {
            canvas.outlines(shapes.layer("buildings"), colors.house_edge, 0.8);
        }
    }
    canvas.lines(roads, |layer, feature| {
        let is_seen = layer.kind(feature) == "rail" && !layer.has(feature, "is_tunnel") && z > 10.;
        is_seen.then(|| (colors.rail, width(z, &[(10., 0.7), (14., 1.4), (18., 3.)])))
    });
    if let Some(layer) = roads {
        let mut all: Vec<(Road, Path, bool)> = layer
            .features
            .iter()
            .filter(|feature| feature.form == Form::Line)
            .filter_map(|feature| {
                let road = road(layer, feature, z, colors)?;
                Some((road, canvas.path(feature, false)?, layer.has(feature, "is_tunnel")))
            })
            .collect();
        all.sort_by_key(|(road, _, is_tunnel)| (!is_tunnel, road.rank));
        // First everything around them, so that streets run into each other.
        for (road, path, is_tunnel) in &all {
            if z > 10.5 || road.rank >= 5 {
                let edge = if *is_tunnel { colors.house_edge } else { road.edge_color };
                canvas.stroke(path, edge, road.width + road.edge, None);
            }
        }
        for (road, path, is_tunnel) in &all {
            canvas.stroke(path, if *is_tunnel { colors.town } else { road.fill }, road.width, None);
        }
    }
    canvas.dashed(shapes.layer("boundaries"), [6., 3.], |layer, feature| match layer.kind(feature) {
        "country" => Some((colors.border, 1.3)),
        "region" if z > 4.5 => Some((colors.border, 0.6)),
        _ => None,
    });
    pixmap.into()
}

struct Canvas<'a> {
    pixmap: &'a mut Pixmap,
    place: Transform,
    /// Pixels in one step of the tile.
    steps: f32,
    scale: f32,
    reach: f32,
}

impl Canvas<'_> {
    fn path(&self, feature: &Feature, closed: bool) -> Option<Path> {
        // What is far outside costs time and shows nothing. Enough is left for the widest street.
        let margin = 40. * self.scale;
        let sees = |part: &&Vec<(f32, f32)>| {
            let (mut left, mut top, mut right, mut bottom) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
            for (x, y) in part.iter() {
                (left, right) = (left.min(*x), right.max(*x));
                (top, bottom) = (top.min(*y), bottom.max(*y));
            }
            let x = |x: f32| x * self.steps + self.place.tx;
            let y = |y: f32| y * self.steps + self.place.ty;
            x(right) > -margin && y(bottom) > -margin && x(left) < self.reach + margin && y(top) < self.reach + margin
        };
        let mut path = PathBuilder::new();
        for part in feature.parts.iter().filter(sees) {
            let mut points = part.iter();
            let Some((x, y)) = points.next() else { continue };
            path.move_to(*x, *y);
            points.for_each(|(x, y)| path.line_to(*x, *y));
            if closed {
                path.close();
            }
        }
        path.finish()?.transform(self.place)
    }

    fn areas(&mut self, layer: Option<&Layer>, look: impl Fn(&Layer, &Feature) -> Option<u32>) {
        let Some(layer) = layer else { return };
        for feature in layer.features.iter().filter(|feature| feature.form == Form::Area) {
            if let Some(value) = look(layer, feature)
                && let Some(path) = self.path(feature, true)
            {
                self.pixmap.fill_path(&path, &paint(value), FillRule::EvenOdd, Transform::identity(), None);
            }
        }
    }

    fn outlines(&mut self, layer: Option<&Layer>, value: u32, width: f32) {
        let Some(layer) = layer else { return };
        for feature in layer.features.iter().filter(|feature| feature.form == Form::Area) {
            if let Some(path) = self.path(feature, true) {
                self.stroke(&path, value, width, None);
            }
        }
    }

    fn lines(&mut self, layer: Option<&Layer>, look: impl Fn(&Layer, &Feature) -> Option<(u32, f32)>) {
        self.each_line(layer, None, look);
    }

    fn dashed(&mut self, layer: Option<&Layer>, dash: [f32; 2], look: impl Fn(&Layer, &Feature) -> Option<(u32, f32)>) {
        self.each_line(layer, Some(dash), look);
    }

    fn each_line(
        &mut self,
        layer: Option<&Layer>,
        dash: Option<[f32; 2]>,
        look: impl Fn(&Layer, &Feature) -> Option<(u32, f32)>,
    ) {
        let Some(layer) = layer else { return };
        for feature in layer.features.iter().filter(|feature| feature.form == Form::Line) {
            if let Some((value, width)) = look(layer, feature)
                && let Some(path) = self.path(feature, false)
            {
                self.stroke(&path, value, width, dash);
            }
        }
    }

    fn stroke(&mut self, path: &Path, value: u32, width: f32, dash: Option<[f32; 2]>) {
        let dash = dash.and_then(|dash| StrokeDash::new(dash.map(|length| length * self.scale).to_vec(), 0.));
        // Round ends would close the gaps between dashes.
        let line_cap = if dash.is_some() { LineCap::Butt } else { LineCap::Round };
        let stroke =
            Stroke { width: width * self.scale, line_cap, line_join: LineJoin::Round, dash, ..Stroke::default() };
        self.pixmap.stroke_path(path, &paint(value), &stroke, Transform::identity(), None);
    }
}
