//! The pictures and drawings on a page.
//!
//! A PDF has no figures, only strokes, areas, pictures and letters at some place. Programs cut photos into stripes, and
//! draw a chart as thousands of lines. So this looks at what lies together on the page, as people do.

use std::collections::HashMap;

use hayro::{
    hayro_interpret::{
        BlendMode, CacheKey, ClipPath, Device, DrawMode, DrawProps, Image, ImageData, ImageDrawProps, Paint, SoftMask,
        font::GlyphRun,
        kurbo::{Affine, BezPath, PathEl, Point, Rect, Shape as _},
    },
    hayro_syntax::object::{Array, Dict, Object, ObjectIdentifier, Stream},
};
use image::{DynamicImage, GrayImage, RgbImage, imageops};

use super::{
    Page,
    letters::{Letter, Letters, Line, lines, lines_in_columns, text},
    marks::Marks,
};
use crate::enclosed::{Found, Take, is_paper, packed};

/// All lengths are in 72nds of an inch, as in the PDF. A picture that is shown smaller than this is an ornament.
const SHORT: f64 = 24.;
const LONG: f64 = 48.;
/// The same for a drawing, which may also be a line under a heading or a box around a text.
const SHORT_DRAWING: f64 = 40.;
const LONG_DRAWING: f64 = 60.;
/// What lies closer together than about this belongs together.
const CELL: f64 = 6.;
/// Curves and slanted lines that make a drawing. Tables, boxes and lines under words have few.
const BENDS: usize = 16;
/// Pages that are larger are drawings of houses, or a trap.
const MOST_SHAPES: usize = 300_000;
/// Pixels for a 72nd of an inch in a picture of a drawing.
const FINE: f64 = 3.;
const LONGEST_SIDE: f64 = 2400.;

/// What was kept already, by the picture in the PDF and how it is turned.
pub type Known = HashMap<(u128, Turn), Option<usize>>;

impl<'a> Page<'a, '_> {
    /// Takes everything out that is worth looking at on its own.
    pub fn take_figures(&self, number: u32, marks: &Marks, known: &mut Known, taker: &mut impl Take) {
        let area = self.area();
        let mut seen = Seen::on(area);
        self.show(&mut seen);
        let lines = lines_in_columns(seen.letters.letters.clone());
        let mut figures = seen.figures(&lines);
        // From the top down, as people read.
        figures.sort_by(|a, b| a.area.y0.total_cmp(&b.area.y0).then(a.area.x0.total_cmp(&b.area.x0)));
        // Those that are one whole picture are taken as they are. The PDF is read once more for them, because it only
        // shows its pictures while it is read.
        let whole: HashMap<usize, Turn> = figures.iter().filter_map(|figure| figure.whole).collect();
        let is_new = |nr: &usize| !known.contains_key(&(seen.rasters[*nr].key, seen.rasters[*nr].turn));
        let mut found = Pictures { wanted: whole, next: 0, found: HashMap::new() };
        found.wanted.retain(|nr, _| is_new(nr));
        if !found.wanted.is_empty() {
            self.show(&mut found);
        }
        // A page with hardly a letter on it that shows a large picture is a scan, or a photo in a book of photos.
        let is_bare = seen.letters.is_bare();
        for figure in figures {
            let about = seen.about(&figure, &lines, marks, self.page.raw().obj_id());
            let mut key = None;
            let (picture, words) = if let Some((nr, turn)) = figure.whole {
                let raster = &seen.rasters[nr];
                if let Some(before) = known.get(&(raster.key, turn)) {
                    if let Some(before) = before {
                        taker.again(*before, Some(number));
                    }
                    continue;
                }
                key = Some((raster.key, turn));
                (found.found.remove(&nr), None)
            } else {
                let longest = figure.area.width().max(figure.area.height()).max(1.);
                let scale = FINE.max(figure.fine).min(LONGEST_SIDE / longest);
                // Letters in photos are part of the photo, and not in the PDF.
                let words = figure.is_drawn.then(|| text(&lines_of(&seen.letters.letters, figure.area)));
                (self.picture_of(figure.area, scale).map(Content::Picture), words)
            };
            let covers = figure.area.area() > if is_bare { 0.4 } else { 0.8 } * area.area();
            let packed = picture.and_then(|picture| match picture {
                Content::Saved(jpeg, size) if !covers => Some((jpeg, "image/jpeg", size)),
                Content::Saved(jpeg, size) => {
                    let is_paper = hub_media::open(&jpeg).is_ok_and(|picture| is_paper(&picture));
                    (!is_paper).then_some((jpeg, "image/jpeg", size))
                }
                Content::Picture(picture) if covers && !figure.is_drawn && is_paper(&picture) => None,
                Content::Picture(picture) => packed(&picture),
            });
            let taken = packed.and_then(|(content, mime, size)| {
                let found =
                    Found { mime: mime.into(), page: Some(number), about, words, size: Some(size), ..Found::default() };
                taker.take(content, found)
            });
            if let Some(key) = key {
                known.insert(key, taken);
            }
            if taker.is_full() {
                return;
            }
        }
    }
}

