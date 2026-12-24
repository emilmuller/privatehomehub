//! The next two days, hour by hour.

use std::ops::Range;

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Background, Bounds, Hsla, PathBuilder, Pixels, Point, ScrollHandle, Window, canvas, div,
    linear_color_stop, linear_gradient, point, px,
};
use hub_client::protocol::weather::{Forecast, SunDay, WeatherHour};
use hub_dates::sun_on;
use hub_ui::{ActiveStyle, Button, Card, Icon, StyledText, region};
use jiff::{Timestamp, tz::TimeZone};

use crate::{now::arrow, words};

const HOUR: f32 = 46.;
const MOST: usize = 48;
/// How high the curve can go, and how high the bars.
const CURVE: f32 = 92.;
const BARS: f32 = 44.;
/// A cloudburst fills a bar. Less rain is drawn so that a drizzle looks like one.
const FULL: f64 = 4.;

pub fn draw(
    forecast: &Forecast,
    now: Timestamp,
    zone: &TimeZone,
    (latitude, longitude): (f64, f64),
    scroll: &ScrollHandle,
    cx: &App,
) -> Option<AnyElement> {
    let style = cx.style();
    let c = &style.colors;
    let hours: Vec<WeatherHour> =
        forecast.hours.iter().filter(|hour| hour.hours == 1 && hour.until() > now).take(MOST).cloned().collect();
    let (first, last) = (hours.first()?.from, hours.last()?.until());
    let width = px(HOUR * hours.len() as f32);
    let across = move |at: Timestamp| HOUR * (at.as_second() - first.as_second()) as f32 / 3600.;

    let temperatures: Vec<f64> = hours.iter().map(|hour| hour.temperature).collect();
    let scale = Scale::of(&temperatures);

    // From every sunset to the next sunrise.
    let mut nights = Vec::new();
    let mut dark_from = Some(first);
    let mut day = zone.to_datetime(first).date().yesterday().ok()?;
    while day <= zone.to_datetime(last).date() {
        match sun_on(day, zone, latitude, longitude) {
            SunDay::Rises { rise, set } => {
                nights.extend(dark_from.map(|from| from..rise));
                dark_from = Some(set);
            }
            SunDay::StaysUp => dark_from = None,
            SunDay::StaysDown => dark_from = dark_from.or(Some(first)),
        }
        day = day.tomorrow().ok()?;
    }
    nights.extend(dark_from.map(|from| from..last));
    let shades = nights.into_iter().filter_map(|Range { start, end }| {
        let (start, end) = (start.max(first), end.min(last));
        (start < end).then(|| {
            let (left, right) = (across(start), across(end));
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(px(left))
                .w(px(right - left))
                .rounded(px(10.))
                .bg(c.text.opacity(if style.dark { 0.045 } else { 0.035 }))
        })
    });

    let is_midnight = |hour: &WeatherHour| zone.to_datetime(hour.from).hour() == 0;
    let midnights = hours.iter().enumerate().filter(|(at, hour)| *at > 0 && is_midnight(hour)).map(|(at, hour)| {
        div()
            .absolute()
            .top_0()
            .bottom_0()
            .left(px(HOUR * at as f32))
            .border_l_1()
            .border_color(c.divider)
            .pl(px(8.))
            .text_caption(&style)
            .text_color(c.text)
            .child(zone.to_datetime(hour.from).strftime("%A").to_string())
    });

    let cells = hours.iter().enumerate().map(|(at, hour)| {
        let time = if at == 0 { "Now".into() } else { words::clock(hour.from, zone) };
        let about = about(hour, zone);
        div()
            .id(("hour", at))
            .flex()
            .flex_col()
            .flex_none()
            .items_center()
            .w(px(HOUR))
            .h_full()
            .rounded(px(10.))
            .hover(|this| this.bg(c.subtle_hover))
            .tooltip(move |window, cx| Tooltip::new(about.clone()).build(window, cx))
            .pt(px(24.))
            .child(div().text_caption(&style).when(at == 0, |this| this.text_color(c.text)).child(time))
            .child(div().pt(px(8.)).child(words::icon(hour.sky, hour.night).size(px(28.))))
            .child(div().h(px(18. + CURVE + 26.)))
            .child(div().h(px(BARS)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(3.))
                    .pt(px(26.))
                    .children(hour.wind_from.map(|from| arrow(from, 12., c.text_secondary)))
                    .child(div().text_caption(&style).child(format!("{:.0}", hour.wind.round()))),
            )
    });

    // Over the curve, where it has room. The highest and the lowest are always said.
    let highest = extreme(&temperatures, |a, b| a > b);
    let lowest = extreme(&temperatures, |a, b| a < b);
    let is_near = |at: usize, other: usize| at.abs_diff(other) < 2;
    let says = |at: &usize| {
        *at == highest || *at == lowest || (at % 3 == 0 && !is_near(*at, highest) && !is_near(*at, lowest))
    };
    let degrees = (0..hours.len()).filter(says).map(|at| {
        div()
            .absolute()
            .left(px(HOUR * at as f32))
            .w(px(HOUR))
            .top(px(CURVE * (1. - scale.height(temperatures[at])) - 26.))
            .text_center()
            .text_strong(&style)
            .text_size(px(13.))
            .child(region().temperature(temperatures[at]))
    });
    let freezing = scale.zero().map(|height| {
        div().absolute().left_0().right_0().top(px(CURVE * (1. - height))).border_t_1().border_color(c.control_border)
    });
    let (warm, cold) = (words::warmth(1., &style), words::warmth(-1., &style));
    let values = temperatures.clone();
    let curve = canvas(|_, _, _| (), move |bounds, (), window, _| curve(bounds, &values, &scale, warm, cold, window));

    let water = words::water(&style);
    let falls: Vec<f64> = hours.iter().map(|hour| hour.precipitation).collect();
    let bars = falls.iter().enumerate().filter(|(_, amount)| **amount >= 0.05).map(|(at, amount)| {
        // The most of each shower is said, the rest can be seen.
        let around = [at.checked_sub(1), Some(at + 1)].into_iter().flatten().filter_map(|at| falls.get(at));
        let is_most = around.clone().all(|other| amount >= other)
            && at.checked_sub(1).and_then(|at| falls.get(at)).is_none_or(|before| amount > before);
        let height = (*amount / FULL).min(1.).sqrt() as f32 * (BARS - 16.);
        div()
            .absolute()
            .bottom_0()
            .left(px(HOUR * at as f32))
            .w(px(HOUR))
            .flex()
            .flex_col()
            .items_center()
            .when(is_most, |this| {
                this.child(div().text_caption(&style).child(words::millimetres(*amount).replace(" mm", "")))
            })
            .child(div().w(px(HOUR - 24.)).h(px(height.max(2.))).rounded_t(px(4.)).bg(water))
    });

    let top = 24. + 16. + 8. + 28. + 18. + 22.;
    let sheet = div()
        .relative()
        .flex_none()
        .w(width)
        .h(px(top + CURVE + 4. + BARS + 26. + 24.))
        .children(shades)
        .children(midnights)
        .child(div().absolute().inset_0().flex().children(cells))
        .child(
            div()
                .absolute()
                .left_0()
                .right_0()
                .top(px(top))
                .h(px(CURVE))
                .children(freezing)
                .child(curve.absolute().inset_0().size_full())
                .children(degrees),
        )
        .child(div().absolute().left_0().right_0().top(px(top + CURVE + 4.)).h(px(BARS)).children(bars));

    let step = |id: &'static str, icon: Icon, name: &'static str, direction: f32| {
        let scroll = scroll.clone();
        Button::icon_only(id, icon, name).on_click(move |_, window, _| {
            let most = scroll.max_offset().x;
            let wanted = scroll.offset().x + px(direction * HOUR * 12.);
            scroll.set_offset(point(wanted.clamp(-most, px(0.)), px(0.)));
            window.refresh();
        })
    };
    let key = |color: Hsla, name: &'static str| {
        let dot = div().flex_none().size(px(8.)).rounded_full().bg(color);
        div().flex().min_w_0().items_center().gap(px(6.)).child(dot).child(div().min_w_0().truncate().child(name))
    };
    let head = div()
        .flex()
        .items_center()
        .gap(px(16.))
        .child(div().text_subtitle(&style).child("Hourly forecast"))
        .child(
            div()
                .flex()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                // What does not fit goes to a second line, which is out of sight.
                .flex_wrap()
                .h(px(16.))
                .gap(px(14.))
                .text_caption(&style)
                .when(falls.iter().any(|amount| *amount >= 0.05), |this| this.child(key(water, "Rain and snow in mm")))
                .child(div().flex_none().child("Wind in m/s")),
        )
        .child(
            div().flex().flex_none().child(step("earlier", Icon::Named("chevron-left"), "Previous", 1.)).child(step(
                "later",
                Icon::Named("chevron-right"),
                "Next",
                -1.,
            )),
        );
    let sheet = div()
        .id("hours")
        .w_full()
        .overflow_x_scroll()
        // So that the page still moves when the wheel turns over this.
        .restrict_scroll_to_axis()
        .track_scroll(scroll)
        .child(sheet);
    Some(Card::new().child(head).child(sheet).into_any_element())
}

