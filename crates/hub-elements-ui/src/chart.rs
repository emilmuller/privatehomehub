//! Charts: lines, bars, and parts of a whole.

use std::{f32::consts::TAU, time::Duration};

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    Animation, AnimationExt, AnyElement, Bounds, Corners, FontWeight, Hsla, PathBuilder, Pixels, Point, SharedString,
    Window, canvas, div, fill, linear_color_stop, linear_gradient, point, px, relative, size,
};
use hub_client::protocol::screens::{ChartKind, Label, Series};
use hub_ui::{Style, StyledText, motion::settle};

use crate::paint;

const HEIGHT: f32 = 200.;
/// More slices than this cannot be told apart, so the rest becomes one.
const MOST_SLICES: usize = 7;

/// A series that is ready to be drawn.
#[derive(Clone)]
struct Line {
    name: SharedString,
    color: Hsla,
    values: Vec<Option<f64>>,
}

pub fn draw(
    path: &str,
    kind: ChartKind,
    labels: &[Label],
    series: &[Series],
    unit: Option<&str>,
    style: &Style,
) -> AnyElement {
    let lines: Vec<Line> = series
        .iter()
        .enumerate()
        .map(|(number, one)| Line {
            name: one.name.clone().into(),
            color: paint::series(one.color, number, series.len(), style),
            values: (0..labels.len()).map(|at| one.values.get(at).copied().flatten()).collect(),
        })
        .collect();
    match kind {
        ChartKind::Donut => donut(path, labels, &lines, unit, style),
        _ => plot(path, kind, labels, lines, unit, style),
    }
}

/// A number the way people like to read it.
fn number(value: f64, unit: Option<&str>) -> String {
    let rounded = if value.abs() >= 100. { value.round() } else { (value * 100.).round() / 100. };
    let text = format!("{}", rounded.abs());
    let (whole, rest) = text.split_once('.').map_or((text.as_str(), None), |(whole, rest)| (whole, Some(rest)));
    let mut grouped = String::new();
    for (index, digit) in whole.chars().enumerate() {
        if index > 0 && (whole.len() - index).is_multiple_of(3) {
            grouped.push('\u{202f}');
        }
        grouped.push(digit);
    }
    let sign = if rounded < 0. { "−" } else { "" };
    let rest = rest.map(|rest| format!(".{rest}")).unwrap_or_default();
    let unit = unit.map(|unit| format!("\u{a0}{unit}")).unwrap_or_default();
    format!("{sign}{grouped}{rest}{unit}")
}

/// Round numbers from below the smallest value to above the largest one. Zero is always in it, because bars and areas
/// lie about sizes otherwise.
fn scale(lowest: f64, highest: f64) -> Vec<f64> {
    let (lowest, highest) = (lowest.min(0.), highest.max(0.));
    let span = if highest > lowest { highest - lowest } else { 1. };
    let raw = span / 4.;
    let power = 10_f64.powf(raw.log10().floor());
    let step = [1., 2., 2.5, 5., 10.].into_iter().map(|times| times * power).find(|step| *step >= raw * 0.999);
    let step = step.unwrap_or(10. * power);
    let first = (lowest / step).floor() as i64;
    let last = ((if highest > lowest { highest } else { 1. }) / step).ceil() as i64;
    (first..=last).map(|times| times as f64 * step).collect()
}