fn lines_of(letters: &[Letter], area: Rect) -> Vec<Line> {
    lines(letters.iter().filter(|letter| area.contains(letter.start)).cloned().collect())
}

/// How a picture is turned on the page: by quarters, clockwise, after it was mirrored from left to right.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Turn {
    quarters: u8,
    mirrored: bool,
}

impl Turn {
    fn of(place: Affine) -> Self {
        let [a, b, c, d, ..] = place.as_coeffs();
        let mirrored = a * d - b * c < 0.;
        // Where its upper edge goes.
        let (x, y) = if mirrored { (-a, -b) } else { (a, b) };
        let quarters = match (x.abs() >= y.abs(), x > 0., y > 0.) {
            (true, true, _) => 0,
            (false, _, true) => 1,
            (true, false, _) => 2,
            (false, _, false) => 3,
        };
        Self { quarters, mirrored }
    }

    fn apply(self, mut picture: DynamicImage) -> DynamicImage {
        if self.mirrored {
            picture = picture.fliph();
        }
        match self.quarters {
            1 => picture.rotate90(),
            2 => picture.rotate180(),
            3 => picture.rotate270(),
            _ => picture,
        }
    }
}

/// A picture on the page.
struct Raster {
    /// The part of it that is seen.
    area: Rect,
    is_cropped: bool,
    /// Not only a shape that is filled with a colour.
    is_picture: bool,
    turn: Turn,
    key: u128,
    /// Pixels for a 72nd of an inch.
    fine: f64,
    mark: Option<i32>,
}

/// Something that is drawn on the page.
struct Shape {
    area: Rect,
    bends: usize,
    /// It is filled with a colour, and has the form of a bar.
    is_bar: bool,
    /// Which places on the page it touches.
    cells: Vec<u32>,
}

struct Figure {
    area: Rect,
    /// It is this picture and nothing else, and turned like this.
    whole: Option<(usize, Turn)>,
    is_drawn: bool,
    fine: f64,
    mark: Option<i32>,
}

/// Everything on a page.
struct Seen {
    page: Rect,
    clips: Vec<Rect>,
    marks: Vec<Option<i32>>,
    letters: Letters,
    rasters: Vec<Raster>,
    shapes: Vec<Shape>,
}

impl Seen {
    fn on(page: Rect) -> Self {
        Self {
            page,
            clips: Vec::new(),
            marks: Vec::new(),
            letters: Letters::on(page),
            rasters: Vec::new(),
            shapes: Vec::new(),
        }
    }

    fn clip(&self) -> Rect {
        self.clips.last().copied().unwrap_or(self.page)
    }

    fn columns(&self) -> u32 {
        (self.page.width() / CELL) as u32 + 1
    }

