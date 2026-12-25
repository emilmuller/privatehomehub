//! Hour by hour on one long strip, which slides through under the moment that is shown.

use std::ops::Range;

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    App, Background, Bounds, FontWeight, Hsla, PathBuilder, Pixels, Point, Window, canvas, div, linear_color_stop,
    linear_gradient, point, px, white,
};
use hub_client::protocol::weather::{SunDay, WeatherHour};
use hub_dates::sun_on;
use hub_ui::{ActiveStyle, StyledText, high, region};
use jiff::{Timestamp, tz::TimeZone};

use crate::{
    front::arrow,
    lines, notes,
    track::{HOUR, Step, Track, seconds, timestamp},
    words,
};

/// How high the curve can go, and how high the bars.
const CURVE: f32 = 58.;
const BARS: f32 = 34.;
/// A cloudburst fills a bar. Less rain is drawn so that a drizzle looks like one.
const FULL: f64 = 4.;
const ICON: f32 = 30.;

/// A line of text, such as the time and the degrees over the curve.
fn line() -> f32 {
    high(24.).into()
}

/// From the top to the curve: the time, the icon and the degrees.
fn top() -> f32 {
    line() + ICON + line()
}

fn wind() -> f32 {
    high(22.).into()
}

pub fn height() -> f32 {
    top() + CURVE + 6. + BARS + wind()
}

/// Where the strip begins, from the left. The moment that is shown stays in the same place and everything else moves,
/// except close to both ends, because there is nothing beyond them.
pub fn start(track: &Track, shown: f64, width: f32) -> f32 {
    let hand = (width * 0.25).min(210.);
    (hand - track.across(shown)).max(width - track.width()).min(0.)
}

