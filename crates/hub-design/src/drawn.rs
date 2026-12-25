//! Writes a drawing as SVG, the way it looks in a theme.

use std::collections::BTreeMap;

use hub_protocol::design::{Drawing, Fill, Ink, Paint, Role, Shape, Stop, Tone, right_now};
use jiff::Timestamp;
use kurbo::{Affine, BezPath, Point, Shape as _};

use crate::{
    Rgba, Scheme, Surface, Use,
    shapes::{ATTRIBUTES, INKS, SHAPES, is_elsewhere},
    values::{points, split},
};

/// What a drawing gets from the place where it is.
pub struct Around<'a> {
    pub scheme: &'a Scheme,
    pub on: &'a Surface,
    /// The color of what does not have one.
    pub ink: Rgba,
    /// The font of its words, as CSS writes it.
    pub font: &'a str,
    /// The id of the shape that the pointer is over, see [`Drawn::spots`].
    pub pointed: Option<&'a str>,
}

pub struct Drawn<'d> {
    pub svg: String,
    /// The shapes that can be pressed or have something to say, by their ids.
    pub spots: Vec<(String, &'d Shape)>,
    /// In how many milliseconds it can look different, because something in it moves with the time.
    pub changes: u64,
}

/// The drawing in a picture of this size. Shapes that do something get an id, see [`Drawn::spots`].
pub fn svg<'d>(
    drawing: &'d Drawing,
    size: Option<[f32; 2]>,
    now: Timestamp,
    turned: f32,
    around: &Around<'_>,
) -> Drawn<'d> {
    let [x, y, width, height] = drawing.view;
    let mut writer = Writer {
        drawn: Drawn { svg: String::with_capacity(1024), changes: u64::MAX, spots: Vec::new() },
        now,
        around,
        drawing,
        has_words: drawing.shapes.iter().any(has_words),
        areas: Vec::new(),
    };
    writer.push(&format!("<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"{x} {y} {width} {height}\""));
    if drawing.stretch {
        writer.with("preserveAspectRatio", "none");
    }
    if let Some([width, height]) = size {
        writer.push(&format!(" width=\"{width}\" height=\"{height}\""));
    }
    writer.with("font-family", around.font);
    if !drawing.all.contains_key("color") {
        writer.with("color", &around.ink.to_string());
    }
    if !drawing.all.contains_key("fill") {
        writer.with("fill", "currentColor");
    }
    let pen = Pen::default().within(&drawing.all, now);
    writer.all(&drawing.all);
    writer.push(">");
    if turned != 0. {
        let (middle, center) = (x + width / 2., y + height / 2.);
        writer.push(&format!("<g transform=\"rotate({turned} {middle} {center})\">"));
    }
    drawing.shapes.iter().for_each(|shape| writer.shape(shape, &pen));
    writer.push(if turned != 0. { "</g></svg>" } else { "</svg>" });
    writer.drawn
}

fn has_words(shape: &Shape) -> bool {
    shape.kind == "text" || shape.inside.iter().any(has_words)
}

/// What a shape has from those around it.
#[derive(Clone)]
struct Pen<'d> {
    fill: Option<&'d str>,
    opacity: f32,
    size: f32,
    anchor: &'d str,
    baseline: &'d str,
    /// Where it is in the whole drawing.
    at: Affine,
    /// What the line of words around it stands on.
    on: Option<Surface>,
}

impl Default for Pen<'_> {
    fn default() -> Self {
        Self { fill: None, opacity: 1., size: 16., anchor: "start", baseline: "auto", at: Affine::IDENTITY, on: None }
    }
}

impl<'d> Pen<'d> {
    fn within(&self, with: &'d BTreeMap<String, String>, now: Timestamp) -> Self {
        let mut pen = self.clone();
        let text = |name: &str| with.get(name).map(String::as_str);
        let number = |name: &str| text(name).and_then(|value| points(&right_now(value, now).0));
        pen.fill = text("fill").or(pen.fill);
        pen.size = number("font-size").unwrap_or(pen.size);
        pen.anchor = text("text-anchor").unwrap_or(pen.anchor);
        pen.baseline = text("dominant-baseline").unwrap_or(pen.baseline);
        for name in ["opacity", "fill-opacity"] {
            pen.opacity *= number(name).unwrap_or(1.);
        }
        if let Some(transform) = text("transform") {
            pen.at *= moved(&right_now(transform, now).0);
        }
        pen
    }
}