    fn figures(&self, lines: &[Line]) -> Vec<Figure> {
        let mut figures = self.pictures();
        for drawing in self.drawings(lines) {
            // A picture on which somebody drew something is one figure, with the drawing.
            figures.retain(|figure| {
                let both = figure.area.intersect(drawing.area).area();
                both < 0.7 * figure.area.area().max(drawing.area.area())
            });
            figures.push(drawing);
        }
        figures
    }

    /// Pictures that are large enough. Those that were cut into pieces are whole again.
    fn pictures(&self) -> Vec<Figure> {
        let all: Vec<usize> = (0..self.rasters.len()).filter(|&nr| self.rasters[nr].area.area() > 0.).collect();
        let mut groups = Groups::new(self.rasters.len());
        for (n, &a) in all.iter().enumerate() {
            for &b in &all[n + 1..] {
                if belong(self.rasters[a].area, self.rasters[b].area) {
                    groups.join(a, b);
                }
            }
        }
        let mut found: HashMap<usize, Vec<usize>> = HashMap::new();
        for nr in all {
            found.entry(groups.of(nr)).or_default().push(nr);
        }
        let figures = found.into_values().map(|group| {
            let rasters = || group.iter().map(|&nr| &self.rasters[nr]);
            let area = rasters().map(|raster| raster.area).reduce(|a, b| a.union(b)).unwrap_or_default();
            let only = Some(group[0]).filter(|_| group.len() == 1).filter(|&nr| {
                let raster = &self.rasters[nr];
                raster.is_picture && !raster.is_cropped
            });
            Figure {
                area,
                whole: only.map(|nr| (nr, self.rasters[nr].turn)),
                is_drawn: false,
                fine: rasters().map(|raster| raster.fine).fold(0., f64::max),
                mark: rasters().find_map(|raster| raster.mark),
            }
        });
        let is_large = |figure: &Figure| {
            let (width, height) = (figure.area.width(), figure.area.height());
            width.min(height) >= SHORT && width.max(height) >= LONG
        };
        figures.filter(is_large).collect()
    }