fn plot(
    path: &str,
    kind: ChartKind,
    labels: &[Label],
    lines: Vec<Line>,
    unit: Option<&str>,
    style: &Style,
) -> AnyElement {
    let c = &style.colors;
    let values = || lines.iter().flat_map(|line| line.values.iter().flatten().copied());
    let ticks = scale(values().fold(0., f64::min), values().fold(0., f64::max));
    let (bottom, top) = (ticks[0], ticks[ticks.len() - 1]);
    let height_of = move |value: f64| ((value - bottom) / (top - bottom)) as f32;

    let axis = div().relative().flex_none().h(px(HEIGHT)).w(px(9. + 7. * longest(&ticks, unit) as f32)).children(
        ticks.iter().map(|tick| {
            div()
                .absolute()
                .right(px(10.))
                .top(px(HEIGHT * (1. - height_of(*tick)) - 8.))
                .text_caption(style)
                .child(number(*tick, unit))
        }),
    );
    let grid = ticks.iter().map(|tick| {
        let base = *tick == 0.;
        div().absolute().left_0().right_0().top(px(HEIGHT * (1. - height_of(*tick)))).h(px(1.)).bg(if base {
            c.control_border
        } else {
            c.divider.opacity(0.05)
        })
    });

    let (drawn, base) = (lines.clone(), height_of(0.));
    let marks = div().absolute().inset_0().with_animation(
        SharedString::from(format!("{path} grows")),
        Animation::new(Duration::from_millis(520)).with_easing(settle),
        move |this, grown| {
            let lines = drawn.clone();
            this.child(
                canvas(
                    |_, _, _| (),
                    move |bounds, (), window, _| match kind {
                        ChartKind::Bar => bars(bounds, &lines, base, grown, height_of, window),
                        _ => curves(bounds, &lines, base, grown, height_of, window),
                    },
                )
                .size_full(),
            )
        },
    );

    // With few bars there is room to say each number right where it is.
    let says_all = kind == ChartKind::Bar && lines.len() == 1 && labels.len() <= 8;
    let count = labels.len();
    let every = count.div_ceil(9).max(1);
    let cells = labels.iter().enumerate().map(|(at, label)| {
        let mut words = label.0.clone();
        for line in &lines {
            let value = line.values[at].map_or("nothing known".into(), |value| number(value, unit));
            words.push_str(&if line.name.is_empty() {
                format!(": {value}")
            } else {
                format!("\n{}: {value}", line.name)
            });
        }
        let said = says_all.then(|| lines[0].values[at]).flatten().filter(|value| *value != 0.).map(|value| {
            let at_top = HEIGHT * (1. - height_of(value.max(0.)));
            div()
                .absolute()
                .left_0()
                .right_0()
                .top(px(at_top - 21.))
                .text_center()
                .text_caption(style)
                .text_color(c.text)
                .child(number(value, None))
        });
        div()
            .id((SharedString::from(path.to_owned()), at))
            .relative()
            .flex_1()
            .h_full()
            .rounded(px(8.))
            .hover(|this| this.bg(c.subtle_hover))
            .tooltip(move |window, cx| Tooltip::new(words.clone()).build(window, cx))
            .children(said)
    });
    let names = labels.iter().enumerate().map(|(at, label)| {
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .justify_center()
            .when(at % every == 0, |this| this.child(div().flex_none().text_caption(style).child(label.0.clone())))
    });
    div()
        .flex()
        .flex_col()
        .w_full()
        .gap(px(14.))
        .when(lines.len() > 1, |this| this.child(legend(&lines, style)))
        .child(
            div().flex().w_full().pt(px(if says_all { 14. } else { 6. })).child(axis).child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(8.))
                    .child(
                        div()
                            .relative()
                            .w_full()
                            .h(px(HEIGHT))
                            .children(grid)
                            .child(div().absolute().inset_0().flex().children(cells))
                            .child(marks),
                    )
                    .child(div().flex().w_full().children(names)),
            ),
        )
        .into_any_element()
}

fn longest(ticks: &[f64], unit: Option<&str>) -> usize {
    ticks.iter().map(|tick| number(*tick, unit).chars().count()).max().unwrap_or(1)
}

fn legend(lines: &[Line], style: &Style) -> impl IntoElement {
    div().flex().flex_wrap().gap(px(18.)).children(lines.iter().map(|line| {
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .text_caption(style)
            .child(div().size(px(9.)).rounded_full().bg(line.color))
            .child(line.name.clone())
    }))
}