fn about(hour: &WeatherHour, zone: &TimeZone) -> String {
    let degrees = |celsius| region().temperature(celsius);
    let mut lines = vec![format!("{}  {}", words::clock(hour.from, zone), hour.sky.words())];
    lines.push(format!("{}, feels like {}", degrees(hour.temperature), degrees(hour.feels_like())));
    let chance = hour.chance.map(|chance| format!("{chance:.0} % chance of rain or snow"));
    let amount = (hour.precipitation >= 0.05).then(|| words::millimetres(hour.precipitation));
    let falls: Vec<_> = amount.into_iter().chain(chance).collect();
    if !falls.is_empty() {
        lines.push(falls.join(", "));
    }
    let gusts = hour.gusts.map(|gusts| format!(", up to {:.0} in gusts", gusts.round())).unwrap_or_default();
    lines.push(format!("Wind {:.0} m/s{gusts}", hour.wind.round()));
    lines.join("\n")
}

fn extreme(values: &[f64], is_more: impl Fn(f64, f64) -> bool) -> usize {
    (0..values.len()).fold(0, |most, at| if is_more(values[at], values[most]) { at } else { most })
}

/// From the coldest to the warmest.
#[derive(Clone, Copy)]
struct Scale {
    low: f64,
    span: f64,
}