    /// Charts, maps, plans and other drawings.
    fn drawings(&self, lines: &[Line]) -> Vec<Figure> {
        // What touches the same or the next place belongs together.
        let mut groups = Groups::new(self.shapes.len());
        let mut there: HashMap<u32, usize> = HashMap::new();
        for (nr, shape) in self.shapes.iter().enumerate() {
            for &cell in &shape.cells {
                groups.join(nr, *there.entry(cell).or_insert(nr));
            }
        }
        let columns = self.columns();
        for (&cell, &nr) in &there {
            for next in [cell + 1, cell + columns - 1, cell + columns, cell + columns + 1] {
                if let Some(&other) = there.get(&next) {
                    groups.join(nr, other);
                }
            }
        }
        #[derive(Default)]
        struct Group {
            area: Option<Rect>,
            bends: usize,
            bars: Vec<(i64, i64)>,
        }
        let mut found: HashMap<usize, Group> = HashMap::new();
        for (nr, shape) in self.shapes.iter().enumerate() {
            let group = found.entry(groups.of(nr)).or_default();
            group.area = Some(group.area.map_or(shape.area, |area| area.union(shape.area)));
            group.bends += shape.bends;
            let is_empty = || !self.letters.letters.iter().any(|letter| shape.area.contains(letter.start));
            if shape.is_bar && group.bars.len() < 200 && is_empty() {
                group.bars.push((shape.area.width().round() as i64, shape.area.height().round() as i64));
            }
        }
        let (mut drawn, mut plain): (Vec<Rect>, Vec<Rect>) = Default::default();
        for mut group in found.into_values() {
            let bars = group.bars.len();
            group.bars.sort_unstable();
            group.bars.dedup();
            let is_drawing = group.bends >= BENDS || bars >= 4 && group.bars.len() >= 3;
            if is_drawing { &mut drawn } else { &mut plain }.extend(group.area);
        }
        // Largest first, so that parts of a drawing find the rest of it.
        drawn.sort_by(|a, b| b.area().total_cmp(&a.area()));
        let mut areas: Vec<Rect> = Vec::new();
        for area in drawn {
            match areas.iter_mut().find(|other| other.overlaps(area)) {
                Some(other) => *other = other.union(area),
                None => areas.push(area),
            }
        }
        for area in &mut areas {
            // A frame, a grid or an axis alone says nothing, but belongs to the lines of a chart in it.
            for other in plain.iter().filter(|other| other.area() < 0.85 * self.page.area()) {
                let both = area.union(*other);
                if area.inflate(CELL, CELL).overlaps(*other) && both.area() < 4. * area.area() && !self.is_text(both) {
                    *area = both;
                }
            }
        }
        // A drawing in several pieces that lie far from each other is still one if a caption says so.
        let pieces: Vec<Rect> = areas.iter().chain(&plain).copied().collect();
        for caption in lines.iter().filter(|line| is_caption(&line.text)) {
            let Some(area) = self.above(caption, &pieces, lines) else { continue };
            areas.retain(|other| other.intersect(area).area() < 0.5 * other.area());
            areas.push(area);
        }
        let mut figures = Vec::new();
        for area in areas {
            if area.width().min(area.height()) < SHORT_DRAWING
                || area.width().max(area.height()) < LONG_DRAWING
                || self.is_text(area)
            {
                continue;
            }
            let inside = self.rasters.iter().filter(|raster| raster.area.intersect(area).area() > 0.);
            figures.push(Figure {
                area: Self::with_labels(area, lines).inflate(3., 3.).intersect(self.page),
                whole: None,
                is_drawn: true,
                fine: inside.clone().map(|raster| raster.fine).fold(0., f64::max),
                mark: inside.clone().find_map(|raster| raster.mark),
            });
        }
        figures
    }

    /// What is drawn above a caption, up to the text before it, if it takes more than one piece.
    fn above(&self, caption: &Line, pieces: &[Rect], lines: &[Line]) -> Option<Rect> {
        const NEAR: f64 = 40.;
        let mut area = Rect::new(caption.area.x0, caption.area.y0, caption.area.x1, caption.area.y0);
        let mut left: Vec<Rect> = pieces.iter().filter(|piece| piece.y1 < caption.area.y0 + 2.).copied().collect();
        let mut count = 0;
        while let Some(next) = left.iter().position(|piece| {
            let is_near = piece.y1 > area.y0 - NEAR && piece.x1 > area.x0 - NEAR && piece.x0 < area.x1 + NEAR;
            // The text of the document is in between.
            let between = Rect::new(area.x0.min(piece.x0), piece.y1, area.x1.max(piece.x1), area.y0);
            let is_text =
                |line: &&Line| line.area.width() > 0.4 * self.page.width() && between.contains(line.area.center());
            is_near && !lines.iter().any(|line| is_text(&line))
        }) {
            let piece = left.swap_remove(next);
            area = if count == 0 { piece } else { area.union(piece) };
            count += 1;
        }
        let bends: usize =
            self.shapes.iter().filter(|shape| area.contains(shape.area.center())).map(|it| it.bends).sum();
        (count > 1 && bends >= BENDS && !self.is_text(area)).then_some(area)
    }

    /// Whether an area is mostly written on, like a page of a book with something drawn around it.
    fn is_text(&self, area: Rect) -> bool {
        let letters = self.letters.letters.iter().filter(|letter| area.contains(letter.start));
        let covered: f64 =
            letters.map(|letter| 0.5 * letter.size * letter.size * letter.text.chars().count() as f64).sum();
        covered > 0.2 * area.area()
    }

