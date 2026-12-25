//! Reads the part of SVG that is lines and shapes. `drawn` writes it again, in the colors of a theme.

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

pub(crate) const SHAPES: &[&str] = &[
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
pub(crate) const INKS: &[&str] = &["fill", "stroke", "stop-color", "color", "flood-color"];

pub(crate) const ATTRIBUTES: &[&str] = &[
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

pub(crate) fn is_elsewhere(text: &str) -> bool {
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

#[cfg(test)]
mod tests {
    use super::*;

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
}
