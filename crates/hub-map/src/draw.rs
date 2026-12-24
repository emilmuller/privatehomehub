//! Paints the ground: land, water, woods, streets and houses. In layers, from the ground up.

use tiny_skia::{
    Color, FillRule, LineCap, LineJoin, Paint, Path, PathBuilder, PathSegment, Pixmap, Point, Stroke, StrokeDash,
    Transform,
};

use crate::{
    Group, Shapes, Tile,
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

/// The colours of the map.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Palette {
    land: u32,
    town: u32,
    work: u32,
    trade: u32,
    school: u32,
    hospital: u32,
    field: u32,
    wood: u32,
    grass: u32,
    park: u32,
    grave: u32,
    wetland: u32,
    sand: u32,
    rock: u32,
    ice: u32,
    pitch: u32,
    pitch_edge: u32,
    play: u32,
    square: u32,
    water: u32,
    water_edge: u32,
    tree: u32,
    tree_light: u32,
    house: u32,
    house_edge: u32,
    house_shade: u32,
    tower: u32,
    street: u32,
    street_edge: u32,
    main: u32,
    main_edge: u32,
    motorway: u32,
    motorway_edge: u32,
    footway: u32,
    footway_edge: u32,
    path: u32,
    cycleway: u32,
    steps: u32,
    runway: u32,
    rail: u32,
    rail_light: u32,
    ferry: u32,
    border: u32,
    pub(crate) halo: u32,
    pub(crate) place: u32,
    pub(crate) district: u32,
    pub(crate) road_name: u32,
    pub(crate) water_name: u32,
    pub(crate) house_name: u32,
    pub(crate) arrow: u32,
    pub(crate) shield: u32,
    pub(crate) shield_edge: u32,
    pub(crate) shield_name: u32,
    pub(crate) shield_europe: u32,
    pub(crate) icon: u32,
    /// For each [`Group`], in their order: the names, and what is behind the icons.
    groups: [(u32, u32); 10],
}

impl Palette {
    pub const LIGHT: Self = Self {
        land: 0xf5f2ec,
        town: 0xf0ece5,
        work: 0xe6e5ec,
        trade: 0xf7e9dc,
        school: 0xf6edcf,
        hospital: 0xf8e1e0,
        field: 0xeef0d8,
        wood: 0xb9dcae,
        grass: 0xd3ebc2,
        park: 0xc3e6b4,
        grave: 0xcfe0c4,
        wetland: 0xcfe6dc,
        sand: 0xf5e8c4,
        rock: 0xe3dfd9,
        ice: 0xeef8fc,
        pitch: 0xa6d89a,
        pitch_edge: 0x8cc680,
        play: 0xd9efc0,
        square: 0xece4e2,
        water: 0x97d0f0,
        water_edge: 0x7cbbe0,
        tree: 0x8fc983,
        tree_light: 0xa9d99c,
        house: 0xe2dad0,
        house_edge: 0xc6bbad,
        house_shade: 0xdad4ca,
        tower: 0xd8d2d3,
        street: 0xffffff,
        street_edge: 0xcfc8bd,
        main: 0xffeeb5,
        main_edge: 0xdcbf72,
        motorway: 0xffcb66,
        motorway_edge: 0xd9982f,
        footway: 0xfdfaf6,
        footway_edge: 0xd6c9b8,
        path: 0xb08d63,
        cycleway: 0x4f9bd9,
        steps: 0xc79a7d,
        runway: 0xd2d3dc,
        rail: 0xa19da3,
        rail_light: 0xf2f0f1,
        ferry: 0x5a9ccc,
        border: 0xa28fae,
        halo: 0xffffff,
        place: 0x22262d,
        district: 0x625d70,
        road_name: 0x57514a,
        water_name: 0x2c6f9c,
        house_name: 0x877b6c,
        arrow: 0xa9a196,
        shield: 0xffffff,
        shield_edge: 0x8d8a85,
        shield_name: 0x3a3a3a,
        shield_europe: 0x1d8a55,
        icon: 0xffffff,
        groups: [
            (0xb4560c, 0xf08a34),
            (0x2a62c0, 0x4a86ea),
            (0x2456b8, 0x3569d4),
            (0xbd3340, 0xe5545f),
            (0x7043b3, 0x9565d6),
            (0x8a5a1c, 0xb98338),
            (0x2f7a3d, 0x43a254),
            (0x13766d, 0x23a093),
            (0xa53b84, 0xcf5dac),
            (0x4d5a6b, 0x748296),
        ],
    };

