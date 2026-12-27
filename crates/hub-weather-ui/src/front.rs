//! What the weather is like at the moment that is shown, in white on the sky.

use gpui_kit::prelude::*;
use gpui_kit::{App, Div, Hsla, Pixels, Transformation, div, percentage, px, svg};
use hub_client::protocol::weather::{More, WeatherHour};
use hub_ui::{ActiveStyle, StyledText, region};
use hub_views::weather::{self, Fact};
use jiff::{Timestamp, civil::Date, tz::TimeZone};

use crate::words;

/// The time and the weather, large. `when` is said first, and `about` last.
pub fn weather(when: String, hour: &WeatherHour, about: String, size: f32, cx: &App) -> Div {
    let style = cx.style();
    div()
        .flex()
        .flex_col()
        .child(div().text_strong(&style).child(when))
        .child(
            div()
                .heading(&style, px(size))
                // Figures have nothing below the line.
                .text_as_sign(1. / 1.12, px(size * 1.12))
                .child(region().temperature(hour.temperature)),
        )
        .child(div().text_title(&style).child(hour.sky.words()))
        // There is always such a line, so that nothing below it moves.
        .child(div().pt(px(2.)).min_h(px(22.)).max_w(px(440.)).text_body(&style).child(about))
}

/// Between two lines of facts.
pub const BETWEEN: Pixels = px(8.);

/// How high a name with its value below is.
pub fn line_of_facts(cx: &App) -> Pixels {
    let metrics = &cx.style().metrics;
    metrics.caption.line + metrics.body.line
}

/// Everything else that is known at a moment, side by side, in so many lines at most.
pub fn facts(
    hour: Option<&WeatherHour>,
    (more, at): (&More, Timestamp),
    day: Date,
    (zone, place): (&TimeZone, (f64, f64)),
    lines: f32,
    cx: &App,
) -> Div {
    let style = cx.style();
    let clock = words::clock(zone);
    let facts = weather::facts(hour, (more, at), place, clock);
    let show = |Fact { name, value, from }: Fact| {
        let icon = from.map(|from| arrow(from, 14., style.colors.text));
        let value =
            div().flex().items_center().gap(px(5.)).children(icon).child(div().text_strong(&style).child(value));
        div().flex().flex_col().flex_none().child(div().text_caption(&style).child(name)).child(value)
    };
    let mut facts: Vec<Div> = facts.into_iter().map(&show).collect();
    let sun = weather::sun(day, place, clock).into_iter().map(show);
    if lines > 1. {
        // What belongs together moves to the next line together.
        facts.push(div().flex().flex_none().gap_x(px(24.)).children(sun));
    } else {
        facts.extend(sun);
    }
    // What does not fit goes to a second line, which is out of sight.
    let most = line_of_facts(cx) * lines + BETWEEN * (lines - 1.);
    div().flex().flex_wrap().max_h(most).overflow_hidden().gap_x(px(24.)).gap_y(BETWEEN).children(facts)
}

/// Points where the wind blows to.
pub fn arrow(from: f64, size: f32, color: Hsla) -> impl IntoElement {
    let turn = percentage((((from + 180.) / 360.).rem_euclid(1.)) as f32);
    svg()
        .path("icons/up.svg")
        .flex_none()
        .size(px(size))
        .text_color(color)
        .with_transformation(Transformation::rotate(turn))
}
