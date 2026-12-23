//! What it is like right now.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Transformation, div, percentage, px, svg};
use hub_client::protocol::weather::{Forecast, WeatherHour};
use hub_ui::{ActiveStyle, StyledText, region};
use jiff::{Timestamp, tz::TimeZone};

use crate::words;

pub fn draw(forecast: &Forecast, now: Timestamp, zone: &TimeZone, is_narrow: bool, cx: &App) -> Option<AnyElement> {
    let hour = forecast.at(now)?;
    let style = cx.style();
    let degrees = |celsius| region().temperature(celsius);
    let feels = hour.feels_like();
    let mut about = Vec::new();
    if (feels - hour.temperature).abs() >= 1.5 {
        about.push(format!("Feels like {}.", degrees(feels)));
    }
    about.extend(words::coming(forecast, now, zone));

    let main = div()
        .flex()
        .items_center()
        .gap(px(20.))
        .child(words::icon(hour.sky, hour.night).size(px(80.)))
        .child(div().flex_none().heading(&style, px(68.)).child(degrees(hour.temperature)))
        .child(
            div()
                .flex()
                .flex_col()
                .min_w_0()
                .gap(px(2.))
                .child(div().text_title(&style).child(hour.sky.words()))
                .child(div().text_body(&style).text_color(style.colors.text_secondary).child(about.join(" "))),
        );
    Some(
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_x(px(36.))
            .gap_y(px(18.))
            .child(main.when(is_narrow, |this| this.gap(px(12.))))
            .child(facts(hour, cx))
            .into_any_element(),
    )
}

fn facts(hour: &WeatherHour, cx: &App) -> impl IntoElement + use<> {
    let style = cx.style();
    let c = &style.colors;
    let fact = |name: &'static str, value: String, front: Option<AnyElement>| {
        div().flex().flex_col().gap(px(2.)).child(div().text_caption(&style).child(name)).child(
            div().flex().items_center().gap(px(5.)).children(front).child(div().text_strong(&style).child(value)),
        )
    };
    let wind = match hour.gusts.filter(|gusts| gusts - hour.wind >= 3.) {
        Some(gusts) => format!("{:.0} ({:.0}) m/s", hour.wind, gusts),
        None => format!("{:.0} m/s", hour.wind),
    };
    let arrow = hour.wind_from.map(|from| arrow(from, 14., c.text).into_any_element());
    let mut facts = vec![fact("Wind", wind, arrow)];
    facts.extend(hour.chance.map(|chance| fact("Chance of rain or snow", format!("{chance:.0} %"), None)));
    facts.extend(hour.humidity.map(|humidity| fact("Humidity", format!("{humidity:.0} %"), None)));
    // Below 1 nobody has to think about it.
    facts.extend(hour.uv.filter(|uv| *uv >= 1.).map(|uv| fact("UV index", format!("{uv:.0}"), None)));
    div().flex().flex_wrap().gap(px(28.)).children(facts)
}

/// Points where the wind blows to.
pub fn arrow(from: f64, size: f32, color: gpui_kit::Hsla) -> impl IntoElement {
    let turn = percentage((((from + 180.) / 360.).rem_euclid(1.)) as f32);
    svg()
        .path("icons/up.svg")
        .flex_none()
        .size(px(size))
        .text_color(color)
        .with_transformation(Transformation::rotate(turn))
}
