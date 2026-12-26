//! A chart, close enough to see how much room it takes and what stands out next to it. `chart.rs` in the app has the real
//! one, with everything that moves and that somebody can point at.

use std::fmt::Write;

use hub_design::{number, slopes, steps};
use hub_protocol::screens::{ChartKind, Color, Label, Series};
use serde_json::{Value, json};

use crate::ready_made::element;

const HEIGHT: f64 = 200.;
/// How wide the shapes are, before they are stretched to the room there is.
const WIDTH: f64 = 560.;
const MOST_SLICES: usize = 8;
/// As in the app.
const ORDER: [Color; 7] =
    [Color::Blue, Color::Orange, Color::Teal, Color::Pink, Color::Yellow, Color::Purple, Color::Green];

pub fn html(kind: ChartKind, labels: &[Label], series: &[Series], unit: Option<&str>) -> Value {
    match kind {
        ChartKind::Donut => donut(labels, series, unit),
        ChartKind::Line | ChartKind::Bar => plot(kind, labels, series, unit),
    }
}

fn plot(kind: ChartKind, labels: &[Label], series: &[Series], unit: Option<&str>) -> Value {
    let values = || series.iter().flat_map(|one| one.values.iter().flatten().copied());
    let steps = steps(values().fold(0., f64::min), values().fold(0., f64::max));
    let (bottom, top) = (steps[0], steps[steps.len() - 1]);
    let down = |value: f64| HEIGHT * (1. - (value - bottom) / (top - bottom));
    let slot = WIDTH / labels.len().max(1) as f64;

    let mut shapes: Vec<Value> = steps
        .iter()
        .map(|step| {
            shape("line", json!({ "x1": 0, "x2": WIDTH, "y1": down(*step), "y2": down(*step), "class": "stroke-line" }))
        })
        .collect();
    for (at, one) in series.iter().enumerate() {
        let color = color(one.color, at, series.len());
        if kind == ChartKind::Bar {
            let count = series.len() as f64;
            let width = ((slot * 0.62 - 2. * (count - 1.)) / count).clamp(2., 44.);
            let first = (slot - width * count - 2. * (count - 1.)) / 2. + (width + 2.) * at as f64;
            shapes.extend(one.values.iter().enumerate().filter_map(|(label, value)| {
                let (from, to) = (down(0.), down((*value)?));
                let bar = json!({ "x": slot * label as f64 + first, "y": from.min(to), "width": width,
                    "height": (from - to).abs(), "rx": 4, "class": format!("fill-{color}") });
                Some(shape("rect", bar))
            }));
            continue;
        }
        let known: Vec<_> = one.values.iter().enumerate().map(|(label, value)| Some((label, (*value)?))).collect();
        for run in known.split(Option::is_none) {
            let place = |(label, value): &(usize, f64)| ((slot * (*label as f64 + 0.5)) as f32, down(*value) as f32);
            let points: Vec<_> = run.iter().flatten().map(place).collect();
            let mut path = points.first().map(|(x, y)| format!("M{x:.1} {y:.1}")).unwrap_or_default();
            for (pair, steep) in points.windows(2).zip(slopes(&points).windows(2)) {
                let ((x, y), (to_x, to_y)) = (pair[0], pair[1]);
                let third = (to_x - x) / 3.;
                let (leaves, arrives) = (y + third * steep[0], to_y - third * steep[1]);
                let _ =
                    write!(path, " C{:.1} {leaves:.1} {:.1} {arrives:.1} {to_x:.1} {to_y:.1}", x + third, to_x - third);
            }
            let look = format!("stroke-{color}");
            shapes.push(shape("path", json!({ "d": path, "fill": "none", "stroke-width": 2.25, "class": look })));
        }
    }
    let shapes = json!({ "tag": "svg", "inside": shapes, "attrs": {
        "viewBox": format!("0 -1 {WIDTH} {}", HEIGHT + 2.), "preserveAspectRatio": "none", "class": "h-[200px] w-full",
    } });

    let numbers = steps.iter().rev().map(|step| element("div", "", vec![number(*step, unit).into()])).collect();
    let numbers = element("div", "flex h-[216px] shrink-0 flex-col justify-between -mt-2 text-right", numbers);
    let every = labels.len().div_ceil(9).max(1);
    let names = labels.iter().enumerate().filter(|(at, _)| at % every == 0);
    let names = names.map(|(_, label)| element("div", "min-w-0 truncate", vec![label.0.clone().into()])).collect();
    let names = element("div", "mt-2 flex justify-around gap-1", names);
    let plot = element(
        "div",
        "flex w-full gap-2.5 text-xs text-quiet",
        vec![numbers, element("div", "min-w-0 flex-1", vec![shapes, names])],
    );
    let legend = series.iter().enumerate().map(|(at, one)| {
        let dot = element("div", &format!("size-2 rounded-full bg-{}", color(one.color, at, series.len())), vec![]);
        element("div", "flex items-center gap-2", vec![dot, element("div", "", vec![one.name.clone().into()])])
    });
    let legend = (series.len() > 1)
        .then(|| element("div", "mb-3 flex flex-wrap gap-x-4 gap-y-1 text-xs text-quiet", legend.collect()));
    element("div", "w-full", legend.into_iter().chain([plot]).collect())
}