impl Scale {
    /// A day that hardly changes looks like one: the scale never shows less than six degrees.
    fn of(values: &[f64]) -> Self {
        let low = values.iter().copied().fold(f64::INFINITY, f64::min);
        let high = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let span = (high - low).max(6.);
        Self { low: (low + high - span) / 2., span }
    }

    fn height(&self, value: f64) -> f32 {
        ((value - self.low) / self.span) as f32
    }

    fn zero(&self) -> Option<f32> {
        Some(self.height(0.)).filter(|height| (0.0..=1.0).contains(height))
    }
}

fn curve(bounds: Bounds<Pixels>, values: &[f64], scale: &Scale, warm: Hsla, cold: Hsla, window: &mut Window) {
    let height = bounds.size.height.as_f32();
    let place = |at: usize| -> Point<Pixels> {
        bounds.origin + point(px(HOUR * (at as f32 + 0.5)), px(height * (1. - scale.height(values[at]))))
    };
    let points: Vec<_> = (0..values.len()).map(place).collect();
    let Some(first) = points.first() else { return };
    let highest = points.iter().map(|point| point.y).min().unwrap_or(first.y);
    let lowest = points.iter().map(|point| point.y).max().unwrap_or(first.y);
    // Where in the height of a shape the water freezes, from its top.
    let freezes = bounds.origin.y + px(height * (1. - scale.height(0.)));
    let shade = |top: Pixels, bottom: Pixels| -> Background {
        let at = ((freezes - top) / (bottom - top).max(px(1.))).clamp(-1., 2.);
        linear_gradient(180., linear_color_stop(warm, at), linear_color_stop(cold, at + 0.002))
    };

    let mut line = PathBuilder::stroke(px(2.5));
    line.move_to(*first);
    for pair in points.windows(2) {
        let half = (pair[1].x - pair[0].x) / 2.;
        line.cubic_bezier_to(pair[1], point(pair[0].x + half, pair[0].y), point(pair[1].x - half, pair[1].y));
    }
    if let Ok(line) = line.build() {
        window.paint_path(line, shade(highest - px(1.25), lowest + px(1.25)));
    }
}
