//! Turns a drawing into an SVG for an exact number of pixels.

use std::{collections::HashMap, f32::consts::TAU, fmt::Write as _};

use crate::{
    Layer,
    read::{Color, Corner, Form, Icon, Paint, Point, Shape},
};

/// How opaque the breath of color in the lines is.
const WASH: f32 = 0.16;
/// The middle of the grid, across and down.
pub const MIDDLE: f32 = 12.;

pub fn svg(icon: &Icon, colors: &HashMap<&'static str, Color>, pixels: u32, layer: Layer) -> String {
    let has_room = |shape: &&Shape| (shape.from..shape.below).contains(&pixels);
    let mut canvas = Canvas { pixels, defs: String::new(), drawn: String::new() };
    let mut wide = 0.;
    match layer {
        Layer::Colors if icon.has_colors() => {
            in_colors(icon.painted().filter(|(shape, _)| has_room(shape)), colors, &mut canvas);
        }
        Layer::Part(number) | Layer::PartLight(number) => {
            if let Some((shape, _)) = icon.painted().nth(number).filter(|(shape, _)| has_room(shape)) {
                let middle = shape.form.middle();
                let form = shape.form.clone().moved(MIDDLE - middle.x, MIDDLE - middle.y);
                let outline = Outline::of(&Shape { form, ..shape.clone() }, pixels);
                canvas.mask(&outline, matches!(layer, Layer::PartLight(_)));
            }
        }
        _ => wide = in_lines(&icon.shapes.iter().filter(has_room).collect::<Vec<_>>(), layer, &mut canvas),
    }
    let Canvas { defs, drawn, .. } = canvas;
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{pixels}" height="{pixels}" viewBox="0 0 {pixels} {pixels}" fill="none" stroke="#000" stroke-width="{wide}" stroke-linecap="round" stroke-linejoin="round"><defs>{defs}</defs>{drawn}</svg>"##,
    )
}

/// The painted version, for places where an icon is large.
fn in_colors<'a>(
    shapes: impl Iterator<Item = (&'a Shape, &'static str)>,
    colors: &HashMap<&'static str, Color>,
    canvas: &mut Canvas,
) {
    let pixels = canvas.pixels;
    let mut behind = String::new();
    for (number, (shape, color)) in shapes.enumerate() {
        let outline = Outline::of(shape, pixels);
        // Too small a shadow only looks like dirt.
        if shape.front && pixels >= 20 {
            canvas.shadow(number, &behind, &outline);
        }
        canvas.color(number, &colors[color].both(), &outline);
        behind.push_str(&outline.in_color("#fff"));
    }
}

/// A painted shape without its color.
pub struct Outline {
    /// Whether the color goes on its line or on what is in it.
    is_line: bool,
    wide: f32,
    /// Where it goes.
    form: String,
    /// The beginning of its drawing, without a color.
    path: String,
}

