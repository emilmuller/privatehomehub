//! Writes the names on the map. All of a window at once, so that none is cut off where two tiles meet, and the
//! important ones get their place first.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use tiny_skia::{FillRule, LineCap, LineJoin, Path, PathBuilder, Pixmap, Stroke, Transform};
use ttf_parser::{Face, GlyphId, OutlineBuilder};

use crate::{
    Map, Palette, Picture, Tile, World,
    draw::paint,
    read::{EXTENT, Feature, Form, Layer},
};

/// The part of the map that a picture shows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    pub center: World,
    /// How close. With every step, everything is twice as large, and at 0 the world is 512 wide.
    pub zoom: f64,
    /// In pixels of the layout.
    pub width: f32,
    pub height: f32,
    /// Pixels of the screen for each of these.
    pub scale: f32,
}

impl Frame {
    /// How wide the world would be.
    pub fn world(&self) -> f64 {
        512. * self.zoom.exp2()
    }

    /// From the upper left corner.
    pub fn place(&self, spot: World) -> (f32, f32) {
        let place = |at: f64, center: f64, size: f32| ((at - center) * self.world()) as f32 + size / 2.;
        (place(spot.x, self.center.x, self.width), place(spot.y, self.center.y, self.height))
    }

    pub fn spot(&self, x: f32, y: f32) -> World {
        let spot = |at: f32, size: f32, center: f64| center + f64::from(at - size / 2.) / self.world();
        World { x: spot(x, self.width, self.center.x), y: spot(y, self.height, self.center.y) }
    }

    /// The tiles in it at the closest step that is not closer than itself. More than 14 is possible.
    pub fn tiles(&self) -> Vec<Tile> {
        let z = self.zoom.floor().clamp(0., 20.) as u8;
        let first = Tile::at(self.spot(0., 0.), z);
        let last = Tile::at(self.spot(self.width, self.height), z);
        (first.y..=last.y).flat_map(|y| (first.x..=last.x).map(move |x| Tile { z, x, y })).collect()
    }
}

/// The letters of a font.
#[derive(Clone)]
pub struct Lettering(Arc<Fonts>);

struct Fonts {
    regular: Face<'static>,
    strong: Face<'static>,
}

impl Lettering {
    /// `None` if these are no fonts.
    pub fn new(regular: &'static [u8], strong: &'static [u8]) -> Option<Self> {
        let face = |font| Face::parse(font, 0).ok();
        Some(Self(Arc::new(Fonts { regular: face(regular)?, strong: face(strong)? })))
    }
}

/// Something with a name.
struct Name {
    text: String,
    style: Style,
    at: At,
    /// The smaller, the more important.
    rank: f32,
}

#[derive(Clone, Copy)]
struct Style {
    size: f32,
    strong: bool,
    color: u32,
    /// Between letters.
    space: f32,
    dot: bool,
}

enum At {
    /// In the middle of it.
    Spot(f32, f32),
    /// Along a line.
    Line(Vec<(f32, f32)>),
}

/// The names in this part of the map, on nothing.
pub fn labels(map: &Map, frame: &Frame, letters: &Lettering, colors: &Palette) -> Option<Picture> {
    let size = |length: f32| (length * frame.scale).round().max(1.) as u32;
    let mut pixmap = Pixmap::new(size(frame.width), size(frame.height))?;
    let mut tiles: Vec<Tile> = frame.tiles().into_iter().map(|tile| tile.above(Tile::CLOSEST)).collect();
    tiles.dedup();
    let mut seen = HashSet::new();
    let mut names = Vec::new();
    for tile in tiles.into_iter().filter(|tile| seen.insert(*tile)) {
        let Some(shapes) = map.shapes(tile) else { continue };
        let (corner, wide) = tile.on_map();
        let place = |(x, y): (f32, f32)| {
            let on_map = |corner: f64, at: f32| corner + f64::from(at / EXTENT) * wide;
            frame.place(World { x: on_map(corner.x, x), y: on_map(corner.y, y) })
        };
        for (name, look) in SORTS {
            let Some(layer) = shapes.layer(name) else { continue };
            for feature in &layer.features {
                look(layer, feature, frame.zoom as f32, colors, &place, &mut names);
            }
        }
    }
    names.sort_by(|a, b| a.rank.total_cmp(&b.rank).then_with(|| a.text.cmp(&b.text)));
    write(&mut pixmap, names, frame, letters, colors);
    Some(pixmap.into())
}

