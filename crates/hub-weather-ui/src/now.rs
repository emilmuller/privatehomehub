//! What it is like right now, in front of the sky that is over that place.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Entity, Hsla, SharedString, Transformation, Window, div, percentage, px, svg};
use hub_client::protocol::weather::{Forecast, WeatherHour};
use hub_ui::{ActiveStyle, StyledText, on_photo, region};
use jiff::{Timestamp, tz::TimeZone};

use crate::{vista::Vista, words};

pub fn draw(
    forecast: &Forecast,
    now: Timestamp,
    zone: &TimeZone,
    clock: Option<String>,
    vista: &Entity<Vista>,
    cx: &App,
) -> Option<AnyElement> {
    let hour = forecast.at(now)?.clone();
    let today = forecast.day(zone.to_datetime(now).date());
    let range =
        today.map(|day| format!("{} to {} today", region().temperature(day.low), region().temperature(day.high)));
    let mut about = Vec::new();
    let feels = hour.feels_like();
    if (feels - hour.temperature).abs() >= 1.5 {
        about.push(format!("Feels like {}.", region().temperature(feels)));
    }
    about.extend(words::coming(forecast, now, zone));
    let radius = cx.style().metrics.card_radius;
    let front = Front { hour, clock, range, about: about.join(" ").into() };
    Some(
        div()
            .relative()
            .w_full()
            .overflow_hidden()
            .rounded(radius)
            .child(div().absolute().inset_0().rounded(radius).overflow_hidden().child(vista.clone()))
            .child(on_photo(front))
            .into_any_element(),
    )
}

/// Drawn when the colours are those for a picture.
#[derive(IntoElement)]
struct Front {
    hour: WeatherHour,
    clock: Option<String>,
    range: Option<String>,
    about: SharedString,
}

impl RenderOnce for Front {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let style = cx.style();
        let Self { hour, clock, range, about } = self;
        div()
            .relative()
            .flex()
            .flex_col()
            .gap(px(20.))
            .px(px(24.))
            .pt(px(18.))
            .pb(px(20.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .children(clock.map(|clock| div().text_caption(&style).child(clock)))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(16.))
                            .child(div().heading(&style, px(76.)).child(region().temperature(hour.temperature)))
                            .child(words::icon(hour.sky, hour.night).size(px(64.))),
                    )
                    .child(div().text_title(&style).child(hour.sky.words()))
                    .child(div().pt(px(2.)).max_w(px(460.)).text_body(&style).child(about)),
            )
            .child(facts(&hour, range, cx))
    }
}

fn facts(hour: &WeatherHour, range: Option<String>, cx: &App) -> impl IntoElement + use<> {
    let style = cx.style();
    let fact = |name: &'static str, value: String, front: Option<AnyElement>| {
        div().flex().flex_col().gap(px(1.)).child(div().text_caption(&style).child(name)).child(
            div().flex().items_center().gap(px(5.)).children(front).child(div().text_strong(&style).child(value)),
        )
    };
    let wind = match hour.gusts.filter(|gusts| gusts - hour.wind >= 3.) {
        Some(gusts) => format!("{:.0} m/s, gusts {:.0}", hour.wind.round(), gusts.round()),
        None => format!("{:.0} m/s", hour.wind.round()),
    };
    let arrow = hour.wind_from.map(|from| arrow(from, 14., style.colors.text).into_any_element());
    let mut facts: Vec<_> = range.map(|range| fact("Temperature", range, None)).into_iter().collect();
    facts.push(fact("Wind", wind, arrow));
    facts.extend(hour.chance.map(|chance| fact("Chance of rain or snow", format!("{chance:.0} %"), None)));
    facts.extend(hour.humidity.map(|humidity| fact("Humidity", format!("{humidity:.0} %"), None)));
    // Below 1 nobody has to think about it.
    facts.extend(hour.uv.filter(|uv| *uv >= 1.).map(|uv| fact("UV index", format!("{uv:.0}"), None)));
    div().flex().flex_wrap().gap_x(px(30.)).gap_y(px(10.)).children(facts)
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
