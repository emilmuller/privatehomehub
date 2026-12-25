//! The part of SVG that is lines and shapes.

use std::{collections::BTreeMap, sync::LazyLock};

use hub_protocol::design::{Amount, Drawing, During, Ink, Shape};
use jiff::Timestamp;
use kurbo::Shape as _;
use serde_json::Value;

use crate::{
    classes::Turn,
    look::{Display, Look},
    read::Reader,
    values::{color, exact_times, points, split},
};

/// All words and numbers of one drawing together.
const LARGEST: usize = 200_000;
const DEEPEST: usize = 24;

const SHAPES: &[&str] = &[
    "g",
    "path",
    "circle",
    "ellipse",
    "rect",
    "line",
    "polyline",
    "polygon",
    "text",
    "tspan",
    "defs",
    "linearGradient",
    "radialGradient",
    "stop",
    "clipPath",
    "mask",
    "pattern",
    "marker",
    "use",
    "symbol",
    "filter",
    "feGaussianBlur",
    "feOffset",
    "feMerge",
    "feMergeNode",
    "feBlend",
    "feColorMatrix",
    "feComposite",
    "feFlood",
    "feDropShadow",
    "feTurbulence",
    "feDisplacementMap",
];

/// Those that say which color something has. An app gives them the ones of its theme.
const INKS: &[&str] = &["fill", "stroke", "stop-color", "color", "flood-color"];

const ATTRIBUTES: &[&str] = &[
    "id",
    "d",
    "x",
    "y",
    "x1",
    "y1",
    "x2",
    "y2",
    "cx",
    "cy",
    "r",
    "rx",
    "ry",
    "fx",
    "fy",
    "width",
    "height",
    "points",
    "transform",
    "opacity",
    "fill",
    "stroke",
    "fill-opacity",
    "stroke-opacity",
    "fill-rule",
    "clip-rule",
    "stroke-width",
    "stroke-linecap",
    "stroke-linejoin",
    "stroke-dasharray",
    "stroke-dashoffset",
    "stroke-miterlimit",
    "color",
    "offset",
    "stop-color",
    "stop-opacity",
    "gradientUnits",
    "gradientTransform",
    "spreadMethod",
    "clip-path",
    "clipPathUnits",
    "mask",
    "maskUnits",
    "maskContentUnits",
    "patternUnits",
    "patternContentUnits",
    "patternTransform",
    "viewBox",
    "refX",
    "refY",
    "markerWidth",
    "markerHeight",
    "markerUnits",
    "orient",
    "marker-start",
    "marker-mid",
    "marker-end",
    "href",
    "filter",
    "filterUnits",
    "primitiveUnits",
    "stdDeviation",
    "in",
    "in2",
    "result",
    "dx",
    "dy",
    "mode",
    "type",
    "values",
    "operator",
    "k1",
    "k2",
    "k3",
    "k4",
    "flood-color",
    "flood-opacity",
    "baseFrequency",
    "numOctaves",
    "seed",
    "scale",
    "xChannelSelector",
    "yChannelSelector",
    "text-anchor",
    "dominant-baseline",
    "font-size",
    "font-weight",
    "font-style",
    "letter-spacing",
    "rotate",
    "textLength",
    "lengthAdjust",
    "paint-order",
    "vector-effect",
    "mix-blend-mode",
    "display",
    "preserveAspectRatio",
    "shape-rendering",
    "pathLength",
];

static LOWER: LazyLock<BTreeMap<String, &'static str>> =
    LazyLock::new(|| SHAPES.iter().chain(ATTRIBUTES).map(|name| (name.to_lowercase(), *name)).collect());

/// Whether it belongs to SVG, although it is written like an element that somebody saved.
pub fn is_shape(tag: &str) -> bool {
    LOWER.contains_key(&tag.to_lowercase()) || tag == "font-face" || tag.starts_with("fe-")
}

/// The name as SVG writes it. In HTML it does not matter which letters are large.
fn exact(name: &str) -> Option<&'static str> {
    LOWER.get(&name.to_lowercase()).copied()
}