type Place<'a> = &'a dyn Fn((f32, f32)) -> (f32, f32);
type Look = fn(&Layer, &Feature, f32, &Palette, Place, &mut Vec<Name>);

const SORTS: [(&str, Look); 4] = [("places", places), ("water", water), ("roads", roads), ("pois", sights)];

fn first(feature: &Feature) -> Option<(f32, f32)> {
    feature.parts.first()?.first().copied()
}

fn places(layer: &Layer, feature: &Feature, z: f32, colors: &Palette, place: Place, names: &mut Vec<Name>) {
    let (Some(text), Some(spot)) = (layer.name(feature), first(feature)) else { return };
    // From 0 for a farm to about 15 for the largest cities.
    let people = layer.number(feature, "population_rank").unwrap_or(0.) as f32;
    let grown = |from: f32, to: f32| (from + (z - 4.) * (to - from) / 10.).clamp(from, to);
    let style = |size, strong, color, space| Style { size, strong, color, space, dot: false };
    let (style, rank) = match (layer.kind(feature), layer.detail(feature)) {
        ("country", _) if z < 7. => (style(grown(13., 19.), true, colors.district, 0.6), 0.),
        ("region", _) if (4.5..8.).contains(&z) => (style(12., false, colors.district, 0.8), 30.),
        ("locality", "city") if z < 14.5 => {
            let dot = z < 8.;
            (Style { dot, ..style(grown(12., 21.) + (people - 9.).max(0.) * 0.5, true, colors.place, 0.) }, 5. - people)
        }
        ("locality", "town") if (6.4..15.5).contains(&z) => {
            (Style { dot: z < 9., ..style(grown(10., 17.), true, colors.place, 0.) }, 15. - people)
        }
        ("locality", "village") if z > 9.5 => (style(grown(9., 15.), false, colors.place, 0.), 24. - people),
        ("locality", _) if z > 12.5 => (style(12., false, colors.district, 0.), 45. - people),
        ("macrohood", _) if z > 10.5 => (style(grown(8., 14.), true, colors.district, 0.4), 20.),
        ("neighbourhood", _) if z > 12.4 => (style(12.5, false, colors.district, 0.4), 28.),
        _ => return,
    };
    let (x, y) = place(spot);
    names.push(Name { text: text.into(), style, at: At::Spot(x, y), rank });
}

fn water(layer: &Layer, feature: &Feature, z: f32, colors: &Palette, place: Place, names: &mut Vec<Name>) {
    let Some(text) = layer.name(feature) else { return };
    let style = |size| Style { size, strong: false, color: colors.water_name, space: 0.5, dot: false };
    match feature.form {
        Form::Point => {
            let least = layer.number(feature, "min_zoom").unwrap_or(0.) as f32;
            if let Some(spot) = first(feature).filter(|_| z + 1. > least) {
                let (x, y) = place(spot);
                let size = if matches!(layer.kind(feature), "ocean" | "sea") { 14. } else { 12. };
                names.push(Name { text: text.into(), style: style(size), at: At::Spot(x, y), rank: 18. + least });
            }
        }
        Form::Line if z > 12.5 => along(text, style(12.), 40., feature, place, names),
        _ => {}
    }
}

