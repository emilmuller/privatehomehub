//! Puts names and icons on the map. All of a window at once, so that none is cut off where two tiles meet, and the
//! important ones get their place first.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use resvg::usvg;
use tiny_skia::{
    FillRule, FilterQuality, LineCap, LineJoin, Path, PathBuilder, Pixmap, PixmapPaint, Stroke, Transform,
};
use ttf_parser::{Face, GlyphId, OutlineBuilder};

use crate::{
    Exact, Map, Palette, Picture, Sight, Spot, Tile, Town, World,
    draw::{color, paint},
    lines::{Line, Point, distance, length},
    names::{NUMBERS, Names},
    read::EXTENT,
    sights::Sort,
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

/// Something that is written on the map.
pub(crate) struct Name {
    pub text: String,
    pub style: Style,
    pub at: At,
    /// The smaller, the more important.
    pub rank: f32,
}

#[derive(Clone, Copy)]
pub(crate) struct Style {
    pub size: f32,
    pub strong: bool,
    pub color: u32,
    /// Between letters.
    pub space: f32,
    pub dot: bool,
}

impl Style {
    pub fn new(size: f32, color: u32) -> Self {
        Self { size, strong: false, color, space: 0., dot: false }
    }
}

pub(crate) enum At {
    /// In the middle of it.
    Spot(f32, f32),
    /// Along a line, again and again if it is long.
    Line(Line),
    /// In a little box on a road.
    Shield(Line),
    /// Next to its icon.
    Sight {
        x: f32,
        y: f32,
        sort: Sort,
        spot: World,
    },
    Number(f32, f32),
    /// Only an arrow, and where it points.
    Arrow(f32, f32, f32),
}

/// The names and icons in a part of the map, on nothing.
pub struct Labels {
    pub picture: Picture,
    /// Everything with an icon, for whoever clicks on it.
    pub sights: Vec<Sight>,
}

/// `taken` is where something else will lie on them, so nothing is written there.
pub fn labels(map: &Map, frame: &Frame, letters: &Lettering, colors: &Palette, taken: &[Room]) -> Option<Labels> {
    let size = |length: f32| (length * frame.scale).round().max(1.) as u32;
    let pixmap = Pixmap::new(size(frame.width), size(frame.height))?;
    let mut seen = HashSet::new();
    let mut names = Names::new(frame.zoom as f32, colors);
    let mut squares = HashMap::new();
    if names.z > NUMBERS {
        for tile in frame.tiles() {
            squares.entry(tile.above(Town::LEVEL)).or_insert_with(|| map.town(tile));
        }
        // Not every country has given its addresses away.
        squares.retain(|_, town| town.as_ref().is_some_and(|town| !town.houses.is_empty()));
    }
    let (first, last) = (frame.spot(0., 0.).spot(), frame.spot(frame.width, frame.height).spot());
    let (first, last) = (Exact::from(first), Exact::from(last));
    let on_frame = |at: Exact| {
        let is_in = (last.0..first.0).contains(&at.0) && (first.1..last.1).contains(&at.1);
        is_in.then(|| frame.place(Spot::from(at).on_map()))
    };
    squares.values().flatten().for_each(|town| names.houses(town, &on_frame));
    for tile in frame.tiles().into_iter().filter_map(|tile| map.best(tile)).filter(|tile| seen.insert(*tile)) {
        let Some(shapes) = map.shapes(tile) else { continue };
        let (corner, wide) = tile.on_map();
        let on_map = |(x, y): Point| {
            let on_map = |corner: f64, at: f32| corner + f64::from(at / EXTENT) * wide;
            World { x: on_map(corner.x, x), y: on_map(corner.y, y) }
        };
        let has_numbers = squares.contains_key(&tile.above(Town::LEVEL));
        names.read(&shapes, has_numbers, &|at| frame.place(on_map(at)), &on_map);
    }
    let mut writer = Writer {
        pixmap,
        frame,
        letters,
        colors,
        taken: Taken::default(),
        said: HashMap::new(),
        glyphs: HashMap::new(),
        icons: HashMap::new(),
        sights: Vec::new(),
    };
    writer.taken.add(taken);
    names.finish().into_iter().for_each(|name| writer.put(name));
    Some(Labels { picture: writer.pixmap.into(), sights: writer.sights })
}

/// The room that something takes: left, top, right and bottom.
pub type Room = [f32; 4];

/// Where there is something already.
#[derive(Default)]
struct Taken(HashMap<(i32, i32), Vec<Room>>);

impl Taken {
    fn fields(room: &Room) -> impl Iterator<Item = (i32, i32)> + use<> {
        let field = |at: f32| (at / 64.).floor() as i32;
        let (left, top, right, bottom) = (field(room[0]), field(room[1]), field(room[2]), field(room[3]));
        (left..=right).flat_map(move |x| (top..=bottom).map(move |y| (x, y)))
    }

    fn is_free(&self, rooms: &[Room]) -> bool {
        let touches = |a: &Room, b: &Room| a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3];
        rooms.iter().all(|room| {
            let mut near = Self::fields(room).filter_map(|field| self.0.get(&field)).flatten();
            !near.any(|other| touches(room, other))
        })
    }

    fn add(&mut self, rooms: &[Room]) {
        for room in rooms {
            Self::fields(room).for_each(|field| self.0.entry(field).or_default().push(*room));
        }
    }
}