/// Reads a whole `<svg>`. `look` is what its classes say.
pub fn drawing(reader: &mut Reader, value: &Value, look: &Look) -> Result<Drawing, String> {
    if value.to_string().len() > LARGEST {
        return Err("The <svg> is too large. Draw it with fewer shapes".into());
    }
    let attrs = &value["attrs"];
    let of = |name: &str| ["", "x"].iter().find_map(|_| attrs[name].as_str());
    let view = of("viewBox").or(of("viewbox")).map(|view| {
        let numbers = split(view, |letter| letter == ',' || letter.is_whitespace());
        numbers.iter().filter_map(|number| number.parse::<f32>().ok()).collect::<Vec<_>>()
    });
    let view = match view.as_deref() {
        Some([x, y, width, height]) if *width > 0. && *height > 0. => [*x, *y, *width, *height],
        Some(_) => return Err("The viewBox of an <svg> has to be four numbers, such as \"0 0 100 40\"".into()),
        None => {
            let size = |name: &str| of(name).and_then(points).filter(|size| *size > 0.);
            [0., 0., size("width").unwrap_or(100.), size("height").unwrap_or(100.)]
        }
    };
    let mut all = BTreeMap::new();
    for (name, given) in attrs.as_object().into_iter().flatten() {
        let is_place =
            ["width", "height", "viewBox", "viewbox", "class", "className", "style", "xmlns", "preserveAspectRatio"];
        if let (Some(name), Some(text)) = (exact(name), given.as_str())
            && !is_place.contains(&name)
        {
            with(reader, &mut all, name, text)?;
        }
    }
    dressed(look, &mut all);
    let mut shapes = Vec::new();
    for inside in value["inside"].as_array().into_iter().flatten() {
        shapes.extend(shape(reader, inside, false, 0)?);
    }
    Ok(Drawing { view, stretch: false, all, shapes })
}

fn shape(reader: &mut Reader, value: &Value, in_text: bool, depth: usize) -> Result<Option<Shape>, String> {
    if depth > DEEPEST {
        return Err("The shapes of an <svg> are too deep in each other".into());
    }
    if let Some(text) = value.as_str() {
        let is_words = in_text && !text.trim().is_empty();
        return Ok(is_words.then(|| Shape {
            kind: "tspan".into(),
            text: text.replace(['\n', '\t'], " "),
            ..Shape::default()
        }));
    }
    if let Some(live) = value.get("live") {
        let live = reader.live(live)?;
        let (text, _) = live.now(Timestamp::now());
        return Ok(in_text.then(|| Shape { kind: "tspan".into(), text, live: Some(live), ..Shape::default() }));
    }
    let Some(tag) = value["tag"].as_str() else {
        reader.doubt("Only shapes and text can be in an <svg>. Put a ready-made part next to it");
        return Ok(None);
    };
    let Some(kind) = exact(tag).filter(|name| SHAPES.contains(name)) else {
        reader.doubt(match tag {
            "title" | "desc" => return Ok(None),
            "animate" | "animateTransform" | "animateMotion" | "set" => format!(
                "<{tag}> does nothing here. What changes with the data moves by itself. Use during(from, until, first, last) \
                 for what moves with the time"
            ),
            "image" | "foreignObject" | "style" | "script" => format!("<{tag}> cannot be in an <svg> here"),
            _ => format!("<{tag}> does nothing in an <svg>"),
        });
        return Ok(None);
    };
    let mut look =
        reader.look(&serde_json::json!({ "tag": "svg", "attrs": only_look(&value["attrs"]) }), Turn::default())?;
    if look.display == Display::None {
        return Ok(None);
    }
    look.finish();
    let mut shape =
        Shape { kind: kind.into(), press: reader.press(value)?, about: look.node.about.take(), ..Shape::default() };
    for (name, given) in value["attrs"].as_object().into_iter().flatten() {
        let name = if name == "xlink:href" { "href" } else { name.as_str() };
        match (exact(name).filter(|name| ATTRIBUTES.contains(name)), given) {
            (Some(name), Value::String(text)) => with(reader, &mut shape.with, name, text)?,
            _ if LOOKS.contains(&name) || name.starts_with("aria-") || name.starts_with("data-") => {}
            _ => reader.doubt(format!("{name}=… does nothing on <{tag}>")),
        }
    }
    dressed(&look, &mut shape.with);
    counted(kind, &mut shape.with);
    let is_text = matches!(kind, "text" | "tspan");
    for inside in value["inside"].as_array().into_iter().flatten() {
        if inside["tag"] == "title" {
            shape.about = inside["inside"][0].as_str().map(str::to_owned);
        } else {
            shape.inside.extend(self::shape(reader, inside, is_text, depth + 1)?);
        }
    }
    Ok(Some(shape))
}

/// What a shape has in common with every other element.
const LOOKS: &[&str] =
    &["class", "className", "style", "title", "about", "press", "onclick", "onClick", "key", "role", "font-family"];