fn roads(layer: &Layer, feature: &Feature, z: f32, colors: &Palette, place: Place, names: &mut Vec<Name>) {
    let Some(text) = layer.name(feature).filter(|_| feature.form == Form::Line) else { return };
    let (from, size, rank) = match (layer.kind(feature), layer.detail(feature)) {
        ("highway", _) => (12., 12., 50.),
        ("major_road", "trunk" | "primary") => (12., 12.5, 51.),
        ("major_road", _) => (12.8, 12., 53.),
        ("minor_road", "service") => return,
        ("minor_road" | "other", _) => (13.8, 11.5, 56.),
        ("path", "pedestrian") => (14.4, 11.5, 57.),
        _ => return,
    };
    if z > from {
        let size = size + (z - 14.).clamp(0., 3.) * 0.8;
        let style = Style { size, strong: false, color: colors.road_name, space: 0.2, dot: false };
        along(text, style, rank, feature, place, names);
    }
}

fn along(text: &str, style: Style, rank: f32, feature: &Feature, place: Place, names: &mut Vec<Name>) {
    for part in &feature.parts {
        let line: Vec<(f32, f32)> = part.iter().map(|point| place(*point)).collect();
        let length: f32 = line.windows(2).map(|pair| distance(pair[0], pair[1])).sum();
        // Longer ones are easier to write on, and streets often come in many short parts.
        names.push(Name { text: text.into(), style, at: At::Line(line), rank: rank - (length / 1000.).min(0.9) });
    }
}

/// What people meet at, and find their way by.
fn sights(layer: &Layer, feature: &Feature, z: f32, colors: &Palette, place: Place, names: &mut Vec<Name>) {
    let (Some(text), Some(spot)) = (layer.name(feature), first(feature)) else { return };
    let green = colors.green_name;
    let (from, color, rank) = match layer.kind(feature) {
        "national_park" | "protected_area" => (9., green, 42.),
        "aerodrome" => (10., colors.district, 41.),
        "park" | "forest" | "nature_reserve" | "garden" | "cemetery" => (13.4, green, 58.),
        "station" => (13., colors.place, 43.),
        "hospital" | "stadium" | "museum" | "university" | "zoo" => (14., colors.district, 59.),
        "school" | "mall" | "library" | "theatre" | "beach" | "attraction" => (14.8, colors.district, 60.),
        "supermarket" | "cinema" | "kindergarten" | "hotel" | "cafe" | "restaurant" => (16., colors.district, 62.),
        _ => return,
    };
    if z > from {
        let (x, y) = place(spot);
        let style = Style { size: 11.5, strong: false, color, space: 0., dot: true };
        names.push(Name { text: text.into(), style, at: At::Spot(x, y), rank });
    }
}

fn distance(a: (f32, f32), b: (f32, f32)) -> f32 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

/// The room that something takes: left, top, right and bottom.
type Room = [f32; 4];

fn touches(a: &Room, b: &Room) -> bool {
    a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}

/// Lines of names stay this far apart if they say the same.
const APART: f32 = 320.;