    pub const DARK: Self = Self {
        land: 0x22252b,
        town: 0x262a30,
        work: 0x2b2d37,
        trade: 0x332d2b,
        school: 0x34322a,
        hospital: 0x3a2b2e,
        field: 0x2a2f2a,
        wood: 0x1f3a2a,
        grass: 0x263d2e,
        park: 0x234331,
        grave: 0x2b3b31,
        wetland: 0x223a3a,
        sand: 0x3b3729,
        rock: 0x34363a,
        ice: 0x3c4650,
        pitch: 0x2c5a3d,
        pitch_edge: 0x3a6f4d,
        play: 0x2f4a34,
        square: 0x30333a,
        water: 0x15344e,
        water_edge: 0x21496a,
        tree: 0x2f5c3e,
        tree_light: 0x3a6d4a,
        house: 0x373c45,
        house_edge: 0x4b525d,
        house_shade: 0x1b1e23,
        tower: 0x414753,
        street: 0x4b515c,
        street_edge: 0x1a1c21,
        main: 0x6b6046,
        main_edge: 0x1f1d1a,
        motorway: 0x94713a,
        motorway_edge: 0x2a2217,
        footway: 0x3f444d,
        footway_edge: 0x24272d,
        path: 0x8a7455,
        cycleway: 0x4783b5,
        steps: 0x8d705d,
        runway: 0x41454f,
        rail: 0x686c77,
        rail_light: 0x2b2e35,
        ferry: 0x3a75a0,
        border: 0x8a7a9a,
        halo: 0x17191d,
        place: 0xf2f4f7,
        district: 0xb2b1c3,
        road_name: 0xcac5ba,
        water_name: 0x7db8e0,
        house_name: 0x9b9587,
        arrow: 0x878c96,
        shield: 0x33373f,
        shield_edge: 0x7b808a,
        shield_name: 0xe4e6ea,
        shield_europe: 0x1f7a4e,
        icon: 0xffffff,
        groups: [
            (0xf6ae72, 0xc96a1e),
            (0x93b8fa, 0x3b6fcb),
            (0x86aefc, 0x3560bd),
            (0xff9a9f, 0xc4424d),
            (0xc8a6f5, 0x7c50b8),
            (0xe3b878, 0x96692a),
            (0x8bd298, 0x33833f),
            (0x72d3c8, 0x1b8176),
            (0xf0a0d6, 0xab4a8d),
            (0xb8c3d1, 0x5d6a7b),
        ],
    };

    /// Where the map is still on its way.
    pub fn land(&self) -> u32 {
        self.land
    }

    /// For the name of something.
    pub fn group(&self, group: Group) -> u32 {
        self.groups[group as usize].0
    }

    /// Behind its icon.
    pub fn disc(&self, group: Group) -> u32 {
        self.groups[group as usize].1
    }