    /// With the words at the axes of a chart, and at the ends of lines that point to something.
    fn with_labels(area: Rect, lines: &[Line]) -> Rect {
        let mut whole = area;
        // The name of an axis stands behind its numbers.
        for _ in 0..2 {
            let near = whole.inflate(12., 12.);
            for line in lines {
                let is_short = line.area.width() < 0.6 * area.width();
                if near.overlaps(line.area) && is_short && !is_caption(&line.text) {
                    whole = whole.union(line.area.inflate(0., 2.));
                }
            }
        }
        whole
    }

    /// The description of a figure and its caption.
    fn about(&self, figure: &Figure, lines: &[Line], marks: &Marks, page: Option<ObjectIdentifier>) -> String {
        let described = figure.mark.and_then(|mark| marks.about(page, mark)).unwrap_or_default();
        let caption = caption(figure.area, lines);
        match (described.trim(), caption) {
            ("", caption) => caption.unwrap_or_default(),
            (described, Some(caption)) if !caption.contains(described) => format!("{caption}\n{described}"),
            (_, Some(caption)) => caption,
            (described, None) => described.into(),
        }
    }
}

/// Whether two pictures are pieces of one: they lie on each other, or have a whole edge in common.
fn belong(a: Rect, b: Rect) -> bool {
    const NEAR: f64 = 1.;
    let same = |a: f64, b: f64| (a - b).abs() <= NEAR;
    let stacked = same(a.x0, b.x0) && same(a.x1, b.x1) && (same(a.y1, b.y0) || same(b.y1, a.y0));
    let beside = same(a.y0, b.y0) && same(a.y1, b.y1) && (same(a.x1, b.x0) || same(b.x1, a.x0));
    let both = a.intersect(b);
    let covered = both.width() > 0. && both.height() > 0. && both.area() > 0.7 * a.area().min(b.area());
    stacked || beside || covered
}

/// The words that explain a figure: below it, or else above.
fn caption(area: Rect, lines: &[Line]) -> Option<String> {
    let beside = |line: &&Line| line.area.x1 > area.x0 && line.area.x0 < area.x1;
    let mut below: Vec<&Line> = lines.iter().filter(beside).filter(|line| line.area.y1 > area.y1 - 2.).collect();
    below.sort_by(|a, b| a.area.y1.total_cmp(&b.area.y1));
    let mut above: Vec<&Line> = lines.iter().filter(beside).filter(|line| line.area.y1 < area.y0 + 2.).collect();
    above.sort_by(|a, b| b.area.y1.total_cmp(&a.area.y1));
    let distance = |line: &Line| (line.area.y0 - area.y1).max(area.y0 - line.area.y1).max(0.);
    let starts = |lines: &[&Line]| lines.iter().take(4).position(|line| is_caption(&line.text) && distance(line) < 40.);
    if let Some(start) = starts(&below) {
        return Some(paragraph(&below[start..]));
    }
    if let Some(start) = starts(&above) {
        let mut lines: Vec<&Line> = above[..=start].to_vec();
        lines.reverse();
        return Some(paragraph(&lines));
    }
    // Without such a word, it is a caption if it is close and in smaller letters than the text.
    let mut sizes: Vec<f64> = lines.iter().map(|line| line.size).collect();
    sizes.sort_by(f64::total_cmp);
    let usual = *sizes.get(sizes.len() / 2)?;
    let first = below.first()?;
    let is_small = first.size < 0.93 * usual || lines.len() <= 3 && first.text.chars().count() < 200;
    (distance(first) < 1.5 * first.size && is_small).then(|| paragraph(&below))
}

/// A line and those that go on from it.
fn paragraph(lines: &[&Line]) -> String {
    const LONGEST: usize = 6;
    let mut text = lines[0].text.clone();
    for pair in lines.windows(2).take(LONGEST - 1) {
        let gap = pair[1].area.y1 - pair[0].area.y1;
        let goes_on = gap > 0. && gap < 1.5 * pair[0].size && (pair[1].size - pair[0].size).abs() < 0.08 * pair[0].size;
        if !goes_on || is_caption(&pair[1].text) {
            break;
        }
        // A word that was cut at the end of a line.
        if text.ends_with('-') && pair[1].text.starts_with(char::is_lowercase) {
            text.pop();
        } else {
            text.push(' ');
        }
        text += &pair[1].text;
    }
    text
}