fn only_look(attrs: &Value) -> Value {
    let attrs = attrs.as_object().into_iter().flatten();
    Value::Object(
        attrs.filter(|(name, _)| LOOKS[..5].contains(&name.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect(),
    )
}

/// Keeps one attribute, if there is nothing in it that points outside.
fn with(reader: &mut Reader, all: &mut BTreeMap<String, String>, name: &str, text: &str) -> Result<(), String> {
    let text = exact_times(text.trim(), reader.zone)?;
    if name == "href" && !text.starts_with('#') || is_elsewhere(&text) {
        reader.doubt(format!("{name}=“{text}” can only point to something in the same <svg>, such as #shade"));
        return Ok(());
    }
    let text = if INKS.contains(&name) && !text.starts_with("url(") && text != "none" {
        match color(&text) {
            Some(ink) => ink.to_string(),
            None => {
                reader.doubt(format!("“{text}” is no color for {name}"));
                return Ok(());
            }
        }
    } else {
        text
    };
    all.insert(name.to_owned(), text);
    Ok(())
}

/// A line can say how long it is, so that its dashes are counted in shares of that. Nothing that paints it knows this, so
/// they are counted in its real length here.
fn counted(kind: &str, with: &mut BTreeMap<String, String>) {
    let Some(said) = with.remove("pathLength").and_then(|said| said.parse::<f64>().ok()).filter(|said| *said > 0.)
    else {
        return;
    };
    let number = |name: &str| with.get(name).and_then(|value| points(value)).map_or(0., f64::from);
    let is = match kind {
        "circle" => std::f64::consts::TAU * number("r"),
        "ellipse" => kurbo::Ellipse::new((0., 0.), (number("rx"), number("ry")), 0.).perimeter(0.1),
        "line" => (number("x2") - number("x1")).hypot(number("y2") - number("y1")),
        "path" => {
            let path = with.get("d").and_then(|path| kurbo::BezPath::from_svg(path).ok()).unwrap_or_default();
            path.perimeter(0.1)
        }
        _ => 0.,
    };
    if is <= 0. {
        return;
    }
    let by = (is / said) as f32;
    for name in ["stroke-dasharray", "stroke-dashoffset"] {
        let Some(value) = with.get_mut(name) else { continue };
        let each = split(value, |letter| letter == ',' || letter.is_whitespace()).into_iter().map(|one| {
            match one.parse::<Amount>() {
                Ok(Amount::Always(number)) => (number * by).to_string(),
                Ok(Amount::During(during)) => {
                    During { first: during.first * by, last: during.last * by, ..during }.to_string()
                }
                Err(()) => one.to_owned(),
            }
        });
        *value = each.collect::<Vec<_>>().join(" ");
    }
}

fn is_elsewhere(text: &str) -> bool {
    text.split("url(").skip(1).any(|rest| !rest.trim_start_matches([' ', '"', '\'']).starts_with('#'))
}

/// What the classes and the style of a shape say.
fn dressed(look: &Look, all: &mut BTreeMap<String, String>) {
    let mut say = |name: &str, value: Option<String>| {
        if let Some(value) = value {
            all.insert(name.to_owned(), value);
        }
    };
    let ink = |ink: Option<Ink>| ink.map(|ink| ink.to_string());
    let node = &look.node;
    say("color", ink(node.paint.color));
    say("fill", ink(look.fill));
    say("stroke", ink(look.stroke));
    say("stroke-width", look.stroke_width.map(|width| width.to_string()));
    say("opacity", node.paint.opacity.map(|opacity| opacity.to_string()));
    say("font-size", node.text.size.map(|size| size.to_string()));
    say("font-weight", node.text.weight.map(|weight| weight.to_string()));
    say("font-style", node.text.italic.map(|is| if is { "italic" } else { "normal" }.into()));
    if node.turned != 0. && !all.contains_key("transform") {
        all.insert("transform".into(), format!("rotate({})", node.turned));
    }
}

/// How SVG says the same, for whatever draws it, in a picture of this size. `ink` says how a color looks in the end,
/// and gets whether it is one of words. Shapes that do something get an id, see [`Drawn::spots`].
pub fn svg<'d>(
    drawing: &'d Drawing,
    size: Option<[f32; 2]>,
    now: Timestamp,
    turned: f32,
    ink: &dyn Fn(Ink, bool) -> String,
) -> Drawn<'d> {
    let [x, y, width, height] = drawing.view;
    let mut drawn = Drawn { svg: String::with_capacity(1024), changes: u64::MAX, spots: Vec::new() };
    let ratio = if drawing.stretch { " preserveAspectRatio=\"none\"" } else { "" };
    drawn
        .svg
        .push_str(&format!("<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"{x} {y} {width} {height}\"{ratio}"));
    if let Some([width, height]) = size {
        drawn.svg.push_str(&format!(" width=\"{width}\" height=\"{height}\""));
    }
    let same = Ink { tone: hub_protocol::design::Tone::Same, opacity: 1. };
    if !drawing.all.contains_key("color") {
        drawn.with("color", &ink(same, false));
    }
    if !drawing.all.contains_key("fill") {
        drawn.with("fill", "currentColor");
    }
    drawn.all(&drawing.all, now, &|given| ink(given, false));
    drawn.svg.push('>');
    if turned != 0. {
        let (middle, center) = (x + width / 2., y + height / 2.);
        drawn.svg.push_str(&format!("<g transform=\"rotate({turned} {middle} {center})\">"));
    }
    drawing.shapes.iter().for_each(|shape| drawn.shape(shape, now, ink));
    drawn.svg.push_str(if turned != 0. { "</g></svg>" } else { "</svg>" });
    drawn
}