struct Writer<'d, 'a> {
    drawn: Drawn<'d>,
    now: Timestamp,
    around: &'a Around<'a>,
    drawing: &'d Drawing,
    has_words: bool,
    /// Everything that was filled so far, and what it looks like to words on it.
    areas: Vec<(BezPath, Surface)>,
}

impl<'d> Writer<'d, '_> {
    fn push(&mut self, text: &str) {
        self.drawn.svg.push_str(text);
    }

    fn with(&mut self, name: &str, value: &str) {
        self.push(&format!(" {name}=\"{}\"", escaped(value)));
    }

    /// The color of a line or a shape.
    fn ink(&self, ink: Ink) -> Rgba {
        match ink.tone {
            Tone::Same => self.around.ink.faded(ink.opacity),
            _ => self.around.scheme.paint(ink, Use::Shape, self.around.on),
        }
    }

    fn all(&mut self, all: &BTreeMap<String, String>) {
        for (name, value) in all {
            // The hub has looked at this before. It can also come from the hub of somebody else, though.
            let points_inside = name != "href" || value.starts_with('#');
            if !ATTRIBUTES.contains(&name.as_str()) || !points_inside || is_elsewhere(value) {
                continue;
            }
            match value.parse::<Ink>() {
                Ok(given) if INKS.contains(&name.as_str()) => {
                    let color = self.ink(given).to_string();
                    self.with(name, &color);
                }
                _ => {
                    let (value, changes) = right_now(value, self.now);
                    self.drawn.changes = self.drawn.changes.min(changes);
                    self.with(name, &value);
                }
            }
        }
    }

    fn shape(&mut self, shape: &'d Shape, pen: &Pen<'d>) {
        if !SHAPES.contains(&shape.kind.as_str()) {
            return;
        }
        let mut pen = pen.within(&shape.with, self.now);
        let mut fades = None;
        self.push("<");
        self.push(&shape.kind);
        if shape.press.is_some() || shape.about.is_some() {
            let id = shape.with.get("id").cloned().unwrap_or_else(|| format!("spot-{}", self.drawn.spots.len()));
            if !shape.with.contains_key("id") {
                self.with("id", &id);
            }
            fades = shape.press.is_some().then(|| self.around.pointed == Some(&id));
            self.drawn.spots.push((id, shape));
        }
        self.all(&shape.with);
        if let Some(is_pointed) = fades {
            // Also written when it is not, so that it can change smoothly.
            let own = self.number(shape, "opacity").unwrap_or(1.);
            self.replace("opacity", &(if is_pointed { own * 0.8 } else { own }).to_string());
        }
        let is_line = shape.kind == "text";
        if is_line {
            pen.on = Some(self.behind(self.middle(shape, &pen)));
        }
        if (is_line || shape.kind == "tspan" && shape.with.contains_key("fill"))
            && let Some(color) = self.color_of_words(&pen)
        {
            // It comes after the one that a shape would have, and takes its place.
            self.replace("fill", &color.to_string());
        }
        self.push(">");
        match &shape.live {
            Some(live) => {
                let (text, changes) = live.now(self.now);
                self.drawn.changes = self.drawn.changes.min(changes);
                self.push(&escaped(&text));
            }
            None => self.push(&escaped(&shape.text)),
        }
        if self.has_words {
            self.areas.extend(self.area(shape, &pen));
        }
        // What is only there to be used elsewhere is nowhere by itself.
        let is_there = !matches!(shape.kind.as_str(), "defs" | "clipPath" | "mask" | "pattern" | "symbol" | "marker");
        let before = self.areas.len();
        shape.inside.iter().for_each(|shape| self.shape(shape, &pen));
        if !is_there {
            self.areas.truncate(before);
        }
        self.push(&format!("</{}>", shape.kind));
    }

    /// Sets an attribute of the shape that is being written, which may have been written before.
    fn replace(&mut self, name: &str, value: &str) {
        let svg = &mut self.drawn.svg;
        let tag = svg.rfind('<').unwrap_or(0);
        let begin = format!(" {name}=\"");
        if let Some(from) = svg[tag..].find(&begin).map(|at| tag + at + begin.len())
            && let Some(length) = svg[from..].find('"')
        {
            svg.replace_range(from..from + length, value);
        } else {
            self.with(name, value);
        }
    }

    /// Where a line of words is, in the whole drawing.
    fn middle(&self, shape: &Shape, pen: &Pen) -> Point {
        let number = |name: &str| f64::from(self.number(shape, name).unwrap_or(0.));
        let size = f64::from(pen.size);
        let across = match pen.anchor {
            "middle" => 0.,
            "end" => -0.3 * size,
            _ => 0.3 * size,
        };
        let down = match pen.baseline {
            "middle" | "central" => 0.,
            "hanging" | "text-before-edge" => 0.4 * size,
            _ => -0.35 * size,
        };
        pen.at * Point::new(number("x") + number("dx") + across, number("y") + number("dy") + down)
    }

    fn number(&self, shape: &Shape, name: &str) -> Option<f32> {
        points(&right_now(shape.with.get(name)?, self.now).0)
    }

    fn behind(&self, at: Point) -> Surface {
        let area = self.areas.iter().rev().find(|(path, _)| path.contains(at));
        area.map_or(*self.around.on, |(_, surface)| *surface)
    }

    /// Words have to be read on whatever shape they stand on. None if they are filled with something else than a color.
    fn color_of_words(&self, pen: &Pen) -> Option<Rgba> {
        let on = pen.on.unwrap_or(*self.around.on);
        let ink = match pen.fill {
            None | Some("currentColor") => Ink { tone: Tone::Same, opacity: 1. },
            Some(given) => given.parse().ok()?,
        };
        Some(match ink.tone {
            Tone::Same if on == *self.around.on => self.around.ink.faded(ink.opacity),
            Tone::Same => {
                self.around.scheme.paint(Ink { opacity: ink.opacity, ..Ink::role(Role::Text) }, Use::LargeWords, &on)
            }
            _ => self.around.scheme.paint(ink, Use::LargeWords, &on),
        })
    }

    /// What a shape fills.
    fn area(&self, shape: &Shape, pen: &Pen) -> Option<(BezPath, Surface)> {
        let number = |name: &str| f64::from(self.number(shape, name).unwrap_or(0.));
        const NEAR: f64 = 0.5;
        let path = match shape.kind.as_str() {
            "circle" => kurbo::Circle::new((number("cx"), number("cy")), number("r")).to_path(NEAR),
            "ellipse" => {
                kurbo::Ellipse::new((number("cx"), number("cy")), (number("rx"), number("ry")), 0.).to_path(NEAR)
            }
            "rect" => {
                let (x, y) = (number("x"), number("y"));
                kurbo::Rect::new(x, y, x + number("width"), y + number("height")).to_path(NEAR)
            }
            "path" => BezPath::from_svg(&right_now(shape.with.get("d")?, self.now).0).ok()?,
            "polygon" => BezPath::from_svg(&format!("M{}Z", right_now(shape.with.get("points")?, self.now).0)).ok()?,
            _ => return None,
        };
        let path = pen.at * path;
        let on = self.behind(path.bounding_box().center());
        let surface = match pen.fill {
            Some("none" | "transparent") => return None,
            Some(url) if url.starts_with("url(") => {
                let id = url.trim_start_matches("url(").trim_matches([' ', '"', '\'', ')', '#']);
                let stops = stops(find(&self.drawing.shapes, id)?, pen.opacity);
                self.around
                    .scheme
                    .behind(&Paint { back: Some(Fill::Line { angle: 0., stops }), ..Paint::default() }, &on)
            }
            given => {
                let ink = given.and_then(|given| given.parse().ok()).unwrap_or(Ink { tone: Tone::Same, opacity: 1. });
                let ink = Ink { opacity: ink.opacity * pen.opacity, ..ink };
                match ink.tone {
                    Tone::Same => {
                        let color = self.around.ink.faded(ink.opacity).over(on.color);
                        Surface { color, own: ink.opacity >= 0.35 || on.own, unknown: false }
                    }
                    _ => self.around.scheme.shape(ink, &on),
                }
            }
        };
        Some((path, surface))
    }
}

