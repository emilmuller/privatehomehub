//! What is worth a word beside the weather itself: the warnings that are in force, and the rain of the next minutes.

use std::rc::Rc;

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Bounds, Context, Div, Hsla, PathBuilder, Pixels, Window, canvas, div, linear_color_stop,
    linear_gradient, point, px, rgb,
};
use hub_client::protocol::weather::{Soon, Warning, WarningLevel};
use hub_ui::{ActiveStyle, Button, Icon, Link, Style, StyledText, close_dialog, dialog_content, high, open_one_beside};
use jiff::{SignedDuration, Timestamp, tz::TimeZone};

use crate::words;

/// The colour that all of Europe uses for it, light enough for a dark ground and dark enough for a light one.
pub fn colour(level: WarningLevel, style: &Style) -> Hsla {
    rgb(match (level, style.dark) {
        (WarningLevel::Yellow, true) => 0xffd84d,
        (WarningLevel::Yellow, false) => 0xa87a00,
        (WarningLevel::Orange, true) => 0xff9f43,
        (WarningLevel::Orange, false) => 0xc25a00,
        (WarningLevel::Red, true) => 0xff6b61,
        (WarningLevel::Red, false) => 0xc42b1c,
    })
    .into()
}

/// One for each warning. A click opens the whole text.
pub fn warnings(warnings: &[&Warning], now: Timestamp, zone: &TimeZone, cx: &App) -> Div {
    let style = cx.style();
    let c = &style.colors;
    let pills = warnings.iter().enumerate().map(|(at, warning)| {
        let (opened, zone_there) = (Rc::new((*warning).clone()), zone.clone());
        let when = match warning.until {
            _ if warning.from > now => format!("from {}", moment(warning.from, now, zone)),
            Some(until) => format!("until {}", moment(until, now, zone)),
            None => String::new(),
        };
        div()
            .id(("warning", at))
            .occlude()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .h(high(32.))
            .pl(px(10.))
            .pr(px(12.))
            .rounded_full()
            .bg(gpui_kit::black().opacity(0.34))
            .border_1()
            .border_color(colour(warning.level, &style).opacity(0.55))
            .hover(|this| this.bg(gpui_kit::black().opacity(0.5)))
            .on_click(move |_, window, cx| open(&opened, &zone_there, window, cx))
            .child(Icon::Warning.size(px(16.)).text_color(colour(warning.level, &style)))
            .child(div().text_strong(&style).child(warning.title.clone()))
            .child(div().text_caption(&style).text_color(c.text).child(when))
    });
    div().flex().flex_wrap().gap(px(8.)).children(pills.collect::<Vec<_>>())
}

/// Such as `06:00`, `tomorrow 06:00` or `Mon 06:00`.
fn moment(moment: Timestamp, now: Timestamp, zone: &TimeZone) -> String {
    let (day, today) = (zone.to_datetime(moment).date(), zone.to_datetime(now).date());
    let clock = words::clock(moment, zone);
    match today.until(day).map_or(0, |ahead| ahead.get_days()) {
        0 => clock,
        1 => format!("tomorrow {clock}"),
        _ => format!("{} {clock}", day.strftime("%a")),
    }
}

struct WholeWarning {
    warning: Rc<Warning>,
    zone: TimeZone,
}

fn open(warning: &Rc<Warning>, zone: &TimeZone, window: &mut Window, cx: &mut App) {
    let shown = WholeWarning { warning: warning.clone(), zone: zone.clone() };
    let key = format!("weather-warning:{}", warning.id);
    open_one_beside(key, warning.title.clone(), px(460.), move |_, cx| cx.new(|_| shown), window, cx);
}

impl Render for WholeWarning {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let Self { warning, zone } = self;
        let day = |moment: Timestamp| {
            format!("{} {}", zone.to_datetime(moment).date().strftime("%A %-d %B"), words::clock(moment, zone))
        };
        let when = match warning.until {
            Some(until) => format!("{} to {}", day(warning.from), day(until)),
            None => format!("From {}", day(warning.from)),
        };
        let level = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(Icon::Warning.size(px(20.)).text_color(colour(warning.level, &style)))
            .child(div().text_strong(&style).child(format!("{}, {}", warning.level.words(), warning.area)));
        let part = |name: &'static str, text: &str| {
            (!text.is_empty()).then(|| {
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(div().text_label(&style).child(name))
                    .child(div().text_body(&style).child(text.to_owned()))
            })
        };
        let content = div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(div().flex().flex_col().gap(px(2.)).child(level).child(div().text_body(&style).child(when)))
            .children((!warning.text.is_empty()).then(|| div().text_body(&style).child(warning.text.clone())))
            .children(part("Consequences", &warning.consequences))
            .children(part("Advice", &warning.advice));
        let link = warning
            .link
            .clone()
            .map(|link| Link::new("warning-link", "Read more on met.no", move |_, _, cx: &mut App| cx.open_url(&link)));
        let done = Button::new("done", "Close").on_click(|_, window, cx| close_dialog(window, cx));
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(dialog_content(content, window, cx))
            .child(div().flex().items_center().justify_between().child(div().children(link)).child(done))
    }
}