/// "Figure 3", as it is called in the languages around here.
pub fn is_caption(line: &str) -> bool {
    const WORDS: [&str; 34] = [
        "figure",
        "figur",
        "fig",
        "abbildung",
        "abb",
        "bild",
        "bilde",
        "billede",
        "foto",
        "photo",
        "picture",
        "image",
        "illustration",
        "illustrasjon",
        "diagram",
        "diagramm",
        "diagramme",
        "chart",
        "graf",
        "graph",
        "kart",
        "karte",
        "map",
        "plate",
        "schema",
        "skisse",
        "tegning",
        "tabell",
        "table",
        "tabelle",
        "afbeelding",
        "figura",
        "exhibit",
        "obrázek",
    ];
    let mut words = line.trim_start().splitn(2, |letter: char| !letter.is_alphabetic());
    let word = words.next().unwrap_or_default().to_lowercase();
    let rest = words.next().unwrap_or_default().trim_start_matches(['.', ' ', '\u{a0}']);
    // Otherwise, "Bilder fra turen" would count as well.
    WORDS.contains(&word.as_str()) && (rest.starts_with(|letter: char| letter.is_ascii_digit()) || line.contains(':'))
}

impl<'a> Device<'a> for Seen {
    fn draw_path(&mut self, path: &BezPath, props: DrawProps<'a>, mode: &DrawMode) {
        if self.shapes.len() >= MOST_SHAPES || matches!(mode, DrawMode::Invisible) {
            return;
        }
        let colour = match &props.paint {
            Paint::Color(colour) => Some(colour.to_rgba().to_rgba8()),
            Paint::Pattern(_) => None,
        };
        // What cannot be seen, or only covers something.
        if colour.is_some_and(|[r, g, b, a]| a < 8 || r.min(g).min(b) > 246) {
            return;
        }
        let (clip, columns) = (self.clip(), self.columns());
        let path = props.transform * path;
        let area = path.bounding_box().intersect(clip);
        let page = self.page.area();
        if area.width() < 0. || area.height() < 0. || !area.is_finite() || area.width() * area.height() > 0.85 * page {
            return;
        }
        let is_filled = !matches!(mode, DrawMode::Stroke(_));
        let mut shape = Shape { area, bends: 0, is_bar: false, cells: Vec::new() };
        let mut corners = 0;
        let (mut start, mut at) = (Point::ZERO, Point::ZERO);
        for element in path.elements() {
            let (to, is_bend) = match *element {
                PathEl::MoveTo(to) => {
                    (start, at) = (to, to);
                    continue;
                }
                PathEl::LineTo(to) => (to, (to.x - at.x).abs() > 0.5 && (to.y - at.y).abs() > 0.5),
                PathEl::QuadTo(_, to) | PathEl::CurveTo(_, _, to) => (to, true),
                PathEl::ClosePath => (start, (start.x - at.x).abs() > 0.5 && (start.y - at.y).abs() > 0.5),
            };
            corners += 1;
            // What lies outside is not seen, and neither is what is smaller than a dot.
            let is_seen = clip.inflate(1., 1.).contains(at) || clip.inflate(1., 1.).contains(to);
            shape.bends += usize::from(is_bend && is_seen);
            let steps = ((to - at).hypot() / (0.7 * CELL)).ceil().clamp(1., 2000.) as u32;
            for step in 0..=steps {
                let point = at.lerp(to, f64::from(step) / f64::from(steps));
                if clip.inflate(1., 1.).contains(point) {
                    let cell = |length: f64| (length.max(0.) / CELL) as u32;
                    let cell = cell(point.y) * columns + cell(point.x).min(columns - 1);
                    if shape.cells.last() != Some(&cell) {
                        shape.cells.push(cell);
                    }
                }
            }
            at = to;
        }
        shape.is_bar = is_filled
            && shape.bends == 0
            && corners <= 5
            && area.width().min(area.height()) >= 3.
            && colour.is_none_or(|[r, g, b, _]| r.max(g).max(b) - r.min(g).min(b) > 24);
        shape.cells.sort_unstable();
        shape.cells.dedup();
        if !shape.cells.is_empty() {
            self.shapes.push(shape);
        }
    }