/// The same name stands again on a street after this.
const APART: f32 = 340.;
/// Across the round thing behind an icon.
const DISC: f32 = 21.;
const SMALL_DISC: f32 = 15.;

struct Writer<'a> {
    pixmap: Pixmap,
    frame: &'a Frame,
    letters: &'a Lettering,
    colors: &'a Palette,
    taken: Taken,
    said: HashMap<String, Vec<Point>>,
    glyphs: HashMap<(bool, GlyphId), Option<Path>>,
    icons: HashMap<(&'static str, u32), Option<Pixmap>>,
    sights: Vec<Sight>,
}

impl Writer<'_> {
    fn put(&mut self, name: Name) {
        match &name.at {
            At::Spot(x, y) => {
                if self.is_near(&name.text, (*x, *y), 60.) {
                    return;
                }
                let side = if name.style.dot { Side::Below(5.) } else { Side::Middle };
                if let Some(written) = self.straight(&name.text, &name.style, (*x, *y), side)
                    && self.is_visible(written.middle)
                    && self.taken.is_free(&written.room)
                {
                    if name.style.dot {
                        self.disc((*x, *y), 3.6, self.colors.halo);
                        self.disc((*x, *y), 2.3, name.style.color);
                    }
                    self.write(written, &name);
                }
            }
            At::Line(line) => self.along(&name, line),
            At::Shield(line) => self.shield(&name, line),
            At::Number(x, y) => {
                if let Some(written) = self.straight(&name.text, &name.style, (*x, *y), Side::Middle)
                    && self.is_visible(written.middle)
                    && self.taken.is_free(&written.room)
                {
                    self.write(written, &name);
                }
            }
            At::Sight { x, y, sort, spot } => self.sight(&name, (*x, *y), *sort, *spot),
            At::Arrow(x, y, angle) => self.arrow((*x, *y), *angle, name.style),
        }
    }

    fn is_visible(&self, (x, y): Point) -> bool {
        x > -100. && y > -100. && x < self.frame.width + 100. && y < self.frame.height + 100.
    }

    /// Whether the same is written this close already.
    fn is_near(&self, text: &str, at: Point, apart: f32) -> bool {
        self.said.get(text).is_some_and(|said| said.iter().any(|other| distance(*other, at) < apart))
    }

    fn along(&mut self, name: &Name, line: &Line) {
        let Some(word) = self.spell(&name.text, &name.style) else { return };
        let wide: f32 = word.iter().map(|(_, on)| on).sum();
        let long = length(line);
        if long < wide * 1.04 {
            return;
        }
        let scale = name.style.size / f32::from(self.letters.face(&name.style).units_per_em());
        let count = (long / (wide + APART)).floor().max(1.);
        let part = long / count;
        for step in 0..count as usize {
            // Where there is a corner or another name, it may fit a little further on.
            for aside in [0., -0.18, 0.18, -0.34, 0.34] {
                let start = part * (step as f32 + 0.5 + aside) - wide / 2.;
                if start < 0. || start + wide > long {
                    continue;
                }
                let Some(written) = curved(&word, name.style.size, scale, line, (start, wide, long)) else { continue };
                if self.is_visible(written.middle)
                    && !self.is_near(&name.text, written.middle, APART * 0.7)
                    && self.taken.is_free(&written.room)
                {
                    self.write(written, name);
                    break;
                }
            }
        }
    }

    /// The number of a road, in a box.
    fn shield(&mut self, name: &Name, line: &Line) {
        let long = length(line);
        let count = (long / 420.).floor().max(1.);
        for step in 0..count as usize {
            let Some((middle, _)) = walk(line, long * (step as f32 + 0.5) / count) else { continue };
            if !self.is_visible(middle) || self.is_near(&name.text, middle, 380.) {
                continue;
            }
            // The roads of Europe are green on every sign, whatever the country.
            let is_european = name.text.strip_prefix('E').is_some_and(|rest| {
                let rest = rest.trim();
                !rest.is_empty() && rest.chars().all(|digit| digit.is_ascii_digit())
            });
            let (fill, ink) = match is_european {
                true => (self.colors.shield_europe, 0xffffff),
                false => (self.colors.shield, self.colors.shield_name),
            };
            let style = Style { color: ink, ..name.style };
            let Some(written) = self.straight(&name.text, &style, middle, Side::Middle) else { return };
            let [left, top, right, bottom] = written.room[0];
            if !self.taken.is_free(&written.room) {
                continue;
            }
            let scale = Transform::from_scale(self.frame.scale, self.frame.scale);
            for (grow, color) in [(1., self.colors.shield_edge), (0., fill)] {
                let corner = [left - grow, top + 2. - grow, right + grow, bottom - 2. + grow];
                if let Some(path) = rounded(corner, 3.5 + grow) {
                    self.pixmap.fill_path(&path, &paint(color), FillRule::Winding, scale, None);
                }
            }
            self.said.entry(name.text.clone()).or_default().push(middle);
            self.taken.add(&written.room);
            self.letters(&written, &style, false);
        }
    }

    fn sight(&mut self, name: &Name, (x, y): Point, sort: Sort, spot: World) {
        if !self.is_visible((x, y)) || (!name.text.is_empty() && self.is_near(&name.text, (x, y), 70.)) {
            return;
        }
        let wide = if sort.is_small { SMALL_DISC } else { DISC };
        let half = wide / 2.;
        let disc = [x - half - 1., y - half - 1., x + half + 1., y + half + 1.];
        if !self.taken.is_free(&[disc]) {
            return;
        }
        // Without room for its name on any side, the icon alone still says something.
        let sides = [Side::Right(half + 2.5), Side::Left(half + 2.5), Side::Below(half + 1.)];
        let written = sides.into_iter().filter(|_| !name.text.is_empty()).find_map(|side| {
            let written = self.straight(&name.text, &name.style, (x, y), side)?;
            self.taken.is_free(&written.room).then_some(written)
        });
        self.taken.add(&[disc]);
        let mut room = vec![disc];
        self.disc((x, y), half + 1.2, self.colors.halo);
        self.disc((x, y), half, self.colors.disc(sort.group));
        self.icon(sort.icon, (x, y), wide * 0.64);
        if let Some(written) = written {
            room.extend(&written.room);
            self.write(written, name);
        }
        let (name, kind) = (name.text.clone(), sort.label);
        self.sights.push(Sight { name, kind, icon: sort.icon, group: sort.group, at: spot, room });
    }

    fn disc(&mut self, (x, y): Point, radius: f32, color: u32) {
        let scale = Transform::from_scale(self.frame.scale, self.frame.scale);
        if let Some(path) = PathBuilder::from_circle(x, y, radius) {
            self.pixmap.fill_path(&path, &paint(color), FillRule::Winding, scale, None);
        }
    }

    /// One of our icons, in the color of paper.
    fn icon(&mut self, icon: &'static str, (x, y): Point, wide: f32) {
        let pixels = (wide * self.frame.scale).round().max(1.) as u32;
        let ink = self.colors.icon;
        let picture = self.icons.entry((icon, pixels)).or_insert_with(|| {
            let svg = hub_icons::svg(icon, pixels, hub_icons::Layer::Shape)?;
            let tree = usvg::Tree::from_str(&svg.replace("#000", &format!("#{ink:06x}")), &Default::default()).ok()?;
            let mut picture = Pixmap::new(pixels, pixels)?;
            resvg::render(&tree, Transform::identity(), &mut picture.as_mut());
            Some(picture)
        });
        if let Some(picture) = picture {
            // On whole pixels, because it was drawn for them.
            let corner = |at: f32| (at * self.frame.scale - pixels as f32 / 2.).round() as i32;
            let quality = PixmapPaint { quality: FilterQuality::Nearest, ..PixmapPaint::default() };
            self.pixmap.draw_pixmap(corner(x), corner(y), picture.as_ref(), &quality, Transform::identity(), None);
        }
    }

    fn arrow(&mut self, (x, y): Point, angle: f32, style: Style) {
        let room = [[x - 8., y - 8., x + 8., y + 8.]];
        if !self.is_visible((x, y)) || !self.taken.is_free(&room) {
            return;
        }
        self.taken.add(&room);
        let mut path = PathBuilder::new();
        path.move_to(-6., 0.);
        path.line_to(5.5, 0.);
        path.move_to(2., -3.);
        path.line_to(5.5, 0.);
        path.line_to(2., 3.);
        let place = Transform::from_rotate(angle.to_degrees()).post_translate(x, y);
        let place = place.post_scale(self.frame.scale, self.frame.scale);
        let stroke = Stroke { width: 1.4, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Stroke::default() };
        if let Some(path) = path.finish() {
            self.pixmap.stroke_path(&path, &paint(style.color), &stroke, place, None);
        }
    }

    /// Takes the room for a text and writes it.
    fn write(&mut self, written: Written, name: &Name) {
        self.taken.add(&written.room);
        self.said.entry(name.text.clone()).or_default().push(written.middle);
        self.letters(&written, &name.style, true);
    }

    fn letters(&mut self, written: &Written, style: &Style, has_halo: bool) {
        let face = self.letters.face(style);
        let mut path = PathBuilder::new();
        for (glyph, place) in &written.letters {
            let shape = self.glyphs.entry((style.strong, *glyph)).or_insert_with(|| outline(face, *glyph));
            if let Some(shape) = shape.clone().and_then(|shape| shape.transform(*place)) {
                path.push_path(&shape);
            }
        }
        let Some(path) = path.finish() else { return };
        let scale = Transform::from_scale(self.frame.scale, self.frame.scale);
        if has_halo {
            let halo = Stroke { width: 3., line_cap: LineCap::Round, line_join: LineJoin::Round, ..Stroke::default() };
            let mut around = paint(self.colors.halo);
            let mut light = color(self.colors.halo);
            light.set_alpha(0.86);
            around.set_color(light);
            self.pixmap.stroke_path(&path, &around, &halo, scale, None);
        }
        self.pixmap.fill_path(&path, &paint(style.color), FillRule::Winding, scale, None);
    }

    /// The letters of a text and how far each one moves on. `None` if the font does not have all of them.
    fn spell(&self, text: &str, style: &Style) -> Option<Vec<(GlyphId, f32)>> {
        let face = self.letters.face(style);
        let scale = style.size / f32::from(face.units_per_em());
        text.chars()
            .map(|letter| {
                let glyph = face.glyph_index(letter)?;
                Some((glyph, f32::from(face.glyph_hor_advance(glyph)?) * scale + style.space))
            })
            .collect()
    }

    /// Level, in several lines if it is long.
    fn straight(&self, text: &str, style: &Style, (x, y): Point, side: Side) -> Option<Written> {
        let face = self.letters.face(style);
        let scale = style.size / f32::from(face.units_per_em());
        let mut lines: Vec<(Vec<(GlyphId, f32)>, f32)> = Vec::new();
        let space = self.spell(" ", style)?;
        for word in text.split_whitespace() {
            let word = self.spell(word, style)?;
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
        let top = if let Side::Below(away) = side { y + away } else { y - tall / 2. };
        let left = match side {
            Side::Right(away) => x + away,
            Side::Left(away) => x - away - wide,
            _ => x - wide / 2.,
        };
        let mut letters = Vec::new();
        for (row, (line, length)) in lines.iter().enumerate() {
            let base = top + height * row as f32 + style.size * 0.92;
            let mut at = match side {
                Side::Right(_) => left,
                Side::Left(_) => left + wide - length,
                _ => left + (wide - length) / 2.,
            };
            for (glyph, on) in line {
                letters.push((*glyph, Transform::from_row(scale, 0., 0., -scale, at, base)));
                at += on;
            }
        }
        let gap = if matches!(side, Side::Middle) { 4. } else { 1. };
        let above = if style.dot { y - 5. } else { top - gap };
        let room = vec![[left - gap, above, left + wide + gap, top + tall + gap]];
        Some(Written { letters, room, middle: (x, y) })
    }
}