fn bars(
    bounds: Bounds<Pixels>,
    lines: &[Line],
    base: f32,
    grown: f32,
    height_of: impl Fn(f64) -> f32,
    window: &mut Window,
) {
    let count = lines.first().map_or(0, |line| line.values.len()).max(1) as f32;
    let slot = bounds.size.width.as_f32() / count;
    // Bars that belong together stand close, with a hair of air between them.
    let width = ((slot * 0.62 - 2. * (lines.len() as f32 - 1.)) / lines.len() as f32).clamp(2., 44.);
    let whole = width * lines.len() as f32 + 2. * (lines.len() as f32 - 1.);
    for (number, line) in lines.iter().enumerate() {
        for (at, value) in line.values.iter().enumerate() {
            let Some(value) = value else { continue };
            let (from, to) = (base, base + (height_of(*value) - base) * grown);
            let (low, high) = (from.min(to), from.max(to));
            let left = slot * (at as f32 + 0.5) - whole / 2. + (width + 2.) * number as f32;
            let origin = bounds.origin + point(px(left), px(HEIGHT * (1. - high)));
            let round = px((width / 2.).min(6.));
            let corners = if *value >= 0. {
                Corners { top_left: round, top_right: round, ..Corners::default() }
            } else {
                Corners { bottom_left: round, bottom_right: round, ..Corners::default() }
            };
            let bar = Bounds { origin, size: size(px(width), px(HEIGHT * (high - low))) };
            let shade = linear_gradient(
                180.,
                linear_color_stop(line.color, 0.),
                linear_color_stop(line.color.opacity(0.82), 1.),
            );
            window.paint_quad(fill(bar, shade).corner_radii(corners));
        }
    }
}

fn curves(
    bounds: Bounds<Pixels>,
    lines: &[Line],
    base: f32,
    grown: f32,
    height_of: impl Fn(f64) -> f32,
    window: &mut Window,
) {
    let count = lines.first().map_or(0, |line| line.values.len()).max(1) as f32;
    let slot = bounds.size.width.as_f32() / count;
    let place = |at: usize, value: f64| -> Point<Pixels> {
        let height = base + (height_of(value) - base) * grown;
        bounds.origin + point(px(slot * (at as f32 + 0.5)), px(HEIGHT * (1. - height)))
    };
    for line in lines {
        // Where nothing is known, the line has a gap.
        let points = line.values.iter().enumerate().map(|(at, value)| value.map(|value| place(at, value)));
        let points: Vec<_> = points.collect();
        for run in points.split(Option::is_none) {
            let run: Vec<_> = run.iter().flatten().copied().collect();
            if run.len() > 1 {
                if lines.len() == 1 {
                    let mut area = PathBuilder::fill();
                    let floor = bounds.origin.y + px(HEIGHT * (1. - base));
                    area.move_to(point(run[0].x, floor));
                    area.line_to(run[0]);
                    follow(&mut area, &run);
                    area.line_to(point(run[run.len() - 1].x, floor));
                    area.close();
                    if let Ok(area) = area.build() {
                        let shade = linear_gradient(
                            180.,
                            linear_color_stop(line.color.opacity(0.34), 0.),
                            linear_color_stop(line.color.opacity(0.), 1.),
                        );
                        window.paint_path(area, shade);
                    }
                }
                let mut path = PathBuilder::stroke(px(2.25));
                path.move_to(run[0]);
                follow(&mut path, &run);
                if let Ok(path) = path.build() {
                    window.paint_path(path, line.color);
                }
            }
            // The last one is where things are now. A single one would not be seen otherwise.
            if let Some(last) = run.last() {
                let dot = |radius: f32, color: Hsla, window: &mut Window| {
                    let origin = *last - point(px(radius), px(radius));
                    let dot = Bounds { origin, size: size(px(radius * 2.), px(radius * 2.)) };
                    window.paint_quad(fill(dot, color).corner_radii(px(radius)));
                };
                dot(8., line.color.opacity(0.25), window);
                dot(4.5, line.color, window);
            }
        }
    }
}

/// A smooth line that goes through all points and never beyond them, so it shows no values that were not there.
fn follow(path: &mut PathBuilder, points: &[Point<Pixels>]) {
    for pair in points.windows(2) {
        let half = (pair[1].x - pair[0].x) / 2.;
        path.cubic_bezier_to(pair[1], point(pair[0].x + half, pair[0].y), point(pair[1].x - half, pair[1].y));
    }
}