    fn push_clip_path(&mut self, clip: &ClipPath) {
        let area = self.clip().intersect(clip.path.bounding_box());
        self.clips.push(area);
    }

    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'a>>, _: BlendMode, _: bool, _: bool) {}

    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, 'a>, props: DrawProps<'a>, _: &DrawMode) {
        self.letters.add(run, &props);
    }

    fn draw_image(&mut self, image: Image<'a, '_>, props: ImageDrawProps<'a>) {
        let (width, height) = (f64::from(image.width()), f64::from(image.height()));
        let whole = props.transform.transform_rect_bbox(Rect::new(0., 0., width, height));
        let area = whole.intersect(self.clip());
        let area = if area.width() > 0. && area.height() > 0. { area } else { Rect::ZERO };
        self.rasters.push(Raster {
            area,
            is_cropped: area.area() < 0.95 * whole.area(),
            is_picture: matches!(image, Image::Raster(_)),
            turn: Turn::of(props.transform),
            key: image.cache_key(),
            fine: (width * height / whole.area().max(1.)).sqrt(),
            mark: self.marks.iter().rev().find_map(|mark| *mark),
        });
    }

    fn pop_clip(&mut self) {
        self.clips.pop();
    }

    fn pop_transparency_group(&mut self) {}

    fn begin_marked_content(&mut self, _: &[u8], properties: Option<&Dict<'_>>) {
        self.marks.push(properties.and_then(|properties| properties.get::<i32>("MCID")));
    }

    fn end_marked_content(&mut self) {
        self.marks.pop();
    }
}

/// Which of many things belong together.
struct Groups(Vec<usize>);

impl Groups {
    fn new(count: usize) -> Self {
        Self((0..count).collect())
    }

    fn of(&mut self, mut nr: usize) -> usize {
        while self.0[nr] != nr {
            self.0[nr] = self.0[self.0[nr]];
            nr = self.0[nr];
        }
        nr
    }

    fn join(&mut self, a: usize, b: usize) {
        let (a, b) = (self.of(a), self.of(b));
        self.0[a.max(b)] = a.min(b);
    }
}

enum Content {
    /// A JPEG as it is in the PDF.
    Saved(Vec<u8>, (u32, u32)),
    Picture(DynamicImage),
}

/// Gets some of the pictures of a page out, by their number.
struct Pictures {
    wanted: HashMap<usize, Turn>,
    next: usize,
    found: HashMap<usize, Content>,
}