impl Lettering {
    fn face(&self, style: &Style) -> &Face<'static> {
        if style.strong { &self.0.strong } else { &self.0.regular }
    }
}

fn rounded([left, top, right, bottom]: Room, radius: f32) -> Option<Path> {
    let mut path = PathBuilder::new();
    path.move_to(left + radius, top);
    path.line_to(right - radius, top);
    path.quad_to(right, top, right, top + radius);
    path.line_to(right, bottom - radius);
    path.quad_to(right, bottom, right - radius, bottom);
    path.line_to(left + radius, bottom);
    path.quad_to(left, bottom, left, bottom - radius);
    path.line_to(left, top + radius);
    path.quad_to(left, top, left + radius, top);
    path.close();
    path.finish()
}

struct Written {
    letters: Vec<(GlyphId, Transform)>,
    room: Vec<Room>,
    middle: Point,
}

/// Where a text stands, seen from its place, and how far from it.
#[derive(Clone, Copy)]
enum Side {
    Middle,
    Below(f32),
    Right(f32),
    Left(f32),
}

/// Along a line that is `long`, from `start` on and as `wide` as the word, turned so that nobody has to read upside down.
fn curved(
    word: &[(GlyphId, f32)],
    size: f32,
    scale: f32,
    line: &[Point],
    (start, wide, long): (f32, f32, f32),
) -> Option<Written> {
    let (from, _) = walk(line, start)?;
    let (to, _) = walk(line, start + wide)?;
    let is_backwards = to.0 < from.0;
    let turned: Line;
    let (line, start) = if is_backwards {
        turned = line.iter().rev().copied().collect();
        (turned.as_slice(), (long - start - wide).max(0.))
    } else {
        (line, start)
    };
    let (mut letters, mut room) = (Vec::new(), Vec::new());
    let mut at = start;
    let mut before: Option<f32> = None;
    for (glyph, on) in word {
        let ((x, y), _) = walk(line, at + on / 2.)?;
        // Over the width of a few letters, so that they do not dance at every little bend.
        let (behind, _) = walk(line, (at - size * 0.6).max(0.))?;
        let (ahead, _) = walk(line, (at + on + size * 0.6).min(long))?;
        let angle = (ahead.1 - behind.1).atan2(ahead.0 - behind.0);
        // Around a sharp corner it could not be read.
        if before.is_some_and(|before| (angle - before).abs() > 0.45) {
            return None;
        }
        before = Some(angle);
        let (sin, cos) = angle.sin_cos();
        // To the left by half a letter, and down by a third of the height, so that the line runs through the middle.
        let (left, down) = (-on / 2., size * 0.34);
        let corner = (x + left * cos - down * sin, y + left * sin + down * cos);
        letters.push((
            *glyph,
            Transform::from_row(scale * cos, scale * sin, scale * sin, -scale * cos, corner.0, corner.1),
        ));
        let half = size * 0.55;
        room.push([x - half, y - half, x + half, y + half]);
        at += on;
    }
    let (middle, _) = walk(line, start + wide / 2.)?;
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