fn donut(path: &str, labels: &[Label], lines: &[Line], unit: Option<&str>, style: &Style) -> AnyElement {
    let c = &style.colors;
    let values = lines.first().map(|line| line.values.clone()).unwrap_or_default();
    let mut parts: Vec<(String, f64)> = labels
        .iter()
        .zip(values)
        .filter_map(|(label, value)| Some((label.0.clone(), value.filter(|value| *value > 0.)?)))
        .collect();
    if parts.len() > MOST_SLICES + 1 {
        parts.sort_by(|a, b| b.1.total_cmp(&a.1));
        let rest = parts.split_off(MOST_SLICES).into_iter().map(|(_, value)| value).sum();
        parts.push(("Other".into(), rest));
    }
    let whole: f64 = parts.iter().map(|(_, value)| value).sum();
    let count = parts.len();
    // Even a single part gets a colour from the row, because it is a part and not the only thing there is.
    let color = move |number: usize, style: &Style| paint::series(None, number, count.max(2), style);
    let slices: Vec<(f32, Hsla)> = parts
        .iter()
        .enumerate()
        .map(|(n, (_, value))| ((value / whole.max(f64::MIN_POSITIVE)) as f32, color(n, style)))
        .collect();
    let ring = div().relative().flex_none().size(px(168.)).with_animation(
        SharedString::from(format!("{path} turns")),
        Animation::new(Duration::from_millis(620)).with_easing(settle),
        move |this, grown| {
            let slices = slices.clone();
            this.child(
                canvas(|_, _, _| (), move |bounds, (), window, _| slice(bounds, &slices, grown, window)).size_full(),
            )
        },
    );
    let middle = div()
        .absolute()
        .inset_0()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .child(div().text_subtitle(style).child(number(whole, unit)));
    let rows = parts.iter().enumerate().map(|(n, (label, value))| {
        div()
            .flex()
            .items_center()
            .gap(px(10.))
            .py(px(5.))
            .text_body(style)
            .child(div().flex_none().size(px(10.)).rounded_full().bg(color(n, style)))
            .child(div().flex_1().min_w_0().truncate().child(label.clone()))
            .child(div().font_weight(FontWeight::MEDIUM).child(number(*value, unit)))
            .child(
                div()
                    .w(px(40.))
                    .text_right()
                    .text_color(c.text_tertiary)
                    .child(format!("{:.0}%", value / whole.max(f64::MIN_POSITIVE) * 100.)),
            )
    });
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .w_full()
        .gap(px(32.))
        .child(div().relative().flex_none().child(ring).child(middle))
        .child(div().flex().flex_col().flex_1().min_w(px(200.)).max_w(relative(1.)).children(rows))
        .into_any_element()
}

fn slice(bounds: Bounds<Pixels>, slices: &[(f32, Hsla)], grown: f32, window: &mut Window) {
    let (center, outer) = (bounds.center(), bounds.size.width.as_f32() / 2.);
    let inner = outer * 0.70;
    let gap = if slices.len() > 1 { 2.5 } else { 0. };
    let mut from = 0.;
    for (share, color) in slices {
        let to = from + share * grown;
        let at = |angle: f32, radius: f32| {
            let (y, x) = ((angle - 0.25) * TAU).sin_cos();
            center + point(px(x * radius), px(y * radius))
        };
        // The gap is as wide inside as outside, so it is a smaller angle outside.
        let cut = |radius: f32| (gap / 2. / (radius * TAU)).min(share * grown / 2.);
        let steps = ((share * 120.).ceil() as usize).max(2);
        let mut path = PathBuilder::fill();
        for (radius, backwards) in [(outer, false), (inner, true)] {
            let (first, last) = (from + cut(radius), to - cut(radius));
            for step in 0..=steps {
                let t = step as f32 / steps as f32;
                let t = if backwards { 1. - t } else { t };
                let place = at(first + (last - first) * t, radius);
                if step == 0 && !backwards { path.move_to(place) } else { path.line_to(place) }
            }
        }
        path.close();
        if let Ok(path) = path.build() {
            window.paint_path(path, *color);
        }
        from = to;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scales_are_round_and_hold_everything() {
        assert_eq!(scale(0., 87.), [0., 25., 50., 75., 100.]);
        assert_eq!(scale(-3., 9.), [-5., 0., 5., 10.]);
        assert_eq!(scale(0., 0.).last(), Some(&1.));
        for (low, high) in [(0., 0.03), (-120., 5.), (5., 12_345.)] {
            let ticks = scale(low, high);
            assert!(ticks[0] <= low && ticks[ticks.len() - 1] >= high && ticks.len() < 9, "{ticks:?}");
        }
    }

    #[test]
    fn numbers_are_easy_to_read() {
        assert_eq!(number(12345.6, Some("kr")), "12\u{202f}346\u{a0}kr");
        assert_eq!(number(-2.5, None), "−2.5");
        assert_eq!(number(0.1 + 0.2, None), "0.3");
    }
}
