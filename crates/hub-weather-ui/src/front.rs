//! What the weather is like at the moment that is shown, in white on the sky.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Div, Hsla, Pixels, SharedString, Transformation, div, percentage, px, svg};
use hub_client::protocol::weather::{More, Sea, SunDay, WeatherHour};
use hub_dates::{is_dark, sun_on};
use hub_ui::{ActiveStyle, StyledText, region};
use jiff::{Timestamp, civil::Date, tz::TimeZone};

use crate::words;

/// In percent. Below that, it is hardly ever right.
const THUNDER: f64 = 10.;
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

/// Between two lines of facts.
pub const BETWEEN: Pixels = px(8.);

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
        facts.extend(
            hour.thunder
                .filter(|chance| *chance >= THUNDER)
                .map(|chance| Fact::new("Thunder", format!("{chance:.0} %"))),
        );
        // Below 1 nobody has to think about it.
        facts.extend(hour.uv.filter(|uv| *uv >= 1.).map(|uv| Fact::new("UV index", format!("{uv:.0}"))));
    }
    // Good air is nothing to know about.
    facts.extend(more.air_at(at).filter(|air| air.index >= 2.).map(|air| Fact::new("Air quality", air.words())));
    facts.extend(lights(hour, more, at, place));
    facts.extend(more.sea_at(at).and_then(sea));
    let show = |Fact { name, value, icon }: Fact| {
        let value =
            div().flex().items_center().gap(px(5.)).children(icon).child(div().text_strong(&style).child(value));
        div().flex().flex_col().flex_none().child(div().text_caption(&style).child(name)).child(value)
    };
    let mut facts: Vec<Div> = facts.into_iter().map(&show).collect();
    let sun = sun(day, zone, place).into_iter().map(show);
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

fn lights(hour: Option<&WeatherHour>, more: &More, at: Timestamp, (latitude, longitude): (f64, f64)) -> Option<Fact> {
    let lights = more.lights_at(at).filter(|lights| lights.strength >= 0.1 && is_dark(at, latitude, longitude))?;
    let words = match lights.strength {
        _ if hour.is_some_and(|hour| hour.clouds > 0.8 || hour.sky.is_wet()) => "Behind clouds",
        ..0.3 => "Unlikely",
        0.3..0.6 => "Possible",
        _ => "Likely",
    };
    Some(Fact::new(lights.words(), format!("{words} (Kp {:.0})", lights.kp)))
}

fn sea(sea: Sea) -> Option<Fact> {
    let temperature = sea.temperature.map(|celsius| region().temperature(celsius));
    // Lower ones nobody notices.
    let waves = sea.waves.filter(|waves| *waves >= 0.5).map(|waves| format!("waves {waves:.1} m"));
    let known: Vec<_> = temperature.into_iter().chain(waves).collect();
    (!known.is_empty()).then(|| Fact::new("Sea", known.join(", ")))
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
