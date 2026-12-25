//! What the weather is like at the moment that is shown, in white on the sky.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Div, Hsla, SharedString, Transformation, div, percentage, px, svg};
use hub_client::protocol::weather::{SunDay, WeatherHour};
use hub_dates::sun_on;
use hub_ui::{ActiveStyle, StyledText, pt, region};
use jiff::{Timestamp, civil::Date, tz::TimeZone};

use crate::words;

/// As far as people look for the day on which the sun comes back.
const HALF_A_YEAR: usize = 190;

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

struct Fact {
    name: &'static str,
    value: SharedString,
    icon: Option<AnyElement>,
}

impl Fact {
    fn new(name: &'static str, value: impl Into<SharedString>) -> Self {
        Self { name, value: value.into(), icon: None }
    }
}

/// Everything else that is known, side by side.
pub fn facts(hour: Option<&WeatherHour>, day: Date, zone: &TimeZone, place: (f64, f64), cx: &App) -> Div {
    let style = cx.style();
    let mut facts = Vec::new();
    if let Some(hour) = hour {
        facts.push(Fact::new("Feels like", region().temperature(hour.feels_like())));
        let (name, gusts) = match hour.gusts {
            Some(gusts) => ("Wind (gusts)", format!(" ({:.0})", gusts.round())),
            None => ("Wind", String::new()),
        };
        let wind = format!("{:.0}{gusts} m/s", hour.wind.round());
        let icon = hour.wind_from.map(|from| arrow(from, 14., style.colors.text).into_any_element());
        facts.push(Fact { icon, ..Fact::new(name, wind) });
        let falls = match (hour.precipitation >= 0.05, hour.chance) {
            (true, Some(chance)) => format!("{}, {chance:.0} %", words::millimetres(hour.precipitation)),
            (true, None) => words::millimetres(hour.precipitation),
            (false, Some(chance)) => format!("{chance:.0} %"),
            (false, None) if hour.sky.is_wet() => "Under 0.1 mm".into(),
            (false, None) => "None".into(),
        };
        facts.push(Fact::new("Precipitation", falls));
        facts.extend(hour.humidity.map(|humidity| Fact::new("Humidity", format!("{humidity:.0} %"))));
        // Below 1 nobody has to think about it.
        facts.extend(hour.uv.filter(|uv| *uv >= 1.).map(|uv| Fact::new("UV index", format!("{uv:.0}"))));
    }
    facts.extend(sun(day, zone, place));
    let facts =
        facts.into_iter().map(|Fact { name, value, icon }| {
            div().flex().flex_col().flex_none().child(div().text_caption(&style).child(name)).child(
                div().flex().items_center().gap(px(5.)).children(icon).child(div().text_strong(&style).child(value)),
            )
        });
    // What does not fit goes to a second line, which is out of sight.
    div().flex().flex_wrap().h(pt(16.) + pt(20.)).overflow_hidden().gap_x(px(24.)).children(facts)
}

fn sun(day: Date, zone: &TimeZone, (latitude, longitude): (f64, f64)) -> Vec<Fact> {
    let sun = |day| sun_on(day, zone, latitude, longitude);
    let long = |rise: Timestamp, set: Timestamp| set.as_second() - rise.as_second();
    match sun(day) {
        SunDay::Rises { rise, set } => {
            let before = day.yesterday().ok().and_then(|day| match sun(day) {
                SunDay::Rises { rise, set } => Some(long(rise, set)),
                _ => None,
            });
            let change = before.map(|before| change(long(rise, set) - before)).unwrap_or_default();
            vec![
                Fact::new("Sunrise", words::clock(rise, zone)),
                Fact::new("Sunset", words::clock(set, zone)),
                Fact::new("Daylight", format!("{}{change}", words::long(long(rise, set)))),
            ]
        }
        always => {
            let (now, next) = match always {
                SunDay::StaysUp => ("No sunset", "Next sunset"),
                _ => ("No sunrise", "Next sunrise"),
            };
            let other = day.series(jiff::Span::new().days(1)).take(HALF_A_YEAR).find(|day| sun(*day) != always);
            let other = other.map(|day| Fact::new(next, day.strftime("%-d %B").to_string()));
            [Fact::new("Sun", now)].into_iter().chain(other).collect()
        }
    }
}

/// How much longer the day is than the one before.
fn change(seconds: i64) -> String {
    let sign = if seconds > 0 { '+' } else { '−' };
    match seconds.abs() {
        0..5 => String::new(),
        5..60 => format!(" ({sign}{} s)", seconds.abs()),
        long => format!(" ({sign}{})", words::long(long)),
    }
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
