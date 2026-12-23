//! The way of the sun over the sky today.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Bounds, Hsla, PathBuilder, Pixels, Window, canvas, div, fill, point, px, rgb, size};
use hub_client::protocol::weather::SunDay;
use hub_dates::{sun_height, sun_on};
use hub_ui::{ActiveStyle, Card, Icon, StyledText};
use jiff::{SignedDuration, Timestamp, civil::Date, tz::TimeZone};

use crate::words;

const HEIGHT: f32 = 104.;
/// As far as people look for the day on which the sun comes back.
const HALF_A_YEAR: usize = 190;

pub fn draw(now: Timestamp, zone: &TimeZone, (latitude, longitude): (f64, f64), cx: &App) -> AnyElement {
    let style = cx.style();
    let c = &style.colors;
    let today = zone.to_datetime(now).date();
    let sun = |day| sun_on(day, zone, latitude, longitude);
    let start = zone.to_timestamp(today.at(0, 0, 0, 0)).unwrap_or(now);
    // Every quarter of an hour, so that short winter days have a shape too.
    let heights: Vec<f64> = (0..=96)
        .map(|quarter| sun_height(start + SignedDuration::from_mins(quarter * 15), latitude, longitude))
        .collect();
    let through = ((now.as_second() - start.as_second()) as f32 / 86_400.).clamp(0., 1.);
    let height_now = sun_height(now, latitude, longitude);

    let (gold, quiet, ground) = (gold(style.dark), c.text.opacity(0.22), c.control_border);
    let arc = canvas(
        |_, _, _| (),
        move |bounds, (), window, _| arc(bounds, &heights, (through, height_now), [gold, quiet, ground], window),
    );

    let side = |icon: &'static str, name: &'static str, at: Timestamp| {
        div().flex().items_center().gap(px(9.)).child(Icon::Named(icon).size(px(26.))).child(
            div()
                .flex()
                .flex_col()
                .child(div().text_caption(&style).child(name))
                .child(div().text_strong(&style).child(words::clock(at, zone))),
        )
    };
    let below = match sun(today) {
        SunDay::Rises { rise, set } => {
            let long = set.as_second() - rise.as_second();
            let before = today.yesterday().ok().and_then(|day| match sun(day) {
                SunDay::Rises { rise, set } => Some(set.as_second() - rise.as_second()),
                _ => None,
            });
            let change = before.map(|before| change(long - before)).unwrap_or_default();
            div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .justify_between()
                        .gap(px(12.))
                        .child(side("sunrise", "Sunrise", rise))
                        .child(side("sunset", "Sunset", set)),
                )
                .child(div().text_caption(&style).child(format!("{} of daylight{change}", words::long(long))))
        }
        always => {
            let (title, next) = match always {
                SunDay::StaysUp => ("The sun stays up all day", "It sets again on"),
                _ => ("The sun stays down all day", "It comes up again on"),
            };
            let back = today.series(jiff::Span::new().days(1)).take(HALF_A_YEAR).find(|day| sun(*day) != always);
            let back = back.map(|day| format!("{next} {}", day_words(day)));
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(div().text_strong(&style).child(title))
                .children(back.map(|back| div().text_caption(&style).child(back)))
        }
    };
    Card::new()
        .child(div().text_subtitle(&style).child("The sun"))
        .child(arc.w_full().h(px(HEIGHT)))
        .child(below)
        .into_any_element()
}

fn gold(dark: bool) -> Hsla {
    rgb(if dark { 0xffc24b } else { 0xf0a01e }).into()
}

fn day_words(day: Date) -> String {
    day.strftime("%-d %B").to_string()
}

fn change(seconds: i64) -> String {
    let words = match seconds.abs() {
        0..5 => return ", as long as yesterday".into(),
        5..60 => format!("{} seconds", seconds.abs()),
        long => words::long(long),
    };
    format!(", {words} {} than yesterday", if seconds > 0 { "more" } else { "less" })
}

/// The horizon stays where it is, and the sun goes as high over it as it really does: low in winter, high in summer.
fn arc(
    bounds: Bounds<Pixels>,
    heights: &[f64],
    (through, height_now): (f32, f64),
    [gold, quiet, ground]: [Hsla; 3],
    window: &mut Window,
) {
    let (width, height) = (bounds.size.width.as_f32() - 18., bounds.size.height.as_f32() - 18.);
    let highest = heights.iter().copied().fold(0., f64::max);
    let lowest = heights.iter().copied().fold(0., f64::min);
    let span = (highest - lowest).max(1.);
    let place = |across: f32, degrees: f64| {
        let up = ((degrees - lowest) / span) as f32;
        bounds.origin + point(px(9. + width * across), px(9. + height * (1. - up)))
    };
    let horizon = place(0., 0.).y;
    let last = (heights.len() - 1).max(1) as f32;
    let points: Vec<_> = heights.iter().enumerate().map(|(at, up)| place(at as f32 / last, *up)).collect();

    // By day in gold and with light under it, by night only a hint.
    let mut light = PathBuilder::fill();
    let mut is_begun = false;
    for pair in points.windows(2) {
        let is_day = (pair[0].y + pair[1].y) / 2. <= horizon;
        let mut piece = PathBuilder::stroke(px(if is_day { 2.5 } else { 1.5 }));
        piece.move_to(pair[0]);
        piece.line_to(pair[1]);
        if let Ok(piece) = piece.build() {
            window.paint_path(piece, if is_day { gold } else { quiet });
        }
        if is_day {
            let (from, to) = (pair[0], pair[1]);
            light.move_to(point(from.x, horizon));
            light.line_to(point(from.x, from.y.min(horizon)));
            light.line_to(point(to.x, to.y.min(horizon)));
            light.line_to(point(to.x, horizon));
            light.close();
            is_begun = true;
        }
    }
    if let (true, Ok(light)) = (is_begun, light.build()) {
        window.paint_path(light, gold.opacity(0.13));
    }
    let line = Bounds { origin: point(bounds.origin.x, horizon), size: size(bounds.size.width, px(1.)) };
    window.paint_quad(fill(line, ground));

    let sun = place(through, height_now);
    let mut dot = |radius: f32, color: Hsla| {
        let origin = sun - point(px(radius), px(radius));
        let dot = Bounds { origin, size: size(px(radius * 2.), px(radius * 2.)) };
        window.paint_quad(fill(dot, color).corner_radii(px(radius)));
    };
    if height_now >= -0.833 {
        dot(9., gold.opacity(0.28));
        dot(5.5, gold);
    } else {
        dot(5., quiet.opacity(0.6));
    }
}