pub fn draw(
    track: &Track,
    (now, shown): (f64, f64),
    zone: &TimeZone,
    place: (f64, f64),
    width: f32,
    cx: &App,
) -> impl IntoElement + use<> {
    let style = cx.style();
    let c = &style.colors;
    let start = start(track, shown, width);
    let (left, right) = (-start, width - start);
    let steps = track.between(left - HOUR, right + HOUR);
    let scale = Scale::of(track.steps.iter().map(|step| step.hour.temperature));

    let shades = nights(track, (left, right), zone, place).into_iter().map(|Range { start: from, end: to }| {
        div().absolute().top_0().bottom_0().left(px(start + from)).w(px(to - from)).bg(gpui_kit::black().opacity(0.17))
    });
    let is_midnight = |step: &&Step| zone.to_datetime(step.hour.from).hour() == 0;
    let midnights = steps
        .iter()
        .filter(is_midnight)
        .map(|step| div().absolute().top_0().bottom_0().left(px(start + step.left)).w(px(1.)).bg(c.control_border));

    // Large text has no room for every hour.
    let is_crowded = style.metrics.caption.size > px(HOUR * 0.32);
    let cells = steps.iter().map(|step| {
        let hour = &step.hour;
        let is_now = hour.from.as_second() as f64 <= now && now < seconds(hour.until());
        let is_silent = is_crowded && hour.hours == 1 && zone.to_datetime(hour.from).hour() % 2 == 1;
        let is_over = seconds(hour.until()) <= now;
        let time = match (is_now, hour.hours) {
            (true, _) => "Now".into(),
            _ if is_silent => String::new(),
            (false, 1) => words::clock(hour.from, zone),
            // Six hours have a start and an end.
            (false, _) => span(hour, zone),
        };
        let about = about(hour, zone);
        div()
            .id(("hour", hour.from.as_second() as usize))
            .absolute()
            .top_0()
            .bottom_0()
            .left(px(start + step.left))
            .w(px(step.width))
            .flex()
            .flex_col()
            .items_center()
            .hover(|this| this.bg(white().opacity(0.06)))
            .when(is_over, |this| this.opacity(0.5))
            .tooltip(move |window, cx| Tooltip::new(about.clone()).build(window, cx))
            .child(
                div()
                    .h(px(line()))
                    .flex()
                    .items_end()
                    .whitespace_nowrap()
                    .text_caption(&style)
                    .when(is_now, |this| this.text_color(c.text).font_weight(FontWeight::SEMIBOLD))
                    .child(time),
            )
            .child(div().h(px(ICON)).pt(px(2.)).child(words::icon(hour.sky, hour.night).size(px(26.)).painted()))
            .child(div().h(px(line() + CURVE + 6. + BARS)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(3.))
                    .h(px(wind()))
                    .children(hour.wind_from.map(|from| arrow(from, 11., c.text_secondary)))
                    .child(div().text_caption(&style).child(format!("{:.0}", hour.wind.round()))),
            )
    });

    let down = |degrees: f64| CURVE * (1. - scale.height(degrees));
    let points: Vec<_> =
        steps.iter().map(|step| (start + step.left + step.width / 2., down(step.hour.temperature))).collect();
    let freezing = down(0.);
    // The middles of the numbers that lie on the line at zero.
    let mut on_line = Vec::new();
    let has_number = |step: &Step| step.hour.hours > 1 || zone.to_datetime(step.hour.from).hour() % 2 == 0;
    let numbers = steps.iter().enumerate().filter(|(_, step)| has_number(step)).map(|(at, step)| {
        let (from, over) = (lines::farthest(&points, at, f32::min), lines::over());
        if (from + over.start..from + over.end).contains(&freezing) {
            on_line.push(points[at].0);
        }
        div()
            .absolute()
            .left(px(start + step.left))
            .w(px(step.width))
            .top(px(top() + from + over.start))
            .text_center()
            .letters(style.metrics.caption)
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(style.colors.text)
            .child(region().temperature(step.hour.temperature))
    });
    let numbers: Vec<_> = numbers.collect();

    let water = words::water(&style);
    let bars = steps.iter().filter(|step| step.hour.precipitation >= 0.05).map(|step| {
        let each = step.hour.precipitation / f64::from(step.hour.hours);
        let high = (each / FULL).min(1.).sqrt() as f32 * (BARS - 15.);
        let amount = words::millimetres(step.hour.precipitation).replace(" mm", "");
        div()
            .absolute()
            .top(px(top() + CURVE + 6.))
            .h(px(BARS))
            .left(px(start + step.left))
            .w(px(step.width))
            .flex()
            .flex_col()
            .items_center()
            .justify_end()
            .child(div().text_fine(&style).text_color(style.colors.text_secondary).child(amount))
            .child(div().w(px(step.width - 22.)).h(px(high.max(2.))).rounded_t(px(3.)).bg(water))
    });

    let colors = [words::warmth(1., &style), words::warmth(-1., &style)];
    let curve = canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            lines::freezing(bounds, freezing, &on_line, window);
            curve(bounds, &points, freezing, colors, window);
        },
    );
    // Along the upper edge, for as long as a warning is in force.
    let ends = track.ends().unwrap_or_default();
    let warned = track.more.warnings.iter().rev().filter_map(|warning| {
        let until = warning.until.map_or(ends.1, seconds);
        let (from, until) = (seconds(warning.from).max(ends.0), until.min(ends.1));
        let (from, until) = (track.across(from), track.across(until));
        let line = div().absolute().top_0().h(px(3.)).left(px(start + from)).w(px(until - from));
        (until > from).then(|| line.bg(notes::colour(warning.level, &style)))
    });
    // A light behind the moment that is shown, as wide as its hour.
    let wide = track.step(shown).map_or(HOUR, |step| step.width);
    let hand = div()
        .absolute()
        .top(px(3.))
        .bottom(px(3.))
        .left(px(start + track.across(shown) - wide / 2.))
        .w(px(wide))
        .rounded(style.metrics.control_radius)
        .bg(c.control)
        .border_1()
        .border_color(c.control_border);

    div()
        .relative()
        .w(px(width))
        .h(px(height()))
        .overflow_hidden()
        .children(shades.collect::<Vec<_>>())
        .children(midnights.collect::<Vec<_>>())
        .child(hand)
        .children(warned.collect::<Vec<_>>())
        .children(cells.collect::<Vec<_>>())
        .children(bars.collect::<Vec<_>>())
        .child(curve.absolute().left_0().right_0().top(px(top())).h(px(CURVE)))
        .children(numbers)
}