fn donut(labels: &[Label], series: &[Series], unit: Option<&str>) -> Value {
    let values = series.first().map(|one| one.values.as_slice()).unwrap_or_default();
    let parts =
        labels.iter().zip(values).filter_map(|(label, value)| Some((&label.0, value.filter(|value| *value > 0.)?)));
    let parts: Vec<_> = parts.take(MOST_SLICES).collect();
    let whole = parts.iter().map(|(_, value)| value).sum::<f64>().max(f64::MIN_POSITIVE);
    let mut from = 0.;
    let slices = parts.iter().enumerate().map(|(at, (_, value))| {
        let share = value / whole * 100.;
        let slice = json!({ "cx": 50, "cy": 50, "r": 42, "fill": "none", "stroke-width": 15, "pathLength": 100,
            "stroke-dasharray": format!("{} {}", (share - 0.8).max(0.4), 100.8 - share), "stroke-dashoffset": -from,
            "transform": "rotate(-90 50 50)", "class": format!("stroke-{}", color(None, at, parts.len().max(2))) });
        from += share;
        shape("circle", slice)
    });
    let ring = json!({ "tag": "svg", "inside": slices.collect::<Vec<_>>(),
        "attrs": { "viewBox": "0 0 100 100", "class": "size-[168px]" } });
    let middle = element(
        "div",
        "absolute inset-0 flex items-center justify-center text-lg font-semibold",
        vec![number(whole, unit).into()],
    );
    let rows = parts.iter().enumerate().map(|(at, (label, value))| {
        let look = format!("size-2.5 shrink-0 rounded-full bg-{}", color(None, at, parts.len().max(2)));
        element(
            "div",
            "flex items-center gap-2.5 py-1",
            vec![
                element("div", &look, vec![]),
                element("div", "min-w-0 flex-1 truncate", vec![label.as_str().into()]),
                element("div", "font-medium", vec![number(*value, unit).into()]),
                element("div", "w-10 text-right text-faint", vec![format!("{:.0}%", value / whole * 100.).into()]),
            ],
        )
    });
    element(
        "div",
        "flex w-full flex-wrap items-center gap-8",
        vec![
            element("div", "relative shrink-0", vec![ring, middle]),
            element("div", "min-w-[200px] flex-1", rows.collect()),
        ],
    )
}

/// Attributes are words, as in a program of the AI.
fn shape(tag: &str, mut attrs: Value) -> Value {
    for value in attrs.as_object_mut().into_iter().flat_map(|attrs| attrs.values_mut()) {
        if value.is_number() {
            *value = value.to_string().into();
        }
    }
    json!({ "tag": tag, "attrs": attrs, "inside": [] })
}

fn color(given: Option<Color>, number: usize, of: usize) -> &'static str {
    match given.or_else(|| (of > 1).then(|| ORDER.get(number).copied().unwrap_or(Color::Gray))) {
        None => "accent",
        Some(Color::Red) => "red-500",
        Some(Color::Orange) => "orange-500",
        Some(Color::Yellow) => "yellow-500",
        Some(Color::Green) => "green-500",
        Some(Color::Teal) => "teal-500",
        Some(Color::Blue) => "blue-500",
        Some(Color::Purple) => "purple-500",
        Some(Color::Pink) => "pink-500",
        Some(Color::Gray) => "gray-500",
    }
}