pub struct Drawn<'d> {
    pub svg: String,
    /// The shapes that can be pressed or have something to say, by their ids.
    pub spots: Vec<(String, &'d Shape)>,
    /// In how many milliseconds it can look different, because something in it moves with the time.
    pub changes: u64,
}

impl<'d> Drawn<'d> {
    fn with(&mut self, name: &str, value: &str) {
        self.svg.push_str(&format!(" {name}=\"{}\"", escaped(value)));
    }

    fn all(&mut self, all: &BTreeMap<String, String>, now: Timestamp, ink: &dyn Fn(Ink) -> String) {
        for (name, value) in all {
            // The hub has looked at this before. It can also come from the hub of somebody else, though.
            let points_inside = name != "href" || value.starts_with('#');
            if !ATTRIBUTES.contains(&name.as_str()) || !points_inside || is_elsewhere(value) {
                continue;
            }
            match value.parse::<Ink>() {
                Ok(given) if INKS.contains(&name.as_str()) => self.with(name, &ink(given)),
                _ => {
                    let (value, changes) = hub_protocol::design::right_now(value, now);
                    self.changes = self.changes.min(changes);
                    self.with(name, &value);
                }
            }
        }
    }

    fn shape(&mut self, shape: &'d Shape, now: Timestamp, ink: &dyn Fn(Ink, bool) -> String) {
        if !SHAPES.contains(&shape.kind.as_str()) {
            return;
        }
        self.svg.push('<');
        self.svg.push_str(&shape.kind);
        if shape.press.is_some() || shape.about.is_some() {
            let id = shape.with.get("id").cloned().unwrap_or_else(|| format!("spot-{}", self.spots.len()));
            if !shape.with.contains_key("id") {
                self.with("id", &id);
            }
            self.spots.push((id, shape));
        }
        let is_words = matches!(shape.kind.as_str(), "text" | "tspan");
        self.all(&shape.with, now, &|given| ink(given, is_words));
        self.svg.push('>');
        match &shape.live {
            Some(live) => {
                let (text, changes) = live.now(now);
                self.changes = self.changes.min(changes);
                self.svg.push_str(&escaped(&text));
            }
            None => self.svg.push_str(&escaped(&shape.text)),
        }
        shape.inside.iter().for_each(|shape| self.shape(shape, now, ink));
        self.svg.push_str(&format!("</{}>", shape.kind));
    }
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
        let drawn = svg(&drawing, None, Timestamp::from_millisecond(500).unwrap(), 0., &|_, _| "red".into());
        for bad in ["passwd", "http://x", "script", "a < b"] {
            assert!(!drawn.svg.contains(bad), "{}", drawn.svg);
        }
        assert!(drawn.svg.contains("r=\"4\"") && drawn.changes == 25, "{}", drawn.changes);
    }

    #[test]
    fn dashes_are_counted_in_shares_of_a_line() {
        let mut ring: BTreeMap<String, String> = [
            ("r", "10"),
            ("pathLength", "100"),
            ("stroke-dasharray", "25 100"),
            ("stroke-dashoffset", "during(0,9,0,100)"),
        ]
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .into();
        counted("circle", &mut ring);
        let dashes: Vec<f32> = ring["stroke-dasharray"].split(' ').map(|dash| dash.parse().unwrap()).collect();
        assert!((dashes[0] - 15.708).abs() < 0.01 && (dashes[1] - 62.832).abs() < 0.01, "{dashes:?}");
        assert!(ring["stroke-dashoffset"].starts_with("during(0,9,0,62.8") && !ring.contains_key("pathLength"));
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