fn write(pixmap: &mut Pixmap, names: Vec<Name>, frame: &Frame, letters: &Lettering, colors: &Palette) {
    let mut taken: Vec<Room> = Vec::new();
    let mut said: HashMap<String, Vec<(f32, f32)>> = HashMap::new();
    let mut glyphs: HashMap<(bool, GlyphId), Option<Path>> = HashMap::new();
    let whole = Transform::from_scale(frame.scale, frame.scale);
    for name in names {
        let face = if name.style.strong { &letters.0.strong } else { &letters.0.regular };
        let written = match &name.at {
            At::Spot(x, y) => straight(&name, face, *x, *y),
            At::Line(line) => curved(&name, face, line),
        };
        let Some(Written { letters: placed, room, middle }) = written else { continue };
        let is_inside = middle.0 > -100. && middle.1 > -100.;
        let is_inside = is_inside && middle.0 < frame.width + 100. && middle.1 < frame.height + 100.;
        let apart = if matches!(name.at, At::Line(_)) { APART } else { 60. };
        let said = said.entry(name.text.clone()).or_default();
        if !is_inside
            || said.iter().any(|other| distance(*other, middle) < apart)
            || room.iter().any(|room| taken.iter().any(|other| touches(room, other)))
        {
            continue;
        }
        said.push(middle);
        taken.extend(room);
        let mut path = PathBuilder::new();
        for (glyph, place) in placed {
            let shape = glyphs.entry((name.style.strong, glyph)).or_insert_with(|| outline(face, glyph));
            if let Some(shape) = shape.clone().and_then(|shape| shape.transform(place)) {
                path.push_path(&shape);
            }
        }
        let Some(path) = path.finish() else { continue };
        let halo = Stroke { width: 3., line_cap: LineCap::Round, line_join: LineJoin::Round, ..Stroke::default() };
        if let (At::Spot(x, y), true) = (&name.at, name.style.dot)
            && let (Some(outer), Some(inner)) =
                (PathBuilder::from_circle(*x, *y, 3.6), PathBuilder::from_circle(*x, *y, 2.3))
        {
            pixmap.fill_path(&outer, &paint(colors.halo), FillRule::Winding, whole, None);
            pixmap.fill_path(&inner, &paint(name.style.color), FillRule::Winding, whole, None);
        }
        let mut around = paint(colors.halo);
        around.set_color(crate::draw::color(colors.halo).with_alpha(0.86));
        pixmap.stroke_path(&path, &around, &halo, whole, None);
        pixmap.fill_path(&path, &paint(name.style.color), FillRule::Winding, whole, None);
    }
}

trait WithAlpha {
    fn with_alpha(self, alpha: f32) -> Self;
}

impl WithAlpha for tiny_skia::Color {
    fn with_alpha(mut self, alpha: f32) -> Self {
        self.set_alpha(alpha);
        self
    }
}

struct Written {
    letters: Vec<(GlyphId, Transform)>,
    room: Vec<Room>,
    middle: (f32, f32),
}

/// The letters of a text and how far each one moves on. `None` if the font does not have all of them.
fn spell(text: &str, style: &Style, face: &Face) -> Option<Vec<(GlyphId, f32)>> {
    let scale = style.size / f32::from(face.units_per_em());
    text.chars()
        .map(|letter| {
            let glyph = face.glyph_index(letter)?;
            Some((glyph, f32::from(face.glyph_hor_advance(glyph)?) * scale + style.space))
        })
        .collect()
}

/// Around the middle, in several lines if it is long. Next to a dot if there is one.
fn straight(name: &Name, face: &Face, x: f32, y: f32) -> Option<Written> {
    let style = &name.style;
    let scale = style.size / f32::from(face.units_per_em());
    let mut lines: Vec<(Vec<(GlyphId, f32)>, f32)> = Vec::new();
    let space = spell(" ", style, face)?;
    for word in name.text.split_whitespace() {
        let word = spell(word, style, face)?;
        let wide: f32 = word.iter().map(|(_, on)| on).sum();
        match lines.last_mut() {
            Some((line, length)) if *length + wide < style.size * 9. => {
                line.extend(&space);
                line.extend(word);
                *length += space[0].1 + wide;
            }
            _ => lines.push((word, wide)),
        }
    }
    let height = style.size * 1.15;
    let wide = lines.iter().map(|(_, wide)| *wide).fold(0., f32::max);
    let tall = height * lines.len() as f32;
    // Below the dot, so that both are easy to see.
    let top = if style.dot { y + 5. } else { y - tall / 2. };
    let mut letters = Vec::new();
    for (row, (line, wide)) in lines.iter().enumerate() {
        let base = top + height * row as f32 + style.size * 0.92;
        let mut at = x - wide / 2.;
        for (glyph, on) in line {
            letters.push((*glyph, Transform::from_row(scale, 0., 0., -scale, at, base)));
            at += on;
        }
    }
    let gap = 5.;
    let above = if style.dot { y - 5. } else { top - gap };
    let room = vec![[x - wide / 2. - gap, above, x + wide / 2. + gap, top + tall + gap]];
    Some(Written { letters, room, middle: (x, y) })
}

