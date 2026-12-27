//! Charts: lines, bars, and parts of a whole.

use std::f32::consts::TAU;

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnimationExt, AnyElement, Bounds, Corners, FontWeight, Hsla, PathBuilder, Pixels, Point, SharedString, TextAlign,
    TextRun, Window, canvas, div, fill, font, linear_color_stop, linear_gradient, point, px, relative, size,
};
use hub_client::protocol::screens::{ChartKind, Label, Series};
use hub_design::{number, slopes, steps};
use hub_ui::{
    Style, StyledText,
    motion::{Moves as _, USUAL},
    only_said,
};

use crate::paint;

const HEIGHT: f32 = 200.;
/// More slices than this cannot be told apart, so the rest becomes one.
const MOST_SLICES: usize = 7;
/// With more bars than this, a name has no room under its own.
const MOST_NAMED_BARS: usize = 9;
const BETWEEN_NAMES: Pixels = px(16.);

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
    let ticks = steps(values().fold(0., f64::min), values().fold(0., f64::max));
    let (bottom, top) = (ticks[0], ticks[ticks.len() - 1]);
    let height_of = move |value: f64| ((value - bottom) / (top - bottom)) as f32;

    // Each value is said with its name, so the numbers and names around them are only to look at.
    let axis = div()
        .aria_hidden()
        .relative()
        .flex_none()
        .h(px(HEIGHT))
        .w(px(9. + 7. * longest(&ticks, unit) as f32))
        .children(ticks.iter().map(|tick| {
            div()
                .absolute()
                .right(px(10.))
                .top(px(HEIGHT * (1. - height_of(*tick)) - 8.))
                .text_caption(style)
                .child(number(*tick, unit))
        }));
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
        USUAL.animation(),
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
    let cells = labels.iter().enumerate().map(|(at, label)| {
        let mut words = label.0.clone();
        for line in &lines {
            let value = line.values[at].map_or("no data".into(), |value| number(value, unit));
            words.push_str(&if line.name.is_empty() {
                format!(": {value}")
            } else {
                format!("\n{}: {value}", line.name)
            });
        }
        let said = says_all.then(|| lines[0].values[at]).flatten().filter(|value| *value != 0.).map(|value| {
            let at_top = HEIGHT * (1. - height_of(value.max(0.)));
            div()
                .aria_hidden()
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
            .child(only_said(words.clone()))
            .tooltip(move |window, cx| Tooltip::new(words.clone()).build(window, cx))
            .children(said)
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
                    .child(names(kind, labels, style)),
            ),
        )
        .into_any_element()
}

/// What is below the marks. Bars each keep their name, on two lines if it has to be. Of a line, as many are named as there
/// is room for.
fn names(kind: ChartKind, labels: &[Label], style: &Style) -> AnyElement {
    if kind == ChartKind::Bar && labels.len() <= MOST_NAMED_BARS {
        let names = labels.iter().map(|label| {
            div().flex_1().min_w_0().text_center().text_caption(style).line_clamp(2).child(label.0.clone())
        });
        return div().aria_hidden().flex().w_full().gap(px(4.)).children(names).into_any_element();
    }
    let run = TextRun { font: font(style.text_font.clone()), color: style.colors.text_secondary, ..TextRun::default() };
    let words: Vec<SharedString> = labels.iter().map(|label| label.0.clone().into()).collect();
    let letters = style.metrics.caption;
    canvas(
        move |_, window, _| {
            let shape = |words: SharedString| {
                let run = TextRun { len: words.len(), ..run.clone() };
                window.text_system().shape_line(words, letters.size, &[run], None)
            };
            words.into_iter().map(shape).collect::<Vec<_>>()
        },
        move |bounds, names, window, cx| {
            let room = bounds.size.width / names.len().max(1) as f32;
            let widest = names.iter().map(|name| name.width).fold(px(0.), Pixels::max);
            for (at, name) in names.iter().enumerate().step_by(every(widest + BETWEEN_NAMES, room)) {
                let place = point(bounds.left() + room * (at as f32 + 0.5) - name.width / 2., bounds.top());
                // A letter that cannot be drawn is no reason to leave out the chart.
                name.paint(place, letters.line, TextAlign::Left, None, window, cx).ok();
            }
        },
    )
    .w_full()
    .h(letters.line)
    .into_any_element()
}

/// Which of the names there is room for: every one, every second one, and so on.
fn every(name: Pixels, room: Pixels) -> usize {
    if room > px(0.) { ((name / room).ceil() as usize).max(1) } else { 1 }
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

/// Draws on from the first of the points to the last, see [`slopes`].
fn follow(path: &mut PathBuilder, points: &[Point<Pixels>]) {
    let steep = slopes(&points.iter().map(|at| (at.x.as_f32(), at.y.as_f32())).collect::<Vec<_>>());
    for (pair, steep) in points.windows(2).zip(steep.windows(2)) {
        let third = (pair[1].x - pair[0].x) / 3.;
        let (leaves, arrives) = (point(third, third * steep[0]), point(third, third * steep[1]));
        path.cubic_bezier_to(pair[1], pair[0] + leaves, pair[1] - arrives);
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
        USUAL.animation(),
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
    fn names_below_a_line_never_overlap() {
        assert_eq!(every(px(80.), px(100.)), 1);
        assert_eq!(every(px(80.), px(30.)), 3);
    }
}