    /// Of the icon itself.
    pub fn icon(&self) -> u32 {
        self.icon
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

/// The picture of a tile, `size` pixels wide. `shapes` are from `source`, which is this tile or a larger one that it is a
/// part of. `scale` says how many pixels of the screen make one of the layout.
pub fn draw(shapes: &Shapes, source: Tile, tile: Tile, size: u32, scale: f32, colors: &Palette) -> Picture {
    let mut pixmap = Pixmap::new(size.max(1), size.max(1)).expect("tiles are small");
    let parts = (1u32 << (tile.z - source.z)) as f32;
    let steps = size as f32 * parts / EXTENT;
    let part = |whole: u32, of: u32| (whole - (of << (tile.z - source.z))) as f32 * size as f32;
    let place = Transform::from_row(steps, 0., 0., steps, -part(tile.x, source.x), -part(tile.y, source.y));
    // How close it really is, with everything in between two steps.
    let z = f32::from(tile.z) + (size as f32 / scale / 512.).log2();
    let (corner, wide) = tile.on_map();
    let metre = (corner.of_a_metre() / wide) as f32 * size as f32;
    let mut canvas = Canvas { pixmap: &mut pixmap, place, steps, scale, metre, reach: size as f32 };

    canvas.ground(shapes, tile.z, z, colors);
    if z > 13.6 {
        canvas.paths(shapes, z, colors);
    }
    canvas.rails(shapes, z, colors);
    canvas.roads(shapes, z, colors);
    if z > 13.6 {
        canvas.houses(shapes, z, colors);
    }
    if z > 16. {
        canvas.trees(shapes, z, colors);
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
    /// Pixels in a metre.
    metre: f32,
    reach: f32,
}

/// Between two colours, `part` of the way to the second.
fn blend(from: u32, to: u32, part: f32) -> u32 {
    let (from, to) = (from.to_be_bytes(), to.to_be_bytes());
    u32::from_be_bytes(std::array::from_fn(|at| {
        (f32::from(from[at]) + (f32::from(to[at]) - f32::from(from[at])) * part) as u8
    }))
}

/// Everything that the edges of a shape pass over when it moves this far.
fn shadow(path: &Path, (right, down): (f32, f32)) -> Option<Path> {
    let mut shadow = PathBuilder::new();
    let mut side = |from: Point, to: Point| {
        // All of them turn the same way. Otherwise two that overlap would cancel each other out.
        let turns = (to.x - from.x) * down - (to.y - from.y) * right;
        let (from, to) = if turns < 0. { (to, from) } else { (from, to) };
        shadow.move_to(from.x, from.y);
        shadow.line_to(to.x, to.y);
        shadow.line_to(to.x + right, to.y + down);
        shadow.line_to(from.x + right, from.y + down);
        shadow.close();
    };
    let (mut first, mut last) = (Point::zero(), Point::zero());
    for segment in path.segments() {
        match segment {
            PathSegment::MoveTo(point) => (first, last) = (point, point),
            PathSegment::LineTo(point) => {
                side(last, point);
                last = point;
            }
            PathSegment::Close => side(last, first),
            // Houses have no others.
            _ => {}
        }
    }
    shadow.finish()
}

impl Canvas<'_> {
    /// Land, woods, parks, squares and water.
    fn ground(&mut self, shapes: &Shapes, tile_z: u8, z: f32, colors: &Palette) {
        if tile_z < 6 {
            // Without a piece of land there is the sea, and far away the land comes in many colours.
            self.pixmap.fill(color(colors.water));
            self.areas(shapes.layer("earth"), |_, _| Some(colors.land));
            self.areas(shapes.layer("landcover"), |layer, feature| match layer.kind(feature) {
                "forest" => Some(colors.wood),
                "grassland" | "scrub" => Some(colors.grass),
                "farmland" => Some(colors.field),
                "barren" => Some(colors.sand),
                "glacier" => Some(colors.ice),
                _ => None,
            });
        } else {
            self.pixmap.fill(color(colors.land));
        }
        let landuse = shapes.layer("landuse");
        self.areas(landuse, |layer, feature| {
            Some(match layer.kind(feature) {
                "residential" | "neighbourhood" => colors.town,
                "farmland" | "farmyard" | "orchard" | "vineyard" | "allotments" => colors.field,
                "wood" | "forest" => colors.wood,
                // They are borders around woods and lakes that are there as well.
                "nature_reserve" | "national_park" | "protected_area" => return None,
                "park" | "golf_course" | "village_green" | "garden" | "recreation_ground" | "zoo" => colors.park,
                "grass" | "meadow" | "grassland" | "scrub" | "heath" | "dog_park" | "camp_site" => colors.grass,
                "cemetery" => colors.grave,
                "wetland" => colors.wetland,
                "playground" => colors.play,
                "pitch" | "stadium" => colors.pitch,
                "beach" | "sand" => colors.sand,
                "bare_rock" | "scree" => colors.rock,
                "glacier" => colors.ice,
                "commercial" | "retail" | "supermarket" | "hotel" => colors.trade,
                "industrial" | "railway" | "aerodrome" | "military" => colors.work,
                "hospital" => colors.hospital,
                "school" | "university" | "college" | "kindergarten" | "library" | "townhall" => colors.school,
                "runway" | "taxiway" => colors.runway,
                "pedestrian" | "platform" | "footway" | "pier" | "marina" => colors.square,
                _ => return None,
            })
        });
        if z > 15. {
            self.outlines(landuse, 0.8, |layer, feature| match layer.kind(feature) {
                "pitch" => Some(colors.pitch_edge),
                "pedestrian" | "platform" => Some(colors.footway_edge),
                _ => None,
            });
        }
        let water = shapes.layer("water");
        self.areas(water, |layer, feature| (layer.kind(feature) != "swimming_pool" || z > 15.).then_some(colors.water));
        if z > 14. {
            self.outlines(water, 0.9, |_, _| Some(colors.water_edge));
        }
        self.lines(water, |layer, feature| {
            let wide = match layer.kind(feature) {
                "river" | "canal" => width(z, &[(9., 0.6), (13., 1.8), (18., 12.)]),
                _ => width(z, &[(11., 0.4), (14., 1.1), (18., 6.)]),
            };
            (!layer.has(feature, "is_tunnel") && !layer.has(feature, "tunnel")).then_some((colors.water, wide))
        });
    }

    /// For those on foot and by bike.
    fn paths(&mut self, shapes: &Shapes, z: f32, colors: &Palette) {
        let roads = shapes.layer("roads");
        let is = |layer: &Layer, feature: &Feature, kinds: &[&str]| {
            layer.kind(feature) == "path" && !layer.has(feature, "is_tunnel") && kinds.contains(&layer.detail(feature))
        };
        let wide = width(z, &[(13.6, 0.9), (16., 2.), (18., 5.), (20., 14.)]);
        let paved = ["footway", "pedestrian", "sidewalk", "crossing", ""];
        let shows = |detail: &str| z > 16.2 || !matches!(detail, "sidewalk" | "crossing");
        if z > 15. {
            for (color, more) in [(colors.footway_edge, 1.4), (colors.footway, 0.)] {
                self.lines(roads, |layer, feature| {
                    let is_seen = is(layer, feature, &paved) && shows(layer.detail(feature));
                    let slim = if layer.detail(feature) == "pedestrian" { 2. } else { 0.8 };
                    is_seen.then_some((color, wide * slim + more))
                });
            }
        } else {
            self.lines(roads, |layer, feature| {
                (is(layer, feature, &paved) && shows(layer.detail(feature))).then_some((colors.footway_edge, wide))
            });
        }
        let thin = width(z, &[(13.6, 0.8), (16., 1.4), (18., 2.4), (20., 4.)]);
        self.dashed(roads, [4., 3.], |layer, feature| {
            is(layer, feature, &["path", "track", "bridleway"]).then_some((colors.path, thin))
        });
        self.dashed(roads, [6., 2.5], |layer, feature| {
            is(layer, feature, &["cycleway"]).then_some((colors.cycleway, thin))
        });
        self.dashed(roads, [1.4, 1.2], |layer, feature| {
            is(layer, feature, &["steps"]).then_some((colors.steps, width(z, &[(14., 1.6), (16., 3.), (18., 6.)])))
        });
    }

    fn rails(&mut self, shapes: &Shapes, z: f32, colors: &Palette) {
        let roads = shapes.layer("roads");
        self.dashed(roads, [5., 4.], |layer, feature| (layer.kind(feature) == "ferry").then_some((colors.ferry, 1.2)));
        self.lines(roads, |layer, feature| {
            let wide = match (layer.kind(feature), layer.detail(feature)) {
                ("aeroway", "runway") => width(z, &[(10., 1.5), (14., 14.), (18., 90.)]),
                ("aeroway", _) => width(z, &[(11., 0.8), (14., 4.), (18., 30.)]),
                ("pier", _) => width(z, &[(13., 1.), (16., 4.), (18., 12.)]),
                _ => return None,
            };
            Some((if layer.kind(feature) == "pier" { colors.square } else { colors.runway }, wide))
        });
        let is_open = |layer: &Layer, feature: &Feature| {
            layer.kind(feature) == "rail" && !layer.has(feature, "is_tunnel") && z > 9.5
        };
        let is_slim = |detail: &str| matches!(detail, "tram" | "disused" | "miniature");
        let wide = width(z, &[(9.5, 0.7), (14., 1.8), (16., 3.2), (18., 5.)]);
        self.lines(roads, |layer, feature| {
            let slim = if is_slim(layer.detail(feature)) { 0.4 } else { 1. };
            is_open(layer, feature).then_some((colors.rail, (wide * slim).max(0.8)))
        });
        if z > 13. {
            // Railways are black and white on maps, all over the world.
            self.dashed(roads, [6., 6.], |layer, feature| {
                (is_open(layer, feature) && !is_slim(layer.detail(feature)))
                    .then_some((colors.rail_light, (wide - 1.4).max(0.5)))
            });
            self.dashed(roads, [3., 5.], |layer, feature| {
                let is_below = layer.kind(feature) == "rail" && layer.has(feature, "is_tunnel");
                is_below.then_some((colors.rail, 1.))
            });
        }
        self.dashed(roads, [10., 3.], |layer, feature| {
            (layer.kind(feature) == "aerialway").then_some((colors.rail, 1.2))
        });
    }

    fn roads(&mut self, shapes: &Shapes, z: f32, colors: &Palette) {
        let Some(layer) = shapes.layer("roads") else { return };
        /// Tunnels are below the ground and bridges above it.
        fn height(layer: &Layer, feature: &Feature) -> u8 {
            match (layer.has(feature, "is_tunnel"), layer.has(feature, "is_bridge")) {
                (true, _) => 0,
                (_, true) => 2,
                _ => 1,
            }
        }
        let mut all: Vec<(u8, Road, Path)> = layer
            .features
            .iter()
            .filter(|feature| feature.form == Form::Line)
            .filter_map(|feature| {
                let road = road(layer, feature, z, colors)?;
                Some((height(layer, feature), road, self.path(feature, false)?))
            })
            .collect();
        all.sort_by_key(|(height, road, _)| (*height, road.rank));
        for level in all.chunk_by(|a, b| a.0 == b.0) {
            // First everything around them, so that streets run into each other.
            for (height, road, path) in level {
                if z > 10.5 || road.rank >= 5 {
                    let more = if *height == 2 && z > 14. { 1. } else { 0. };
                    self.stroke(path, road.edge_color, road.width + road.edge + more, None);
                }
            }
            for (height, road, path) in level {
                let fill = if *height == 0 { blend(road.fill, colors.town, 0.65) } else { road.fill };
                self.stroke(path, fill, road.width, None);
            }
        }
    }

    /// With a shadow that is as long as they are high, so that one sees which ones are.
    fn houses(&mut self, shapes: &Shapes, z: f32, colors: &Palette) {
        let Some(layer) = shapes.layer("buildings") else { return };
        let mut houses: Vec<(f32, Path)> = layer
            .features
            .iter()
            .filter(|feature| feature.form == Form::Area)
            .filter_map(|feature| {
                let height = layer.number(feature, "height").unwrap_or(5.) as f32;
                Some((height, self.path(feature, true)?))
            })
            .collect();
        if z > 15. {
            for (height, path) in &houses {
                // Longer ones would end at the edge of the tile.
                let long = (height * 0.26).clamp(1., 6.5) * self.metre;
                if let Some(shadow) = shadow(path, (long * 0.75, long)) {
                    self.pixmap.fill_path(
                        &shadow,
                        &paint(colors.house_shade),
                        FillRule::Winding,
                        Transform::identity(),
                        None,
                    );
                }
            }
        }
        // Parts of a house that are higher are on top of the others.
        houses.sort_by(|a, b| a.0.total_cmp(&b.0));
        let edge = width(z, &[(15., 0.5), (17., 0.9), (20., 1.4)]);
        for (height, path) in &houses {
            let fill = blend(colors.house, colors.tower, ((height - 12.) / 60.).clamp(0., 1.));
            self.pixmap.fill_path(path, &paint(fill), FillRule::EvenOdd, Transform::identity(), None);
            if z > 14.8 {
                self.stroke(path, colors.house_edge, edge, None);
            }
        }
    }

    fn trees(&mut self, shapes: &Shapes, z: f32, colors: &Palette) {
        let Some(layer) = shapes.layer("pois") else { return };
        let opacity = ((z - 16.) * 1.6).clamp(0., 0.85);
        let fill = |value: u32| {
            let mut fill = paint(value);
            let mut color = color(value);
            color.set_alpha(opacity);
            fill.set_color(color);
            fill
        };
        for feature in layer.features.iter().filter(|feature| layer.kind(feature) == "tree") {
            for (x, y) in feature.parts.iter().flatten() {
                // Not all of them are the same, but each one is in every tile that it reaches into.
                let size = 1.9 + ((*x as i32 ^ *y as i32) & 7) as f32 * 0.13;
                let (x, y) = (x * self.steps + self.place.tx, y * self.steps + self.place.ty);
                let radius = (size * self.metre).max(1.8 * self.scale);
                if x < -radius || y < -radius || x > self.reach + radius || y > self.reach + radius {
                    continue;
                }
                for (color, x, y, radius) in [
                    (colors.tree, x, y, radius),
                    (colors.tree_light, x - radius * 0.22, y - radius * 0.22, radius * 0.6),
                ] {
                    if let Some(path) = PathBuilder::from_circle(x, y, radius) {
                        self.pixmap.fill_path(&path, &fill(color), FillRule::Winding, Transform::identity(), None);
                    }
                }
            }
        }
    }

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

    fn outlines(&mut self, layer: Option<&Layer>, width: f32, look: impl Fn(&Layer, &Feature) -> Option<u32>) {
        let Some(layer) = layer else { return };
        for feature in layer.features.iter().filter(|feature| feature.form == Form::Area) {
            if let Some(value) = look(layer, feature)
                && let Some(path) = self.path(feature, true)
            {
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