/// Along the middle of a line, turned so that nobody has to read upside down.
fn curved(name: &Name, face: &Face, line: &[(f32, f32)]) -> Option<Written> {
    let style = &name.style;
    let word = spell(&name.text, style, face)?;
    let wide: f32 = word.iter().map(|(_, on)| on).sum();
    let length: f32 = line.windows(2).map(|pair| distance(pair[0], pair[1])).sum();
    if length < wide * 1.08 {
        return None;
    }
    let start = (length - wide) / 2.;
    let (from, _) = walk(line, start)?;
    let (to, _) = walk(line, start + wide)?;
    let is_backwards = to.0 < from.0;
    let line: Vec<(f32, f32)> = if is_backwards { line.iter().rev().copied().collect() } else { line.to_vec() };
    let scale = style.size / f32::from(face.units_per_em());
    let (mut letters, mut room) = (Vec::new(), Vec::new());
    let mut at = start;
    let mut before: Option<f32> = None;
    for (glyph, on) in &word {
        let ((x, y), _) = walk(&line, at + on / 2.)?;
        // Over the width of a few letters, so that they do not dance at every little bend.
        let (behind, _) = walk(&line, (at - style.size * 0.4).max(0.))?;
        let (ahead, _) = walk(&line, (at + on + style.size * 0.4).min(length))?;
        let angle = (ahead.1 - behind.1).atan2(ahead.0 - behind.0);
        // Around a sharp corner it could not be read.
        if before.is_some_and(|before| (angle - before).abs() > 0.45) {
            return None;
        }
        before = Some(angle);
        let (sin, cos) = angle.sin_cos();
        // To the left by half a letter, and down by a third of the height, so that the line runs through the middle.
        let (left, down) = (-on / 2., style.size * 0.34);
        let corner = (x + left * cos - down * sin, y + left * sin + down * cos);
        letters.push((
            *glyph,
            Transform::from_row(scale * cos, scale * sin, scale * sin, -scale * cos, corner.0, corner.1),
        ));
        let half = style.size * 0.6;
        room.push([x - half, y - half, x + half, y + half]);
        at += on;
    }
    let (middle, _) = walk(&line, length / 2.)?;
    Some(Written { letters, room, middle })
}

/// Where one is after going this far along a line.
fn walk(line: &[(f32, f32)], mut far: f32) -> Option<((f32, f32), usize)> {
    for (index, pair) in line.windows(2).enumerate() {
        let length = distance(pair[0], pair[1]);
        if far <= length && length > 0. {
            let part = far / length;
            let between = |a: f32, b: f32| a + (b - a) * part;
            return Some(((between(pair[0].0, pair[1].0), between(pair[0].1, pair[1].1)), index));
        }
        far -= length;
    }
    // Rounding can lead a hair beyond the end.
    (far < 0.5).then(|| Some((*line.last()?, line.len() - 1)))?
}

fn outline(face: &Face, glyph: GlyphId) -> Option<Path> {
    struct Pen(PathBuilder);
    impl OutlineBuilder for Pen {
        fn move_to(&mut self, x: f32, y: f32) {
            self.0.move_to(x, y);
        }
        fn line_to(&mut self, x: f32, y: f32) {
            self.0.line_to(x, y);
        }
        fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
            self.0.quad_to(x1, y1, x, y);
        }
        fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
            self.0.cubic_to(x1, y1, x2, y2, x, y);
        }
        fn close(&mut self) {
            self.0.close();
        }
    }
    let mut pen = Pen(PathBuilder::new());
    face.outline_glyph(glyph, &mut pen)?;
    pen.0.finish()
}