/// How high the curve can go.
const CURVE: f32 = 44.;
const WIDE: f32 = 340.;
/// So far ahead the radar is any good.
const AHEAD: SignedDuration = SignedDuration::from_mins(90);
/// In millimetres per hour. What is above it looks the same.
const FLOOD: f64 = 8.;

/// Rain and snow of the next hour and a half. None while it stays dry.
pub fn soon(soon: &Soon, now: Timestamp, zone: &TimeZone, width: f32, cx: &App) -> Option<AnyElement> {
    let steps = AHEAD.as_secs() / Soon::STEP.as_secs();
    let moments = (0..=steps as i32).map(|step| now + Soon::STEP * step);
    let rates: Vec<(Timestamp, f64)> = moments.map_while(|at| Some((at, soon.at(at)?))).collect();
    if rates.len() < 2 || rates.iter().all(|(_, rate)| *rate < Soon::WET) {
        return None;
    }
    let style = cx.style();
    let c = &style.colors;
    let width = width.min(WIDE);
    let water = words::water(&style);
    let heights: Vec<f32> = rates.iter().map(|(_, rate)| height(*rate)).collect();
    let curve =
        canvas(|_, _, _| (), move |bounds, (), window, _| paint(bounds, &heights, steps as usize, water, window));
    // Light, moderate and heavy rain end at these lines.
    let lines = [0.5, 2.5].map(|rate| {
        div().absolute().left_0().right_0().h(px(1.)).top(px(CURVE * (1. - height(rate)))).bg(c.control_border)
    });
    let cells = rates.iter().take(steps as usize).enumerate().map(|(at, (moment, rate))| {
        let amount = if *rate < Soon::WET { "Dry".into() } else { format!("{rate:.1} mm/h") };
        let about = format!("{}  {amount}", words::clock(*moment, zone));
        let cell = div().id(("minute", at)).flex_1().h_full().hover(|this| this.bg(gpui_kit::white().opacity(0.14)));
        cell.tooltip(move |window, cx| Tooltip::new(about.clone()).build(window, cx))
    });
    let minutes = ["Now", "30 min", "60 min", "90 min"].map(|name| div().text_caption(&style).child(name));
    let graph = div()
        .occlude()
        .w(px(width))
        .rounded(style.metrics.control_radius)
        .bg(gpui_kit::black().opacity(0.2))
        .px(px(12.))
        .pt(px(8.))
        .pb(px(4.))
        .child(
            div()
                .relative()
                .h(px(CURVE))
                .children(lines)
                .child(curve.absolute().inset_0())
                .child(div().absolute().inset_0().flex().children(cells.collect::<Vec<_>>())),
        )
        .child(div().flex().justify_between().children(minutes));
    Some(graph.into_any_element())
}

/// A drizzle can be seen, and a cloudburst still fits.
fn height(rate: f64) -> f32 {
    (rate / FLOOD).clamp(0., 1.).powf(0.55) as f32
}

fn paint(bounds: Bounds<Pixels>, heights: &[f32], steps: usize, water: Hsla, window: &mut Window) {
    let wide = bounds.size.width / steps as f32;
    let at = |(index, height): (usize, &f32)| {
        point(bounds.left() + wide * index as f32, bounds.bottom() - bounds.size.height * *height)
    };
    let points: Vec<_> = heights.iter().enumerate().map(at).collect();
    let (Some(first), Some(last)) = (points.first(), points.last()) else { return };
    let along = |path: &mut PathBuilder| {
        for pair in points.windows(2) {
            let half = (pair[1].x - pair[0].x) / 2.;
            path.cubic_bezier_to(pair[1], point(pair[0].x + half, pair[0].y), point(pair[1].x - half, pair[1].y));
        }
    };
    let mut area = PathBuilder::fill();
    area.move_to(point(first.x, bounds.bottom()));
    area.line_to(*first);
    along(&mut area);
    area.line_to(point(last.x, bounds.bottom()));
    area.close();
    if let Ok(area) = area.build() {
        let shade = linear_gradient(
            180.,
            linear_color_stop(water.opacity(0.75), 0.),
            linear_color_stop(water.opacity(0.30), 1.),
        );
        window.paint_path(area, shade);
    }
    let mut line = PathBuilder::stroke(px(2.));
    line.move_to(*first);
    along(&mut line);
    if let Ok(line) = line.build() {
        window.paint_path(line, water);
    }
}
