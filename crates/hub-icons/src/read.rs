//! Reads the drawings.

use std::collections::{BTreeMap, HashMap};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

/// A point of a line, and how round the corner there is.
#[derive(Debug, Clone, Copy)]
pub struct Corner {
    pub at: Point,
    pub radius: f32,
}

#[derive(Debug, Clone)]
pub enum Form {
    Line {
        corners: Vec<Corner>,
        closed: bool,
    },
    Circle {
        center: Point,
        radius: f32,
    },
    /// Clockwise from one angle to another, in degrees. 0 is on the right.
    Arc {
        center: Point,
        radius: f32,
        from: f32,
        to: f32,
    },
    /// Curves with two control points each.
    Curve {
        start: Point,
        parts: Vec<[Point; 3]>,
        closed: bool,
    },
    /// A wheel with teeth.
    Gear {
        center: Point,
        radius: f32,
        teeth: u16,
    },
    /// Short lines all around something.
    Rays {
        center: Point,
        from: f32,
        to: f32,
        count: u16,
    },
}

impl Form {
    /// What it is drawn around.
    pub fn middle(&self) -> Point {
        let points: Vec<Point> = match self {
            Self::Line { corners, .. } => corners.iter().map(|corner| corner.at).collect(),
            Self::Curve { start, parts, .. } => parts.iter().map(|part| part[2]).chain([*start]).collect(),
            Self::Circle { center, .. }
            | Self::Arc { center, .. }
            | Self::Gear { center, .. }
            | Self::Rays { center, .. } => vec![*center],
        };
        let between = |along: fn(&Point) -> f32| {
            let (least, most) = points.iter().map(along).fold((f32::MAX, f32::MIN), |(a, b), v| (a.min(v), b.max(v)));
            (least + most) / 2.
        };
        Point { x: between(|point| point.x), y: between(|point| point.y) }
    }

    /// The same form in another size, seen from the middle of the grid.
    pub fn scaled(mut self, by: f32) -> Self {
        let to = |point: &mut Point| *point = Point { x: 12. + (point.x - 12.) * by, y: 12. + (point.y - 12.) * by };
        match &mut self {
            Self::Line { corners, .. } => corners.iter_mut().for_each(|corner| {
                to(&mut corner.at);
                corner.radius *= by;
            }),
            Self::Curve { start, parts, .. } => parts.iter_mut().flatten().chain([start]).for_each(to),
            Self::Circle { center, radius } | Self::Arc { center, radius, .. } | Self::Gear { center, radius, .. } => {
                to(center);
                *radius *= by;
            }
            Self::Rays { center, from, to: end, .. } => {
                to(center);
                *from *= by;
                *end *= by;
            }
        }
        self
    }

    /// The smallest box around it: left, top, right and bottom.
    pub fn bounds(&self) -> [f32; 4] {
        let points: Vec<Point> = match self {
            Self::Line { corners, .. } => corners.iter().map(|corner| corner.at).collect(),
            Self::Curve { start, parts, .. } => parts.iter().map(|part| part[2]).chain([*start]).collect(),
            Self::Circle { center, radius: r }
            | Self::Arc { center, radius: r, .. }
            | Self::Gear { center, radius: r, .. }
            | Self::Rays { center, to: r, .. } => {
                return [center.x - r, center.y - r, center.x + r, center.y + r];
            }
        };
        points.iter().fold([f32::MAX, f32::MAX, f32::MIN, f32::MIN], |[left, top, right, bottom], point| {
            [left.min(point.x), top.min(point.y), right.max(point.x), bottom.max(point.y)]
        })
    }

    /// The same form somewhere else.
    pub fn moved(mut self, x: f32, y: f32) -> Self {
        let to = |point: &mut Point| *point = Point { x: point.x + x, y: point.y + y };
        match &mut self {
            Self::Line { corners, .. } => corners.iter_mut().for_each(|corner| to(&mut corner.at)),
            Self::Curve { start, parts, .. } => parts.iter_mut().flatten().chain([start]).for_each(to),
            Self::Circle { center, .. }
            | Self::Arc { center, .. }
            | Self::Gear { center, .. }
            | Self::Rays { center, .. } => to(center),
        }
        self
    }
}