/// From every sunset to the next sunrise, as places on the strip.
fn nights(
    track: &Track,
    (left, right): (f32, f32),
    zone: &TimeZone,
    (latitude, longitude): (f64, f64),
) -> Vec<Range<f32>> {
    let Some((first, last)) = track.ends() else { return Vec::new() };
    let (from, to) = (timestamp(track.moment(left).max(first)), timestamp(track.moment(right).min(last)));
    let mut nights: Vec<Range<Timestamp>> = Vec::new();
    let mut dark_from = Some(from);
    let Ok(mut day) = zone.to_datetime(from).date().yesterday() else { return Vec::new() };
    while day <= zone.to_datetime(to).date() {
        match sun_on(day, zone, latitude, longitude) {
            SunDay::Rises { rise, set } => {
                nights.extend(dark_from.map(|from| from..rise));
                dark_from = Some(set);
            }
            SunDay::StaysUp => dark_from = None,
            SunDay::StaysDown => dark_from = dark_from.or(Some(from)),
        }
        let Ok(next) = day.tomorrow() else { break };
        day = next;
    }
    nights.extend(dark_from.map(|from| from..to));
    let seen = nights.into_iter().map(|night| night.start.max(from)..night.end.min(to));
    seen.filter(|night| night.start < night.end)
        .map(|night| track.across(seconds(night.start))..track.across(seconds(night.end)))
        .collect()
}

/// `14–20` for the six hours from two in the afternoon.
pub fn span(hour: &WeatherHour, zone: &TimeZone) -> String {
    let short = |at| words::clock(at, zone).replace(":00", "");
    format!("{}–{}", short(hour.from), short(hour.until()))
}

fn about(hour: &WeatherHour, zone: &TimeZone) -> String {
    let degrees = |celsius| region().temperature(celsius);
    let time = if hour.hours == 1 { words::clock(hour.from, zone) } else { span(hour, zone) };
    let mut lines = vec![format!("{time}  {}", hour.sky.words())];
    lines.push(format!("{}, feels like {}", degrees(hour.temperature), degrees(hour.feels_like())));
    let chance = hour.chance.map(|chance| format!("{chance:.0} % chance of precipitation"));
    let amount = (hour.precipitation >= 0.05).then(|| words::millimetres(hour.precipitation));
    let falls: Vec<_> = amount.into_iter().chain(chance).collect();
    if !falls.is_empty() {
        lines.push(falls.join(", "));
    }
    let gusts = hour.gusts.map(|gusts| format!(", gusts {:.0}", gusts.round())).unwrap_or_default();
    lines.push(format!("Wind {:.0} m/s{gusts}", hour.wind.round()));
    lines.join("\n")
}

/// From the coldest to the warmest.
#[derive(Clone, Copy)]
struct Scale {
    low: f64,
    span: f64,
}

impl Scale {
    /// Days that hardly change look like it: the scale never shows less than eight degrees.
    fn of(values: impl Iterator<Item = f64>) -> Self {
        let (low, high) =
            values.fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), value| (low.min(value), high.max(value)));
        let span = (high - low).max(8.);
        Self { low: (low + high - span) / 2., span }
    }

    fn height(&self, value: f64) -> f32 {
        ((value - self.low) / self.span) as f32
    }
}

/// `freezing` is how far down it is zero degrees.
fn curve(bounds: Bounds<Pixels>, points: &[(f32, f32)], freezing: f32, [warm, cold]: [Hsla; 2], window: &mut Window) {
    let points: Vec<Point<Pixels>> = points.iter().map(|(x, y)| bounds.origin + point(px(*x), px(*y))).collect();
    let Some(first) = points.first() else { return };
    let highest = points.iter().map(|point| point.y).min().unwrap_or(first.y) - px(1.25);
    let lowest = points.iter().map(|point| point.y).max().unwrap_or(first.y) + px(1.25);
    let zero = bounds.origin.y + px(freezing);
    let at = ((zero - highest) / (lowest - highest).max(px(1.))).clamp(-1., 2.);
    let shade: Background = linear_gradient(180., linear_color_stop(warm, at), linear_color_stop(cold, at + 0.002));
    let mut line = PathBuilder::stroke(px(2.5));
    line.move_to(*first);
    lines::along(&mut line, &points);
    if let Ok(line) = line.build() {
        window.paint_path(line, shade);
    }
}