impl<'a> Device<'a> for Pictures {
    fn draw_path(&mut self, _: &BezPath, _: DrawProps<'a>, _: &DrawMode) {}

    fn push_clip_path(&mut self, _: &ClipPath) {}

    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'a>>, _: BlendMode, _: bool, _: bool) {}

    fn draw_glyph_run(&mut self, _: &GlyphRun<'_, 'a>, _: DrawProps<'a>, _: &DrawMode) {}

    fn draw_image(&mut self, image: Image<'a, '_>, _: ImageDrawProps<'a>) {
        self.next += 1;
        let nr = self.next - 1;
        let (Some(&turn), Image::Raster(raster)) = (self.wanted.get(&nr), image) else { return };
        if turn == Turn::default()
            && let Some(jpeg) = jpeg(raster.stream())
        {
            self.found.insert(nr, Content::Saved(jpeg, (raster.width(), raster.height())));
            return;
        }
        raster.with_rgba(
            |data, alpha| {
                let picture = match data {
                    ImageData::Rgb(rgb) => RgbImage::from_raw(rgb.width, rgb.height, rgb.data).map(Into::into),
                    ImageData::Luma(luma) => GrayImage::from_raw(luma.width, luma.height, luma.data).map(Into::into),
                };
                let alpha = alpha.and_then(|alpha| GrayImage::from_raw(alpha.width, alpha.height, alpha.data));
                let picture = match (picture, alpha) {
                    // A shadow, which programs add as a picture of its own.
                    (_, Some(alpha)) if is_blurred(&alpha) => None,
                    (Some(picture), Some(alpha)) => Some(on_paper(&picture, &alpha)),
                    (picture, _) => picture,
                };
                if let Some(picture) = picture {
                    self.found.insert(nr, Content::Picture(turn.apply(picture)));
                }
            },
            None,
        );
    }

    fn pop_clip(&mut self) {}

    fn pop_transparency_group(&mut self) {}
}

/// The JPEG in a PDF, if every program shows the same as the PDF does.
fn jpeg(stream: &Stream<'_>) -> Option<Vec<u8>> {
    let dict = stream.dict();
    let filter = match dict.get::<Object<'_>>("Filter")? {
        Object::Array(all) => all.iter::<Object<'_>>().next().filter(|_| all.iter::<Object<'_>>().count() == 1)?,
        filter => filter,
    };
    if !matches!(filter, Object::Name(name) if matches!(name.as_ref(), b"DCTDecode" | b"DCT")) {
        return None;
    }
    if ["Decode", "SMask", "Mask"].iter().any(|key| dict.contains_key(key)) {
        return None;
    }
    let is_usual = match dict.get::<Object<'_>>("ColorSpace")? {
        Object::Name(name) => matches!(name.as_ref(), b"DeviceRGB" | b"DeviceGray" | b"CalRGB" | b"CalGray"),
        Object::Array(space) => is_usual(&space),
        _ => false,
    };
    is_usual.then(|| stream.raw_data().into_owned())
}

/// Colours like those of a screen, or none.
fn is_usual(space: &Array<'_>) -> bool {
    let mut space = space.iter::<Object<'_>>();
    let (Some(Object::Name(kind)), Some(Object::Stream(profile))) = (space.next(), space.next()) else { return false };
    let Ok(content) = profile.decoded_data() else { return false };
    let says = |name: &[u8]| content.windows(name.len()).any(|part| part == name);
    let parts = profile.dict().get::<i32>("N");
    kind.as_ref() == b"ICCBased" && (parts == Some(1) || parts == Some(3) && (says(b"sRGB") || says(b"s\0R\0G\0B")))
}

/// Whether nothing in it has an edge, and nothing is really there.
fn is_blurred(alpha: &GrayImage) -> bool {
    let step = |pair: &[u8]| pair[0].abs_diff(pair[1]);
    let sharpest = alpha.rows().flat_map(|row| {
        let row: Vec<u8> = row.map(|pixel| pixel[0]).collect();
        row.windows(2).map(step).max()
    });
    let least = alpha.as_raw().iter().min().copied().unwrap_or_default();
    least < 8 && sharpest.max().unwrap_or_default() < 64
}

fn on_paper(picture: &DynamicImage, alpha: &GrayImage) -> DynamicImage {
    let mut picture = picture.to_rgb8();
    let (width, height) = picture.dimensions();
    let alpha = match alpha.dimensions() == (width, height) {
        true => alpha.clone(),
        false => imageops::resize(alpha, width, height, imageops::FilterType::Triangle),
    };
    for (pixel, alpha) in picture.pixels_mut().zip(alpha.pixels()) {
        let alpha = u32::from(alpha[0]);
        pixel.0 = pixel.0.map(|part| ((u32::from(part) * alpha + 255 * (255 - alpha)) / 255) as u8);
    }
    picture.into()
}