/// What a shape is painted with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Paint {
    /// The color of the text around it.
    Ink,
    /// The color for what matters.
    Accent,
    /// A color by its name in the drawings.
    Color(&'static str),
    /// White glass, on the tile of an app.
    Glass,
    /// The same, but what is behind it shines through a little.
    Mist,
    /// Thinner glass, behind the other one.
    Pane,
    /// A hole in the glass, through which the tile shows.
    Hole,
}

#[derive(Debug, Clone)]
pub struct Shape {
    pub form: Form,
    pub paint: Paint,
    /// `!`: filled. Closed shapes in a color are filled anyway, unless they have a width.
    pub solid: bool,
    /// `*`: holds the rest, and gets a breath of the accent color.
    pub wash: bool,
    /// `^`: is in front of the rest, which gets a shadow in colors, and a gap in lines.
    pub front: bool,
    /// How wide the line is, for shapes in a color.
    pub width: Option<f32>,
    /// The sizes in pixels at which there is room for it.
    pub from: u32,
    pub below: u32,
}

/// A color, from the top left to the bottom right.
#[derive(Debug, Clone, Copy)]
pub struct Color {
    pub from: &'static str,
    pub to: &'static str,
}

/// Its lines, and for things also the same in colors.
#[derive(Default)]
pub struct Icon {
    pub shapes: Vec<Shape>,
    pub app: Option<App>,
}

/// How it looks as the icon of an app.
pub struct App {
    /// The color of its tile.
    pub tile: &'static str,
    /// What is on the tile. Without any it is the painted version, made of glass.
    pub shapes: Vec<Shape>,
}

impl Icon {
    pub fn has_colors(&self) -> bool {
        self.painted().next().is_some()
    }

    /// The shapes of the painted version, each with the name of its color.
    pub fn painted(&self) -> impl Iterator<Item = (&Shape, &'static str)> {
        self.shapes.iter().filter_map(|shape| match shape.paint {
            Paint::Color(color) => Some((shape, color)),
            _ => None,
        })
    }
}

impl Color {
    /// What it goes from and to.
    pub fn both(&self) -> [String; 2] {
        [self.from, self.to].map(str::to_owned)
    }
}

pub struct Icons {
    pub icons: BTreeMap<&'static str, Icon>,
    /// Every word that means an icon, with its name.
    pub words: HashMap<&'static str, &'static str>,
    pub colors: HashMap<&'static str, Color>,
    /// The colors of tiles.
    pub tiles: HashMap<&'static str, Color>,
}

/// The file is part of the program and a test draws all of it, so mistakes in it are bugs.
pub fn icons(text: &'static str) -> Icons {
    let mut icons =
        Icons { icons: BTreeMap::new(), words: HashMap::new(), colors: HashMap::new(), tiles: HashMap::new() };
    let mut name = "";
    for line in text.lines().filter(|line| !line.trim().is_empty() && !line.starts_with('#')) {
        if let Some((kind @ ("=" | "~"), color)) = line.split_once(' ') {
            let mut words = color.split_whitespace();
            let mut next = || words.next();
            if let (Some(name), Some(from), Some(to)) = (next(), next(), next()) {
                let colors = if kind == "=" { &mut icons.colors } else { &mut icons.tiles };
                colors.insert(name, Color { from, to });
            }
        } else if let Some(tile) = line.trim().strip_prefix("on ") {
            assert!(icons.tiles.contains_key(tile), "{name} is on a tile that does not exist: {tile}");
            icons.icons.entry(name).or_default().app = Some(App { tile, shapes: Vec::new() });
        } else if line.starts_with(' ') {
            let shape = shape(line).unwrap_or_else(|| panic!("{name} has a shape that cannot be read: {line}"));
            if let Paint::Color(color) = shape.paint {
                assert!(icons.colors.contains_key(color), "{name} has a color that does not exist: {color}");
            }
            let icon = icons.icons.entry(name).or_default();
            icon.app.as_mut().map_or(&mut icon.shapes, |app| &mut app.shapes).push(shape);
        } else {
            let (own, others) = line.split_once(':').unwrap_or((line, ""));
            name = own.trim();
            for word in std::iter::once(name).chain(others.split_whitespace()) {
                let before = icons.words.insert(word, name);
                assert!(before.is_none(), "{word} means both {before:?} and {name}");
            }
        }
    }
    icons
}

