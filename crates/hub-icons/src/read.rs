//! Reads the drawings.

use std::collections::{BTreeMap, HashMap};

use crate::Lead;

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

/// What a shape is painted with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Paint {
    /// The color of the text around it.
    Ink,
    /// The color for what matters.
    Accent,
    /// A color by its name in the drawings.
    Color(&'static str),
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
    /// It means something by itself, such as red for danger, so it is the same in every theme.
    pub says: bool,
}

/// Its lines, and for things also the same in colors.
pub struct Icon {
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
            Paint::Ink | Paint::Accent => None,
        })
    }
}

impl Color {
    /// What it goes from and to when this color leads.
    pub fn led_by(&self, lead: Lead) -> [String; 2] {
        [self.from, self.to].map(|color| if self.says { color.to_owned() } else { lead.of(color).into_owned() })
    }
}

pub struct Icons {
    pub icons: BTreeMap<&'static str, Icon>,
    /// Every word that means an icon, with its name.
    pub words: HashMap<&'static str, &'static str>,
    pub colors: HashMap<&'static str, Color>,
}

/// The file is part of the program and a test draws all of it, so mistakes in it are bugs.
pub fn icons(text: &'static str) -> Icons {
    let mut icons = Icons { icons: BTreeMap::new(), words: HashMap::new(), colors: HashMap::new() };
    let mut name = "";
    for line in text.lines().filter(|line| !line.trim().is_empty() && !line.starts_with('#')) {
        if let Some(color) = line.strip_prefix("= ") {
            let mut words = color.split_whitespace();
            let mut next = || words.next();
            if let (Some(name), Some(from), Some(to)) = (next(), next(), next()) {
                icons.colors.insert(name, Color { from, to, says: matches!(name, "amber" | "red" | "green") });
            }
        } else if line.starts_with(' ') {
            let shape = shape(line).unwrap_or_else(|| panic!("{name} has a shape that cannot be read: {line}"));
            if let Paint::Color(color) = shape.paint {
                assert!(icons.colors.contains_key(color), "{name} has a color that does not exist: {color}");
            }
            icons.icons.entry(name).or_insert(Icon { shapes: Vec::new() }).shapes.push(shape);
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
        // A star with four points, bent inwards.
        "spark" => {
            let (c, r) = (point(words.next()?)?, number(words.next()?)?);
            let to = |x: f32, y: f32| Point { x: c.x + x * r, y: c.y + y * r };
            let quarter = |x: f32, y: f32, u: f32, v: f32| {
                [to(x * 0.36 + u * 0.16, y * 0.36 + v * 0.16), to(x * 0.16 + u * 0.36, y * 0.16 + v * 0.36), to(u, v)]
            };
            let parts = vec![
                quarter(0., -1., 1., 0.),
                quarter(1., 0., 0., 1.),
                quarter(0., 1., -1., 0.),
                quarter(-1., 0., 0., -1.),
            ];
            Form::Curve { start: to(0., -1.), parts, closed: true }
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