/// The shape with this id.
fn find<'d>(shapes: &'d [Shape], id: &str) -> Option<&'d Shape> {
    shapes.iter().find_map(|shape| {
        let is_it = shape.with.get("id").is_some_and(|own| own == id);
        if is_it { Some(shape) } else { find(&shape.inside, id) }
    })
}

/// The colors of a gradient.
fn stops(gradient: &Shape, opacity: f32) -> Vec<Stop> {
    let each = gradient.inside.iter().filter_map(|stop| {
        let ink: Ink = stop.with.get("stop-color")?.parse().ok()?;
        let own = stop.with.get("stop-opacity").and_then(|own| own.parse::<f32>().ok()).unwrap_or(1.);
        Some(Stop { ink: Ink { opacity: ink.opacity * own * opacity, ..ink }, at: 0. })
    });
    each.collect()
}

/// What `transform` says, as far as it is about places.
fn moved(transform: &str) -> Affine {
    let mut all = Affine::IDENTITY;
    for one in transform.split(')') {
        let Some((name, given)) = one.split_once('(') else { continue };
        let given: Vec<f64> = split(given, |letter| letter == ',' || letter.is_whitespace())
            .into_iter()
            .filter_map(|number| number.trim_end_matches("deg").trim_end_matches("px").parse().ok())
            .collect();
        all *= match (name.trim_matches([' ', ',']), &given[..]) {
            ("translate", [x]) => Affine::translate((*x, 0.)),
            ("translate", [x, y]) => Affine::translate((*x, *y)),
            ("scale", [both]) => Affine::scale(*both),
            ("scale", [x, y]) => Affine::scale_non_uniform(*x, *y),
            ("rotate", [angle]) => Affine::rotate(angle.to_radians()),
            ("rotate", [angle, x, y]) => Affine::rotate_about(angle.to_radians(), Point::new(*x, *y)),
            ("matrix", [a, b, c, d, e, f]) => Affine::new([*a, *b, *c, *d, *e, *f]),
            _ => Affine::IDENTITY,
        };
    }
    all
}