impl Outline {
    pub fn of(shape: &Shape, pixels: u32) -> Self {
        let wide = match shape.width {
            Some(wide) => stroke(wide * pixels as f32 / 24.),
            None if shape.form.is_closed() => 0.,
            None => stroke(1.5 * pixels as f32 / 24.),
        };
        // Shapes lie on top of each other, so each goes to whole pixels by itself.
        let path = Grid::new(&[shape], pixels, wide).path(&shape.form);
        let is_line = wide > 0.;
        let look =
            if is_line { format!(r#"fill="none" stroke-width="{wide}""#) } else { r#"stroke="none""#.to_owned() };
        Self { is_line, wide, path: format!(r#"<path d="{path}" {look}"#), form: path }
    }

    pub fn in_color(&self, color: &str) -> String {
        format!(r#"{} {}="{color}"/>"#, self.path, if self.is_line { "stroke" } else { "fill" })
    }

    pub fn is_line(&self) -> bool {
        self.is_line
    }

    /// Only the line around it.
    pub fn edge(&self, color: &str, wide: f32) -> String {
        format!(r#"<path d="{}" stroke="{color}" stroke-width="{wide}"/>"#, self.form)
    }

    /// The same shape in black, larger by half of this on all sides.
    pub fn wider(&self, more: f32) -> String {
        let fill = if self.is_line { "none" } else { "#000" };
        format!(r##"<path d="{}" fill="{fill}" stroke="#000" stroke-width="{}"/>"##, self.form, self.wide + more)
    }
}

/// The version of lines, for places next to words. Returns how wide the lines are.
fn in_lines(shapes: &[&Shape], layer: Layer, canvas: &mut Canvas) -> f32 {
    let shapes: Vec<_> =
        shapes.iter().copied().filter(|shape| matches!(shape.paint, Paint::Ink | Paint::Accent)).collect();
    // The parts hang together, so they share a grid.
    let grid = Grid::new(&shapes, canvas.pixels, line(canvas.pixels));
    for (number, shape) in shapes.iter().enumerate() {
        let filled = shape.solid && shape.form.is_closed();
        let path = match shape.form {
            Form::Circle { center, radius } if filled => grid.dot(center, radius),
            _ => grid.path(&shape.form),
        };
        if shape.front {
            let gap = grid.line + 2. * (grid.line * 0.9).max(1.).round();
            let inside = if shape.form.is_closed() { "#000" } else { "none" };
            canvas.cut(number, &format!(r##"<path d="{path}" fill="{inside}" stroke="#000" stroke-width="{gap}"/>"##));
        }
        if shape.wash && layer == Layer::Accent {
            let _ = write!(canvas.drawn, r##"<path d="{path}" fill="#000" fill-opacity="{WASH}" stroke="none"/>"##);
        }
        let is_here = match layer {
            Layer::Ink => shape.paint == Paint::Ink,
            Layer::Accent => shape.paint == Paint::Accent,
            Layer::Shape | Layer::Colors | Layer::Part(_) | Layer::PartLight(_) => true,
        };
        if is_here {
            // Something filled is as large as it was drawn, so it has no line around it.
            let look = if filled { r##"fill="#000" stroke="none""## } else { "" };
            let _ = write!(canvas.drawn, r#"<path d="{path}" {look}/>"#);
        }
    }
    grid.line
}

struct Canvas {
    pixels: u32,
    defs: String,
    drawn: String,
}

impl Canvas {
    /// Takes a shape out of everything that is drawn so far.
    fn cut(&mut self, number: usize, shape: &str) {
        let pixels = self.pixels;
        let _ = write!(
            self.defs,
            r##"<mask id="m{number}" maskUnits="userSpaceOnUse" x="0" y="0" width="{pixels}" height="{pixels}"><path d="M0 0H{pixels}V{pixels}H0Z" fill="#fff" stroke="none"/>{shape}</mask>"##,
        );
        self.drawn = format!(r#"<g mask="url(#m{number})">{}</g>"#, self.drawn);
    }

    /// Lets a shape throw a soft shadow, but only on what is behind it.
    fn shadow(&mut self, number: usize, behind: &str, outline: &Outline) {
        let pixels = self.pixels;
        let outline = outline.in_color("#0b1630");
        let (soft, down) = (pixels as f32 / 28., pixels as f32 / 40.);
        let _ = write!(
            self.defs,
            r##"<mask id="s{number}" maskUnits="userSpaceOnUse" x="0" y="0" width="{pixels}" height="{pixels}">{behind}</mask><filter id="b{number}" filterUnits="userSpaceOnUse" x="0" y="0" width="{pixels}" height="{pixels}"><feGaussianBlur stdDeviation="{soft}"/></filter>"##,
        );
        let _ = write!(
            self.drawn,
            r##"<g mask="url(#s{number})"><g filter="url(#b{number})" opacity=".3"><g transform="translate(0 {down})">{outline}</g></g></g>"##,
        );
    }

    fn color(&mut self, number: usize, [from, to]: &[String; 2], outline: &Outline) {
        let stops = format!(r#"<stop stop-color="{from}"/><stop offset="1" stop-color="{to}"/>"#);
        self.gradient(number, &stops, outline);
    }

    /// Draws a shape without a color, for whoever gives it one. If it `fades`, there is less of it where its first color
    /// gives way to the second.
    fn mask(&mut self, outline: &Outline, fades: bool) {
        if fades {
            self.gradient(0, r#"<stop/><stop offset="1" stop-opacity="0"/>"#, outline);
        } else {
            self.drawn.push_str(&outline.in_color("#000"));
        }
    }

    fn gradient(&mut self, number: usize, stops: &str, outline: &Outline) {
        // A straight line has no height of its own, so its color goes over the whole icon.
        let across = match outline.is_line {
            true => format!(r#"gradientUnits="userSpaceOnUse" x1="0" y1="0" x2="{0}" y2="{0}""#, self.pixels),
            false => r#"x1=".15" y1="0" x2=".85" y2="1""#.to_owned(),
        };
        let _ = write!(self.defs, r#"<linearGradient id="c{number}" {across}>{stops}</linearGradient>"#);
        self.drawn.push_str(&outline.in_color(&format!("url(#c{number})")));
    }
}

/// How wide a colored line is. Whole pixels where there are enough of them.
fn stroke(wide: f32) -> f32 {
    if wide < 2.5 { ((wide * 2.).round() / 2.).max(1.) } else { wide.round() }
}

/// How wide lines are, in half pixels, because those still look sharp. Small icons need stronger lines to be seen.
fn line(pixels: u32) -> f32 {
    ((0.5 + 0.046 * pixels as f32) * 2.).round().max(2.) / 2.
}

/// Where the points of the drawing go. Horizontal and vertical lines go to whole pixels, seen from the middle, and the
/// rest goes along with them.
struct Grid {
    line: f32,
    scale: f32,
    middle: f32,
    x: Vec<(f32, f32)>,
    y: Vec<(f32, f32)>,
}

impl Grid {
    fn new(shapes: &[&Shape], pixels: u32, line: f32) -> Self {
        let is_action = shapes.iter().all(|shape| matches!(shape.paint, Paint::Ink | Paint::Accent));
        // The area that is used is as wide as needed for a line in its middle to begin where a pixel begins. Shapes in
        // a color have an edge there instead.
        let used = pixels as f32 - if is_action { (pixels as f32 - line).rem_euclid(2.) } else { (pixels % 2) as f32 };
        let middle = ((pixels as f32 - used) / 2.).floor() + used / 2.;
        let mut grid = Self { line, scale: used / 24., middle, x: vec![(0., 0.)], y: vec![(0., 0.)] };
        // Where the middle of a line goes, so that its edge lies on a pixel.
        let edge = if is_action { 0. } else { line / 2. };
        let place = |at: f32| if at.abs() < 0.01 { 0. } else { at.signum() * (round(at.abs() - edge) + edge) };
        let (mut x, mut y) = (Vec::new(), Vec::new());
        for shape in shapes.iter().filter(|shape| !shape.solid) {
            match &shape.form {
                Form::Line { corners, closed } => {
                    let next = corners.iter().skip(1).chain(corners.first().filter(|_| *closed));
                    for (a, b) in corners.iter().zip(next) {
                        if a.at.x == b.at.x {
                            x.push((a.at.x, None));
                            y.extend([(a.at.y, None), (b.at.y, None)]);
                        }
                        if a.at.y == b.at.y {
                            y.push((a.at.y, None));
                            x.extend([(a.at.x, None), (b.at.x, None)]);
                        }
                    }
                }
                Form::Circle { center, radius } | Form::Arc { center, radius, .. } => {
                    let (at, size) = grid.circle(*center, *radius);
                    for side in [-1., 1.] {
                        x.push((center.x + side * radius, Some(at.x - middle + side * size)));
                        y.push((center.y + side * radius, Some(at.y - middle + side * size)));
                    }
                }
                Form::Curve { .. } | Form::Gear { .. } | Form::Rays { .. } => {}
            }
        }
        for (all, wanted) in [(&mut grid.x, x), (&mut grid.y, y)] {
            for (from, to) in wanted {
                let to = to.unwrap_or_else(|| place((from - 12.) * grid.scale));
                let at = all.partition_point(|(other, _)| *other < from - 12.);
                let fits = all.get(at).is_none_or(|(other, there)| *other > from - 12. + 0.2 && *there >= to)
                    && (at == 0 || all[at - 1].1 <= to && all[at - 1].0 < from - 12. - 0.2);
                if fits {
                    all.insert(at, (from - 12., to));
                }
            }
        }
        grid
    }

    fn along(&self, known: &[(f32, f32)], from: f32) -> f32 {
        let from = from - 12.;
        let at = known.partition_point(|(other, _)| *other < from);
        let to = match (at.checked_sub(1).map(|before| known[before]), known.get(at)) {
            (_, Some((other, to))) if *other == from => *to,
            (Some((a, to_a)), Some((b, to_b))) => to_a + (from - a) / (b - a) * (to_b - to_a),
            (Some((near, to)), None) => to + (from - near) * self.scale,
            (None, Some((near, to))) => to + (from - near) * self.scale,
            (None, None) => from * self.scale,
        };
        self.middle + to
    }

    fn point(&self, at: Point) -> Point {
        Point { x: self.along(&self.x, at.x), y: self.along(&self.y, at.y) }
    }

    /// Circles stay round, and touch whole pixels on all sides.
    fn circle(&self, center: Point, radius: f32) -> (Point, f32) {
        let (x, y) = ((center.x - 12.) * self.scale, (center.y - 12.) * self.scale);
        let is_middle = center.x == 12. || center.y == 12.;
        let across = match is_middle {
            true => (radius * self.scale).round() * 2.,
            false => (radius * self.scale * 2.).round(),
        }
        .max(2.);
        // The side that looks away from the middle, so that two circles on both sides of it are alike.
        let place = |at: f32| {
            let side = if at < 0. { -1. } else { 1. };
            if at == 0. { 0. } else { round(at + side * across / 2.) - side * across / 2. }
        };
        (Point { x: self.middle + place(x), y: self.middle + place(y) }, across / 2.)
    }

    /// A filled circle. Its size only has to look right next to the lines.
    fn dot(&self, center: Point, radius: f32) -> String {
        let more = (radius * self.scale * 2. - self.line).round().max(0.);
        round_shape(self.point(center), (self.line + more) / 2.)
    }

    fn path(&self, form: &Form) -> String {
        let mut path = String::new();
        match form {
            Form::Line { corners, closed } => self.corners(corners, *closed, &mut path),
            Form::Circle { center, radius } => {
                let (center, radius) = self.circle(*center, *radius);
                path = round_shape(center, radius);
            }
            Form::Arc { center, radius, from, to } => {
                let (center, r) = self.circle(*center, *radius);
                let at = |angle: f32| turn(center, r, angle / 360.);
                let (a, b) = (at(*from), at(*to));
                let large = u8::from(to - from > 180.);
                let _ = write!(path, "M{} {}A{r} {r} 0 {large} 1 {} {}", a.x, a.y, b.x, b.y);
            }
            Form::Curve { start, parts, closed } => {
                let start = self.point(*start);
                let _ = write!(path, "M{} {}", start.x, start.y);
                for part in parts {
                    let [a, b, c] = part.map(|point| self.point(point));
                    let _ = write!(path, "C{} {} {} {} {} {}", a.x, a.y, b.x, b.y, c.x, c.y);
                }
                if *closed {
                    path.push('Z');
                }
            }
            Form::Gear { center, radius, teeth } => {
                let center = self.point(*center);
                let (outside, inside) = (radius * self.scale, radius * self.scale * 0.79);
                let step = 1. / f32::from(*teeth);
                let corner =
                    |radius: f32, angle: f32, round: f32| Corner { at: turn(center, radius, angle), radius: round };
                let corners: Vec<_> = (0..*teeth)
                    .flat_map(|tooth| {
                        let middle = f32::from(tooth) * step - 0.25;
                        [(inside, -0.31), (outside, -0.19), (outside, 0.19), (inside, 0.31)]
                            .map(|(radius, part)| corner(radius, middle + part * step, 1.1 * self.scale))
                    })
                    .collect();
                rounded(&corners, true, &mut path);
            }
            Form::Rays { center, from, to, count } => {
                let center = self.point(*center);
                for ray in 0..*count {
                    let angle = f32::from(ray) / f32::from(*count);
                    let [a, b] = [from, to].map(|radius| turn(center, (radius * self.scale).round(), angle));
                    let _ = write!(path, "M{} {}L{} {}", a.x, a.y, b.x, b.y);
                }
            }
        }
        path
    }

    fn corners(&self, corners: &[Corner], closed: bool, path: &mut String) {
        let corners: Vec<_> = corners
            .iter()
            .map(|corner| Corner { at: self.point(corner.at), radius: corner.radius * self.scale })
            .collect();
        rounded(&corners, closed, path);
    }
}

fn round_shape(center: Point, r: f32) -> String {
    let (left, right, y) = (center.x - r, center.x + r, center.y);
    format!("M{left} {y}A{r} {r} 0 1 1 {right} {y}A{r} {r} 0 1 1 {left} {y}Z")
}

impl Form {
    pub fn is_closed(&self) -> bool {
        match self {
            Self::Line { closed, .. } | Self::Curve { closed, .. } => *closed,
            Self::Circle { .. } | Self::Gear { .. } => true,
            Self::Arc { .. } | Self::Rays { .. } => false,
        }
    }
}

/// Writes a line through these points, already in pixels, with round corners.
fn rounded(corners: &[Corner], closed: bool, path: &mut String) {
    let count = corners.len();
    let before = |number: usize| (number + count - 1) % count;
    let after = |number: usize| (number + 1) % count;
    // The direction and distance from one point to another.
    let toward = |from: usize, to: usize| {
        let (x, y) = (corners[to].at.x - corners[from].at.x, corners[to].at.y - corners[from].at.y);
        let length = x.hypot(y).max(0.001);
        (x / length, y / length, length)
    };
    let half_angle = |number: usize| {
        let ((ax, ay, _), (bx, by, _)) = (toward(number, before(number)), toward(number, after(number)));
        ((ax * bx + ay * by).clamp(-0.9999, 0.9999).acos() / 2.).tan()
    };
    // How much each corner would like to take from the lines that meet there.
    let wanted: Vec<_> = (0..count)
        .map(|number| {
            let is_end = !closed && (number == 0 || number + 1 == count);
            if is_end { 0. } else { corners[number].radius / half_angle(number) }
        })
        .collect();
    for (number, corner) in corners.iter().enumerate() {
        let (at, command) = (corner.at, if number == 0 { 'M' } else { 'L' });
        if wanted[number] <= 0. {
            let _ = write!(path, "{command}{} {}", at.x, at.y);
            continue;
        }
        let ((ax, ay, a), (bx, by, b)) = (toward(number, before(number)), toward(number, after(number)));
        // Two corners that do not both fit on a line share it by what they wanted.
        let share = |length: f32, other: usize| (length / (wanted[number] + wanted[other])).min(1.);
        let cut = wanted[number] * share(a, before(number)).min(share(b, after(number)));
        let radius = cut * half_angle(number);
        let clockwise = u8::from(ax * by - ay * bx < 0.);
        let _ = write!(
            path,
            "{command}{} {}A{radius} {radius} 0 0 {clockwise} {} {}",
            at.x + ax * cut,
            at.y + ay * cut,
            at.x + bx * cut,
            at.y + by * cut
        );
    }
    if closed {
        path.push('Z');
    }
}

/// Rounds like [`f32::round`], but does not let a tiny error decide about a half.
fn round(number: f32) -> f32 {
    (number + number.signum() * 0.001).round()
}

/// A point on a circle. `part` of a full turn goes clockwise from the right.
fn turn(center: Point, radius: f32, part: f32) -> Point {
    let (y, x) = (part * TAU).sin_cos();
    Point { x: center.x + radius * x, y: center.y + radius * y }
}