/// Marks, a paint, the sizes, the width of the line, a form, and where it goes.
fn shape(line: &'static str) -> Option<Shape> {
    let mut words = line.split_whitespace().peekable();
    let first = words.next()?;
    let (marks, paint) = first.split_at(first.find(char::is_alphabetic)?);
    let paint = match paint {
        "ink" => Paint::Ink,
        "accent" => Paint::Accent,
        "glass" => Paint::Glass,
        "mist" => Paint::Mist,
        "pane" => Paint::Pane,
        "hole" => Paint::Hole,
        color => Paint::Color(color),
    };
    let (mut from, mut below, mut width) = (0, u32::MAX, None);
    while let Some(size) = words.next_if(|word| word.starts_with(['@', 'w'])) {
        if let Some(wide) = size.strip_prefix('w') {
            width = Some(number(wide)?);
        } else if let Some(size) = size.strip_prefix("@-") {
            below = size.parse().ok()?;
        } else {
            from = size[1..].parse().ok()?;
        }
    }
    let kind = words.next()?;
    let form = match kind {
        "line" | "shape" => {
            let corners = words.map(corner).collect::<Option<Vec<_>>>()?;
            Form::Line { corners, closed: kind == "shape" }
        }
        // Two opposite corners, and how round all four are.
        "rect" => {
            let (a, b, radius) = (point(words.next()?)?, point(words.next()?)?, number(words.next()?)?);
            let corners = [(a.x, a.y), (b.x, a.y), (b.x, b.y), (a.x, b.y)];
            Form::Line { corners: corners.map(|(x, y)| Corner { at: Point { x, y }, radius }).into(), closed: true }
        }
        "circle" => Form::Circle { center: point(words.next()?)?, radius: number(words.next()?)? },
        "arc" => Form::Arc {
            center: point(words.next()?)?,
            radius: number(words.next()?)?,
            from: number(words.next()?)?,
            to: number(words.next()?)?,
        },
        "curve" | "blob" => {
            let start = point(words.next()?)?;
            let points = words.map(point).collect::<Option<Vec<_>>>()?;
            let parts = points.chunks(3).map(|part| part.try_into().ok()).collect::<Option<Vec<_>>>()?;
            Form::Curve { start, parts, closed: kind == "blob" }
        }
        // A star with four round points, bent inwards.
        "spark" => {
            let (c, r) = (point(words.next()?)?, number(words.next()?)?);
            // In a quarter whose point is on top: around that point, and then on to the one on the right.
            let quarter = [[(-0.032, -1.), (0.032, -1.), (0.05, -0.955)], [(0.23, -0.5), (0.5, -0.23), (0.955, -0.05)]];
            let turned = |turns: usize, (x, y): (f32, f32)| {
                let (x, y) = (0..turns).fold((x, y), |(x, y), _| (-y, x));
                Point { x: c.x + x * r, y: c.y + y * r }
            };
            let parts = (0..4).flat_map(|turns| quarter.map(|curve| curve.map(|point| turned(turns, point)))).collect();
            Form::Curve { start: turned(0, (-0.05, -0.955)), parts, closed: true }
        }
        "gear" => Form::Gear {
            center: point(words.next()?)?,
            radius: number(words.next()?)?,
            teeth: words.next()?.parse().ok()?,
        },
        "rays" => Form::Rays {
            center: point(words.next()?)?,
            from: number(words.next()?)?,
            to: number(words.next()?)?,
            count: words.next()?.parse().ok()?,
        },
        _ => return None,
    };
    let has = |mark| marks.contains(mark);
    Some(Shape { form, paint, solid: has('!'), wash: has('*'), front: has('^'), width, from, below })
}

fn number(text: &str) -> Option<f32> {
    text.parse().ok()
}

fn point(text: &str) -> Option<Point> {
    let (x, y) = text.split_once(',')?;
    Some(Point { x: number(x)?, y: number(y)? })
}

fn corner(text: &str) -> Option<Corner> {
    let (at, radius) = text.split_once('~').unwrap_or((text, "0"));
    Some(Corner { at: point(at)?, radius: number(radius)? })
}