fn escaped(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// A drawing on its way from one to another: every number is somewhere in between. None if they differ in more than
/// numbers. Both are written by [`svg`].
pub fn between(from: &str, to: &str, share: f32) -> Option<String> {
    let mut told = String::with_capacity(to.len() + to.len() / 4);
    let (mut from, mut to) = (from, to);
    // Words stay what they are, so only what is between < and > counts.
    let mut in_tag = false;
    while !to.is_empty() {
        let end = |text: &str| text.find(if in_tag { '>' } else { '<' }).unwrap_or(text.len());
        let (old, new) = (&from[..end(from)], &to[..end(to)]);
        if in_tag {
            numbers_between(old, new, share, &mut told)?;
        } else {
            told.push_str(new);
        }
        let edge = |text: &str, at: usize| text.get(at..at + 1).map(str::to_owned);
        if edge(from, old.len()) != edge(to, new.len()) {
            return None;
        }
        told.push_str(to.get(new.len()..new.len() + 1).unwrap_or_default());
        from = from.get(old.len() + 1..).unwrap_or_default();
        to = to.get(new.len() + 1..).unwrap_or_default();
        in_tag = !in_tag;
    }
    from.is_empty().then_some(told)
}

fn numbers_between(from: &str, to: &str, share: f32, told: &mut String) -> Option<()> {
    if from == to {
        told.push_str(to);
        return Some(());
    }
    let (mut from, mut to) = (from, to);
    loop {
        let (old, new) = (next_number(from), next_number(to));
        let (Some((a, a_end)), Some((b, b_end))) = (old, new) else {
            told.push_str(to);
            return (old.is_none() && new.is_none() && from == to).then_some(());
        };
        if from[..a] != to[..b] {
            return None;
        }
        told.push_str(&to[..b]);
        let (old, new) = (from[a..a_end].parse::<f32>().ok()?, to[b..b_end].parse::<f32>().ok()?);
        if old == new {
            told.push_str(&to[b..b_end]);
        } else {
            // Two numbers can stand right next to each other, such as `10-5`.
            if told.ends_with(|letter: char| letter.is_ascii_digit()) {
                told.push(' ');
            }
            told.push_str(&format!("{:.3}", old + (new - old) * share));
        }
        (from, to) = (&from[a_end..], &to[b_end..]);
    }
}

/// Where the next number is.
fn next_number(text: &str) -> Option<(usize, usize)> {
    let is_part = |letter: char| letter.is_ascii_digit() || matches!(letter, '.' | '-' | '+');
    let bytes = text.as_bytes();
    let mut start = 0;
    loop {
        start += text[start..].find(is_part)?;
        let mut end = start + 1;
        let mut has_point = bytes[start] == b'.';
        while let Some(letter) = bytes.get(end).map(|byte| *byte as char)
            && (letter.is_ascii_digit() || letter == '.' && !has_point)
        {
            has_point |= letter == '.';
            end += 1;
        }
        // The `-` in `stroke-width` is none.
        if text[start..end].parse::<f32>().is_ok() {
            return Some((start, end));
        }
        start = end;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn around(scheme: &Scheme) -> Around<'_> {
        // Both live as long as the theme.
        let on = Box::leak(Box::new(Surface::theme(scheme.card)));
        Around { scheme, on, ink: scheme.text, font: "Onest", pointed: None }
    }

    #[test]
    fn words_are_read_on_the_shape_they_stand_on() {
        let shape = |kind: &str, with: &[(&str, &str)], inside: Vec<Shape>| Shape {
            kind: kind.into(),
            with: with.iter().map(|(name, value)| ((*name).to_owned(), (*value).to_owned())).collect(),
            inside,
            ..Shape::default()
        };
        let name = |fill: &str| shape("text", &[("y", "4"), ("text-anchor", "middle"), ("fill", fill)], vec![]);
        let seat = |at: &str, color: &str| {
            let circle = shape("circle", &[("r", "22"), ("fill", color)], vec![]);
            shape("g", &[("transform", at)], vec![circle, name("white")])
        };
        let shapes = vec![
            seat("translate(50 50)", "violet-500"),
            seat("translate(150 50)", "amber-300"),
            shape("g", &[("transform", "translate(250 50)")], vec![name("white")]),
        ];
        let drawing = Drawing { view: [0., 0., 300., 100.], shapes, ..Drawing::default() };
        let scheme = Scheme::usual(false);
        let drawn = svg(&drawing, None, Timestamp::UNIX_EPOCH, 0., &around(&scheme));
        let fills: Vec<&str> = drawn
            .svg
            .split("<text")
            .skip(1)
            .map(|text| text.split("fill=\"").nth(1).and_then(|rest| rest.split('"').next()).unwrap())
            .collect();
        assert_eq!(fills[0], "rgba(255,255,255,1.000)");
        assert!(fills[1].starts_with("rgba(") && fills[1..].iter().all(|fill| *fill != fills[0]), "{fills:?}");
        assert_eq!(drawn.svg.matches(" fill=").count(), 6, "{}", drawn.svg);
    }

    #[test]
    fn a_drawing_never_points_outside() {
        let shape = |kind: &str, name: &str, value: &str| Shape {
            kind: kind.into(),
            with: [(name.to_owned(), value.to_owned())].into(),
            text: "a < b".into(),
            ..Shape::default()
        };
        let shapes = vec![
            shape("image", "href", "file:///etc/passwd"),
            shape("use", "href", "file:///etc/passwd"),
            shape("text", "fill", "url(http://x)"),
            shape("rect", "onload\"><script", "x"),
            shape("circle", "r", "during(0,1000,0,8)"),
        ];
        let drawing = Drawing { view: [0., 0., 9., 9.], shapes, ..Drawing::default() };
        let drawn = svg(&drawing, None, Timestamp::from_millisecond(500).unwrap(), 0., &around(&Scheme::usual(false)));
        for bad in ["passwd", "http://x", "script", "a < b"] {
            assert!(!drawn.svg.contains(bad), "{}", drawn.svg);
        }
        assert!(drawn.svg.contains("r=\"4\"") && drawn.changes == 25, "{}", drawn.changes);
    }

    #[test]
    fn a_drawing_goes_from_one_to_another() {
        let ring = |dash: &str, words: &str| {
            format!(
                "<svg viewBox=\"0 0 9 9\"><circle id=\"a1\" stroke-dasharray=\"{dash} 9\" x1=\"2\"/><text>{words}</text></svg>"
            )
        };
        assert_eq!(between(&ring("0", "1"), &ring("5", "20"), 0.5).unwrap(), ring("2.500", "20"));
        let path = |d: &str| format!("<path d=\"{d}\"/>");
        assert_eq!(between(&path("M10-5L.5.5"), &path("M20-7L.5.5"), 0.5).unwrap(), path("M15.000 -6.000L.5.5"));
        assert!(between(&path("M1 2"), &path("M1 2L3 4"), 0.5).is_none());
        assert!(between(&path("M1 2"), "<path d=\"M1 2\"/><g></g>", 0.5).is_none());
    }
}
